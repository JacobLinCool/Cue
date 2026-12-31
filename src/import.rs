//! Prerecorded audio uses the Gemini Files and Interactions APIs. No audio
//! device, live connection, or active notebook is owned by this worker.
//! https://aistudio.google.com/docs/transcribe#word-timestamps
#[cfg(feature = "local-asr")]
mod local;
mod transcript;

use crate::{Segment, live::valid_api_key};
use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::StreamExt;
use reqwest::{Body, Client, RequestBuilder, Response, StatusCode, Url, header::HeaderValue};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs::Metadata,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};
use tokio::{fs::File, io::AsyncReadExt, sync::oneshot, time::sleep};
use tokio_util::io::ReaderStream;
use transcript::Interaction;
use uuid::Uuid;

pub const MODEL: &str = "gemini-transcribe-1";
pub const EXTENSIONS: &[&str] = &[
    "wav", "mp3", "aiff", "aif", "aac", "ogg", "flac", "mpeg", "m4a", "opus", "webm",
];
const API: &str = "https://generativelanguage.googleapis.com";
const MAX_BYTES: u64 = 2_000_000_000;
const POLL: Duration = Duration::from_secs(3);

#[derive(Debug)]
pub enum Event {
    Progress(String),
    Warning(String),
    Done {
        segments: Vec<Segment>,
        elapsed: u64,
    },
    Error(String),
    Cancelled,
}

pub fn validate(path: &Path) -> Result<(), String> {
    mime_type(path)
        .and_then(|_| {
            let metadata = path.metadata().map_err(|_| {
                anyhow!(t!(
                    "無法讀取音檔，請確認檔案與權限",
                    "Could not read the audio file. Check the file and its permissions"
                ))
            })?;
            check_file(&metadata)
        })
        .map_err(|e| e.to_string())
}

fn mime_type(path: &Path) -> Result<String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    ensure!(
        EXTENSIONS.contains(&ext.as_str()),
        tf!(
            "不支援此音檔格式，請選擇 {}",
            "This audio format is not supported. Choose {}",
            EXTENSIONS.join(t!("、", ", "))
        )
    );
    Ok(format!(
        "audio/{}",
        if ext == "aif" { "aiff" } else { &ext }
    ))
}

fn check_file(meta: &Metadata) -> Result<()> {
    ensure!(
        meta.is_file(),
        t!("請選擇一般音檔", "Choose an ordinary audio file")
    );
    ensure!(meta.len() != 0, t!("音檔是空的", "The audio file is empty"));
    ensure!(
        meta.len() <= MAX_BYTES,
        t!(
            "音檔超過 2 GB，請先分割",
            "The audio file is over 2 GB. Split it first"
        )
    );
    Ok(())
}

/// What transcribes a file.
pub enum Engine {
    /// With its key, or none to use GEMINI_API_KEY.
    Gemini(String),
    /// The model on this computer, below this folder.
    Local(PathBuf),
}

/// The engines are tried in order. The final event is sent after remote cleanup. Sending or dropping the
/// cancellation handle stops an in-flight upload or transcription.
pub fn start(
    path: PathBuf,
    engines: Vec<Engine>,
    langs: Vec<String>,
) -> (Receiver<Event>, oneshot::Sender<()>) {
    let (out, rx) = mpsc::channel();
    let (cancel, stop) = oneshot::channel();
    let events = out.clone();
    let spawned = std::thread::Builder::new()
        .name("cue-import".into())
        .spawn(move || {
            let result = run(&path, engines, &langs, &events, stop);
            let _ = events.send(result.unwrap_or_else(|e| Event::Error(e.to_string())));
        });
    if spawned.is_err() {
        let _ = out.send(Event::Error(
            t!("無法啟動音檔匯入", "Could not start the import").into(),
        ));
    }
    (rx, cancel)
}

fn run(
    path: &Path,
    engines: Vec<Engine>,
    langs: &[String],
    out: &Sender<Event>,
    mut stop: oneshot::Receiver<()>,
) -> Result<Event> {
    let mime = mime_type(path)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context(t!("無法啟動音檔匯入", "Could not start the import"))?;
    let result = rt.block_on(async {
        let mut result = Err(anyhow!(t!(
            "請在設定輸入 Gemini API Key，或下載轉錄模型",
            "Enter a Gemini API key in Settings, or download a speech model"
        )));
        for (i, engine) in engines.into_iter().enumerate() {
            if let Err(e) = &result
                && i > 0
            {
                let _ = out.send(Event::Warning(tf!(
                    "{e}。這次改用本機模型。",
                    "{e}. Using the local model this time."
                )));
            }
            result = match engine {
                Engine::Gemini(key) => gemini(path, &mime, key, langs, out, &mut stop).await,
                #[cfg(feature = "local-asr")]
                Engine::Local(data) => local::run(path, &data, langs, out, &mut stop).await,
                #[cfg(not(feature = "local-asr"))]
                Engine::Local(_) => Err(anyhow!(t!(
                    "這個版本沒有本機轉錄",
                    "This version cannot transcribe on this computer"
                ))),
            };
            if result.is_ok() {
                break;
            }
        }
        result
    });
    rt.shutdown_background();
    result
}

async fn gemini(
    path: &Path,
    mime: &str,
    key: String,
    langs: &[String],
    out: &Sender<Event>,
    stop: &mut oneshot::Receiver<()>,
) -> Result<Event> {
    let key = if key.is_empty() {
        std::env::var("GEMINI_API_KEY").context(t!(
            "請在設定輸入 Gemini API Key",
            "Enter a Gemini API key in Settings"
        ))?
    } else {
        key
    };
    ensure!(
        valid_api_key(&key),
        t!("請檢查 Gemini API Key", "Check the Gemini API key")
    );
    let mut job = Job::new(&key, out, Http, Client::builder())?;
    job.execute(path, mime, langs, stop).await
}

trait Transport {
    async fn execute(&self, request: RequestBuilder) -> reqwest::Result<Response>;
}

struct Http;
impl Transport for Http {
    async fn execute(&self, request: RequestBuilder) -> reqwest::Result<Response> {
        request.send().await
    }
}

struct Job<'a, T> {
    transport: T,
    client: Client,
    origin: Url,
    key: HeaderValue,
    out: &'a Sender<Event>,
    // Preserve resource identities across cancellation, including cancellation
    // between sending the final upload byte and receiving the file response.
    file: Option<Url>,
    interaction: Option<Url>,
    creating: bool,
    running: bool,
}

#[derive(Deserialize)]
struct Upload {
    file: RemoteFile,
}

#[derive(Deserialize)]
struct RemoteFile {
    name: String,
    uri: String,
    state: String,
}

impl<'a, T: Transport> Job<'a, T> {
    fn new(
        key: &str,
        out: &'a Sender<Event>,
        transport: T,
        builder: reqwest::ClientBuilder,
    ) -> Result<Self> {
        let mut key = HeaderValue::from_str(key)
            .map_err(|_| anyhow!(t!("請檢查 Gemini API Key", "Check the Gemini API key")))?;
        key.set_sensitive(true);
        let client = builder
            .redirect_policy(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(90))
            .build()
            .context(t!(
                "無法初始化 Gemini 連線",
                "Could not prepare the connection to Gemini"
            ))?;
        Ok(Self {
            client,
            origin: Url::parse(API)?,
            transport,
            key,
            out,
            file: None,
            interaction: None,
            creating: false,
            running: false,
        })
    }

    async fn execute(
        &mut self,
        path: &Path,
        mime: &str,
        langs: &[String],
        stop: &mut oneshot::Receiver<()>,
    ) -> Result<Event> {
        let result = tokio::select! {
            biased;
            _ = stop => Ok(Event::Cancelled),
            result = self.transcribe(path, mime, langs) => result,
        };
        self.cleanup().await;
        result
    }

    fn auth(&self, request: RequestBuilder) -> RequestBuilder {
        request.header("x-goog-api-key", self.key.clone())
    }

    async fn upload(&mut self, path: &Path, mime: &str) -> Result<RemoteFile> {
        let file = File::open(path).await.context(t!(
            "無法開啟音檔，請確認檔案與權限",
            "Could not open the audio file. Check the file and its permissions"
        ))?;
        let metadata = file.metadata().await.context(t!(
            "無法讀取音檔大小",
            "Could not read the size of the audio file"
        ))?;
        check_file(&metadata)?;
        let len = metadata.len();
        // A random ID keeps local paths and meeting titles out of Google metadata.
        let name = format!("files/cue-{}", Uuid::new_v4().simple());
        let _ = self.out.send(Event::Progress(
            t!("正在準備上傳音檔…", "Preparing the upload…").into(),
        ));
        let start = self
            .auth(self.client.post(self.origin.join("/upload/v1beta/files")?))
            .header("x-goog-upload-protocol", "resumable")
            .header("x-goog-upload-command", "start")
            .header("x-goog-upload-header-content-length", len)
            .header("x-goog-upload-header-content-type", mime)
            .json(&json!({"file":{"name":name, "display_name":"Cue"}}));
        let response = checked(self.transport.execute(start).await)?;
        let url = response
            .headers()
            .get("x-goog-upload-url")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| Url::parse(s).ok())
            .filter(|u| u.origin() == self.origin.origin() && u.path().starts_with("/upload/"))
            .context(t!(
                "Gemini 未提供有效的上傳位置",
                "Gemini gave no valid upload address"
            ))?;
        self.file = Some(self.origin.join(&format!("/v1beta/{name}"))?);

        // Backpressure from the HTTP client bounds memory independently of file length.
        let events = self.out.clone();
        let (mut bytes, mut prev) = (0, 0);
        let stream =
            ReaderStream::with_capacity(file.take(len), 256 * 1024).inspect(move |chunk| {
                if let Ok(chunk) = chunk {
                    bytes += chunk.len() as u64;
                    let percent = bytes * 100 / len;
                    if percent > prev {
                        let _ = events.send(Event::Progress(tf!(
                            "上傳音檔 {percent}%",
                            "Uploading {percent}%"
                        )));
                        prev = percent;
                    }
                }
            });
        let request = self
            .client
            .post(url)
            .timeout(Duration::from_secs(7200))
            .header("content-length", len)
            .header("content-type", mime)
            .header("x-goog-upload-offset", "0")
            .header("x-goog-upload-command", "upload, finalize")
            .body(Body::wrap_stream(stream));
        let Upload { mut file } = decode(checked(self.transport.execute(request).await)?).await?;
        let _ = self.out.send(Event::Progress(
            t!("Gemini 正在處理音檔…", "Gemini is processing the file…").into(),
        ));
        loop {
            ensure!(
                file.name == name,
                t!(
                    "Gemini 回傳的音檔識別碼不符",
                    "Gemini returned a different file ID"
                )
            );
            match file.state.as_str() {
                "ACTIVE" => return Ok(file),
                "PROCESSING" => {
                    sleep(POLL).await;
                    file = self.poll(self.file.as_ref().unwrap()).await?;
                }
                _ => bail!(t!(
                    "Gemini 無法處理此音檔，請檢查格式與編碼",
                    "Gemini cannot process this file. Check its format and encoding"
                )),
            }
        }
    }

    async fn transcribe(&mut self, path: &Path, mime: &str, langs: &[String]) -> Result<Event> {
        let file = self.upload(path, mime).await?;
        let _ = self.out.send(Event::Progress(
            t!(
                "Gemini Transcribe 1 正在轉錄…",
                "Gemini Transcribe 1 is transcribing…"
            )
            .into(),
        ));
        let body = json!({
            "model": MODEL,
            "background": true,
            "input": [{"type":"audio","uri":file.uri,"mime_type":mime}],
            "generation_config": {"transcription_config": {
                "language_codes": langs,
                "mode":{"type":"verbatim","timestamp_granularities":["word"]}
            }}
        });
        let create = self
            .auth(self.client.post(self.origin.join("/v1beta/interactions")?))
            .json(&body);
        self.creating = true;
        let result = self.transport.execute(create).await;
        // A definitive 4xx rejection could not have started a background job.
        if result.as_ref().is_ok_and(|r| r.status().is_client_error()) {
            self.creating = false;
        }
        let response = checked(result)?;
        let mut interaction: Interaction = decode(response).await?;
        let id = interaction
            .id
            .strip_prefix("interactions/")
            .unwrap_or(&interaction.id);
        ensure!(
            !id.is_empty() && !matches!(id, "." | "..") && !id.contains('/'),
            t!(
                "Gemini 回傳的工作識別碼無效",
                "Gemini returned an invalid job ID"
            )
        );
        let mut url = self.origin.join("/v1beta/interactions")?;
        url.path_segments_mut().unwrap().push(id);
        self.interaction = Some(url.clone());
        self.creating = false;
        while interaction.status == "in_progress" {
            self.running = true;
            sleep(POLL).await;
            interaction = self.poll(&url).await?;
        }
        self.running = false;
        match interaction.status.as_str() {
            "completed" => interaction.transcript(),
            "cancelled" => Ok(Event::Cancelled),
            "incomplete" | "requires_continuation" => {
                bail!(t!(
                    "轉錄結果不完整，請將音檔分段後重新匯入",
                    "The transcript is incomplete. Split the audio file and import the parts"
                ))
            }
            _ => bail!(t!(
                "Gemini 音檔轉錄失敗，請檢查檔案是否超過 8 小時、格式和語言設定",
                "Gemini could not transcribe the file. Check that it is under 8 hours, and its format and language"
            )),
        }
    }

    // Retrying GET is safe. Never replay an ambiguous creation request that
    // might already have started a billable job.
    async fn poll<R: serde::de::DeserializeOwned>(&self, url: &Url) -> Result<R> {
        for attempt in 0..=3 {
            let result = self
                .transport
                .execute(self.auth(self.client.get(url.clone())))
                .await;
            if attempt < 3
                && result.as_ref().map_or(true, |res| {
                    res.status().is_server_error() || res.status() == StatusCode::TOO_MANY_REQUESTS
                })
            {
                sleep(POLL * (1 << attempt)).await;
                continue;
            }
            return decode(checked(result)?).await;
        }
        unreachable!()
    }

    async fn cleanup(&self) {
        let mut failed = self.creating;
        if let Some(url) = &self.interaction {
            if self.running {
                let mut cancel = url.clone();
                cancel.path_segments_mut().unwrap().push("cancel");
                let request = self
                    .auth(self.client.post(cancel))
                    .timeout(Duration::from_secs(5));
                failed |= !self
                    .transport
                    .execute(request)
                    .await
                    .is_ok_and(|r| r.status().is_success());
            }
            failed |= !self.delete(url).await;
        }
        if let Some(url) = &self.file {
            failed |= !self.delete(url).await;
        }
        if failed {
            let _ = self.out.send(Event::Warning(
                t!("未能確認 Gemini 已清除雲端音檔或轉錄工作，請在 Google AI Studio 檢查。", "Could not confirm that Gemini deleted the file or the job. Check in Google AI Studio.").into(),
            ));
        }
    }

    async fn delete(&self, url: &Url) -> bool {
        let request = self
            .auth(self.client.delete(url.clone()))
            .timeout(Duration::from_secs(5));
        self.transport
            .execute(request)
            .await
            .is_ok_and(|r| r.status().is_success() || r.status() == StatusCode::NOT_FOUND)
    }
}

// Provider diagnostics may include credentials, signed upload URLs or speech.
fn checked(result: reqwest::Result<Response>) -> Result<Response> {
    let response = result.map_err(|e| {
        if e.is_timeout() {
            anyhow!(t!(
                "連線至 Gemini 逾時，請檢查網路",
                "The connection to Gemini timed out. Check the network"
            ))
        } else {
            anyhow!(t!(
                "無法傳送音檔或連線至 Gemini，請檢查檔案與網路",
                "Could not send the file or reach Gemini. Check the file and the network"
            ))
        }
    })?;
    match response.status().as_u16() {
        200..=299 => Ok(response),
        400 | 415 => bail!(t!(
            "Gemini 拒絕音檔，請檢查格式、長度、語言設定或 API 金鑰",
            "Gemini refused the file. Check its format, length and language, and the API key"
        )),
        401 | 403 => bail!(t!(
            "Gemini 授權失敗，請檢查 API 金鑰",
            "Gemini did not accept the API key. Check it"
        )),
        413 => bail!(t!(
            "音檔超過 Gemini 的大小限制",
            "The file is larger than Gemini allows"
        )),
        429 => bail!(t!(
            "Gemini 配額或請求頻率已達上限",
            "The Gemini quota or request limit is reached"
        )),
        status => bail!(tf!(
            "Gemini 無法完成音檔轉錄（HTTP {status}）",
            "Gemini could not finish the transcription (HTTP {status})"
        )),
    }
}

async fn decode<T: serde::de::DeserializeOwned>(response: Response) -> Result<T> {
    response.json().await.map_err(|_| {
        anyhow!(t!(
            "無法讀取 Gemini 回應",
            "Could not read the answer from Gemini"
        ))
    })
}

#[cfg(test)]
mod tests;
