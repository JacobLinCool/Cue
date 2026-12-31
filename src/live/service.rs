//! Cloud services that offer the OpenAI transcription endpoint, such as
//! OpenAI, Groq or a server of your own.
use super::{
    Engine, SAMPLE_RATE,
    backup::{Backup, Pcm, Trouble},
    recording, script,
};
use anyhow::{Context, Result, ensure};
use reqwest::{
    Client, StatusCode, Url,
    multipart::{Form, Part},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use uuid::Uuid;

/// A backup service. Its key is stored apart from this description.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub id: Uuid,
    pub name: String,
    /// Everything before `/audio/transcriptions`.
    pub url: String,
    pub model: String,
}

/// The name, address and model of services people are likely to have.
pub const PRESETS: &[(&str, &str, &str)] = &[
    ("OpenAI", "https://api.openai.com/v1", "gpt-transcribe"),
    (
        "Groq",
        "https://api.groq.com/openai/v1",
        "whisper-large-v3-turbo",
    ),
];

impl Service {
    fn endpoint(&self) -> Result<Url> {
        let url = Url::parse(&format!(
            "{}/audio/transcriptions",
            self.url.trim().trim_end_matches('/')
        ))
        .context(t!(
            "服務網址格式不正確",
            "The address of the service is not valid"
        ))?;
        // The key and the audio must not cross a network unencrypted.
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        ensure!(
            url.scheme() == "https" || (url.scheme() == "http" && local),
            t!(
                "服務網址必須以 https:// 開頭，只有本機可以使用 http://",
                "The address must begin with https://. Only this computer may use http://"
            )
        );
        ensure!(
            url.username().is_empty() && url.password().is_none(),
            t!(
                "請勿把帳號密碼寫在網址裡",
                "Do not put a user name or password in the address"
            )
        );
        Ok(url)
    }

    pub fn validate(&self) -> Result<(), String> {
        for (text, what) in [
            (&self.name, t!("名稱", "name")),
            (&self.model, t!("模型", "model")),
        ] {
            if text.trim().is_empty() || text.chars().any(char::is_control) {
                return Err(tf!("請輸入服務的{what}", "Enter the {what} of the service"));
            }
        }
        self.endpoint().map(drop).map_err(|e| e.to_string())
    }

    pub(super) fn backup(self, key: String, langs: Vec<String>) -> Result<Backup> {
        let url = self.endpoint()?;
        let client = Client::builder()
            .redirect_policy(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        let engine = Engine::Service(self.name.clone());
        Ok(Backup::new(engine, false, move |pcm| {
            let request = client
                .post(url.clone())
                .multipart(form(&self.model, &langs, &pcm));
            let request = if key.is_empty() {
                request
            } else {
                request.bearer_auth(&key)
            };
            let langs = langs.clone();
            Box::pin(async move {
                // Never pass a server's own message on. It may echo the request.
                let response = request.send().await.map_err(|_| Trouble::Temporary)?;
                match response.status() {
                    s if s.is_success() => {}
                    StatusCode::TOO_MANY_REQUESTS | StatusCode::REQUEST_TIMEOUT => {
                        return Err(Trouble::Temporary);
                    }
                    s if s.is_client_error() => return Err(Trouble::Refused),
                    _ => return Err(Trouble::Temporary),
                }
                #[derive(Deserialize)]
                struct Reply {
                    text: String,
                }
                let reply: Reply = response.json().await.map_err(|_| Trouble::Temporary)?;
                Ok(script::localize(reply.text, &langs))
            })
        }))
    }
}

/// "zh-TW" and "zh" name the same language to these services.
fn primary(lang: &str) -> String {
    lang.split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn form(model: &str, langs: &[String], pcm: &Pcm) -> Form {
    let mut wav = recording::header(u32::try_from(pcm.len() * 2).unwrap_or(0)).to_vec();
    wav.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
    debug_assert_eq!(SAMPLE_RATE, 16_000);
    let mut form = Form::new()
        .text("model", model.to_owned())
        .text("response_format", "json")
        .part("file", Part::bytes(wav).file_name("speech.wav"));
    let mut codes: Vec<_> = langs.iter().map(|l| primary(l)).collect();
    codes.sort();
    codes.dedup();
    // The current OpenAI model takes every expected language. Whisper models
    // take one, and with several it is better to let them detect it.
    if model == "gpt-transcribe" {
        for code in codes {
            form = form.text("languages[]", code);
        }
    } else if let [code] = codes.as_slice() {
        form = form.text("language", code.clone());
    }
    form
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn service(url: &str) -> Service {
        Service {
            id: Uuid::nil(),
            name: "test".into(),
            url: url.into(),
            model: "whisper-large-v3-turbo".into(),
        }
    }

    #[test]
    fn addresses_must_be_encrypted_unless_they_are_on_this_computer() {
        for good in ["https://api.example.com/v1/", "http://localhost:8000/v1"] {
            assert_eq!(service(good).validate(), Ok(()), "{good}");
        }
        for bad in [
            "http://api.example.com/v1",
            "ftp://a",
            "",
            "https://u:p@a.b",
        ] {
            assert!(service(bad).validate().is_err(), "{bad}");
        }
    }

    async fn ask(status: &str, body: &str) -> (std::result::Result<String, Trouble>, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let reply = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut seen = Vec::new();
            let mut buf = [0; 4096];
            while !seen.ends_with(b"--\r\n") {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0);
                seen.extend_from_slice(&buf[..n]);
            }
            socket.write_all(reply.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&seen).into_owned()
        });
        let backup = service(&url)
            .backup("secret".into(), vec!["zh-TW".into()])
            .unwrap();
        let answer = backup.ask(Arc::from([1i16, 2, 3])).await;
        (answer, server.await.unwrap())
    }

    #[tokio::test]
    async fn a_turn_is_posted_as_wav_and_refusals_differ_from_outages() {
        let (answer, request) = ask("200 OK", r#"{"text":"软件"}"#).await;
        assert_eq!(answer.unwrap(), script::localize("软件".into(), &[]));
        assert!(request.starts_with("POST /v1/audio/transcriptions "));
        assert!(request.contains("authorization: Bearer secret"));
        assert!(request.contains("RIFF") && request.contains("WAVEfmt "));
        assert!(request.contains("name=\"language\"\r\n\r\nzh\r\n"));
        let failure = r#"{"error":"secret"}"#;
        assert_eq!(ask("401 No", failure).await.0, Err(Trouble::Refused));
        assert_eq!(ask("429 Slow", failure).await.0, Err(Trouble::Temporary));
        assert_eq!(ask("503 Down", failure).await.0, Err(Trouble::Temporary));
    }
}
