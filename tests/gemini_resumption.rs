//! Opt-in, billable probes. CUE_TEST_PCM must point to ≤6 s of synthetic speech
//! in raw 16 kHz mono PCM16-LE. Neither test captures audio or reads notes.
use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use cue_notes::audio::FRAME;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{env, fs::File, io::Read, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Instant, interval, sleep_until, timeout},
};
use tokio_tungstenite::{WebSocketStream, connect_async, tungstenite::Message};

const ENDPOINT: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

enum Mode<'a> {
    Baseline,
    Initial,
    Resume(&'a str),
}

fn audio() -> Result<Vec<u8>> {
    let path =
        env::var_os("CUE_TEST_PCM").context("Set CUE_TEST_PCM to a synthetic speech clip")?;
    let mut pcm = Vec::new();
    File::open(path)?
        .take(6 * 32_000 + 1)
        .read_to_end(&mut pcm)?;
    ensure!(
        !pcm.is_empty() && pcm.len() <= 6 * 32_000 && pcm.len().is_multiple_of(2),
        "Expected a nonempty mono 16 kHz PCM16-LE clip of at most 6 seconds"
    );
    Ok(pcm)
}

// Never include an API key, server payload, transcript or resumption token in diagnostics.
fn rejection(reason: &str) -> anyhow::Error {
    let reason = reason.to_ascii_lowercase();
    if reason.contains("resum")
        && [
            "not supported",
            "unsupported",
            "unknown name",
            "not enabled",
        ]
        .iter()
        .any(|s| reason.contains(s))
    {
        anyhow!("Server explicitly rejected session resumption as unsupported")
    } else {
        anyhow!("Request rejected. Check credentials, quota, model and session settings")
    }
}

async fn receive<S: AsyncRead + AsyncWrite + Unpin>(ws: &mut WebSocketStream<S>) -> Result<Value> {
    loop {
        let message = ws
            .next()
            .await
            .context("Server disconnected")?
            .map_err(|_| anyhow!("WebSocket receive failed"))?;
        match message {
            Message::Close(Some(frame)) => {
                return Err(rejection(&frame.reason)).context(format!("Close code {}", frame.code));
            }
            Message::Close(None) => bail!("Server closed without a status"),
            Message::Text(_) | Message::Binary(_) => {}
            _ => continue,
        }
        let v: Value = serde_json::from_slice(&message.into_data())
            .map_err(|_| anyhow!("Invalid server JSON"))?;
        if let Some(error) = v.get("error") {
            return Err(rejection(error["message"].as_str().unwrap_or_default()));
        }
        return Ok(v);
    }
}

async fn probe(mode: Mode<'_>, speech: &[u8]) -> Result<Option<String>> {
    let key = env::var("GEMINI_API_KEY").map_err(|_| anyhow!("Set GEMINI_API_KEY"))?;
    ensure!(
        !key.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "Invalid GEMINI_API_KEY format"
    );
    let (ws, _) = connect_async(format!("{ENDPOINT}?key={key}"))
        .await
        .map_err(|_| anyhow!("WebSocket connection failed"))?;
    exchange(ws, mode, speech).await
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut ws: WebSocketStream<S>,
    mode: Mode<'_>,
    speech: &[u8],
) -> Result<Option<String>> {
    let mut setup = json!({
        "model": "models/gemini-transcribe-live-1",
        "generationConfig": {"responseModalities": ["TEXT"]},
        "realtimeInputConfig": {"automaticActivityDetection": {"disabled": true}},
        "inputAudioTranscription": {"languageCodes": [], "mode": "VERBATIM"}
    });
    match mode {
        Mode::Baseline => {}
        Mode::Initial => setup["sessionResumption"] = json!({}),
        Mode::Resume(handle) => setup["sessionResumption"] = json!({"handle": handle}),
    }
    ws.send(Message::text(json!({"setup":setup}).to_string()))
        .await
        .map_err(|_| anyhow!("Setup send failed"))?;
    ensure!(
        receive(&mut ws).await?["setupComplete"].is_object(),
        "Setup failed"
    );
    eprintln!("Setup accepted");

    let turns = if matches!(mode, Mode::Baseline) { 2 } else { 1 };
    let mut latest = None;
    for turn in 1..=turns {
        let mut frames = speech.chunks(FRAME * 2);
        let mut clock = interval(Duration::from_millis(100));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut sent = false;
        let mut ended = false;
        let mut deadline = Instant::now() + Duration::from_secs(8);
        let mut finals = 0;
        ws.send(Message::text(r#"{"realtimeInput":{"activityStart":{}}}"#))
            .await
            .map_err(|_| anyhow!("Activity start failed"))?;
        loop {
            tokio::select! {
                biased;
                _ = sleep_until(deadline) => break,
                incoming = receive(&mut ws) => {
                    let v = incoming?;
                    if let Some(finalized) = v["serverContent"].get("inputTranscription") {
                        ensure!(ended, "Received a final before ending turn {turn}");
                        if finalized["text"].as_str().is_some_and(|t| !t.trim().is_empty()) {
                            finals += 1;
                            ensure!(finals == 1, "Duplicate final for turn {turn}");
                            if turn < turns {
                                break;
                            }
                        }
                    }
                    if sent && let Some(update) = v.get("sessionResumptionUpdate") {
                        latest = update["newHandle"].as_str()
                            .filter(|h| update["resumable"] == true && !h.trim().is_empty())
                            .filter(|h| !matches!(mode, Mode::Resume(old) if old == *h))
                            .map(str::to_owned);
                    }
                }
                _ = clock.tick(), if !ended => {
                    let input = if let Some(frame) = frames.next() {
                        sent = true;
                        json!({"audio":{"mimeType":"audio/pcm;rate=16000","data":STANDARD.encode(frame)}})
                    } else {
                        ended = true;
                        deadline = Instant::now() + Duration::from_secs(5);
                        json!({"activityEnd": {}})
                    };
                    ws.send(Message::text(json!({"realtimeInput":input}).to_string()))
                        .await.map_err(|_| anyhow!("Audio send failed"))?;
                }
            }
        }
        ensure!(ended, "Inconclusive — audio timed out");
        eprintln!("Turn {turn} received {finals} nonempty finals");
        ensure!(finals == 1, "Missing speech final for turn {turn}");
    }
    ws.close(None)
        .await
        .map_err(|_| anyhow!("WebSocket close failed"))?;
    ensure!(
        matches!(mode, Mode::Baseline) || latest.is_some(),
        "Inconclusive — no fresh resumable handle after sending audio"
    );
    Ok(latest)
}

#[tokio::test]
#[ignore = "requires GEMINI_API_KEY and CUE_TEST_PCM, sends two speech turns to Gemini"]
async fn gemini_baseline() -> Result<()> {
    timeout(Duration::from_secs(40), probe(Mode::Baseline, &audio()?))
        .await
        .context("Baseline timed out")??;
    Ok(())
}

#[tokio::test]
#[ignore = "requires GEMINI_API_KEY and CUE_TEST_PCM, sends synthetic speech to Gemini twice"]
async fn gemini_resumption() -> Result<()> {
    let pcm = audio()?;
    let limit = Duration::from_secs(25);
    let handle = timeout(limit, probe(Mode::Initial, &pcm))
        .await
        .context("First session timed out")?
        .context("First session")?
        .context("Missing session handle")?;
    timeout(limit, probe(Mode::Resume(&handle), &pcm))
        .await
        .context("Resume timed out")?
        .context("Resume")?;
    Ok(())
}

// Exercise the probe's pass/fail conditions without credentials or external I/O.
#[tokio::test(start_paused = true)]
async fn probe_requires_a_new_resumable_handle_and_a_final() {
    use tokio::io::duplex;
    use tokio_tungstenite::tungstenite::protocol::Role;
    for (new_handle, resumable, finals, pass) in [
        ("next", true, 1, true),
        ("next", false, 1, false),
        ("old", true, 1, false),
        ("", true, 1, false),
        ("next", true, 0, false),
        ("next", true, 2, false),
    ] {
        let (a, b) = duplex(1024);
        let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
        let respond = async {
            let setup = receive(&mut server).await.unwrap();
            assert_eq!(setup["setup"]["sessionResumption"]["handle"], "old");
            server
                .send(Message::text(r#"{"setupComplete":{}}"#))
                .await
                .unwrap();
            assert!(
                receive(&mut server).await.unwrap()["realtimeInput"]["activityStart"].is_object()
            );
            assert_eq!(
                receive(&mut server).await.unwrap()["realtimeInput"]["audio"]["data"],
                "AQI="
            );
            assert_eq!(
                receive(&mut server).await.unwrap()["realtimeInput"]["activityEnd"],
                json!({})
            );
            for _ in 0..finals {
                server
                    .send(Message::text(
                        r#"{"serverContent":{"inputTranscription":{"text":"word"}}}"#,
                    ))
                    .await
                    .unwrap();
            }
            let update =
                json!({"sessionResumptionUpdate":{"resumable":resumable,"newHandle":new_handle}});
            server
                .send(Message::text(update.to_string()))
                .await
                .unwrap();
        };
        let (result, ()) = tokio::join!(exchange(client, Mode::Resume("old"), &[1, 2]), respond);
        assert_eq!(result.is_ok(), pass);
    }
}
