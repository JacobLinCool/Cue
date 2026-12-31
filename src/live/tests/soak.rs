// Opt-in and billable. Streams a long recording to Gemini in real time through
// the same transport and queue size the app uses, and reports whether the
// session keeps up. Run it with
//
//   GEMINI_API_KEY=... CUE_SOAK_AUDIO=meeting.wav \
//     cargo test --locked --lib --no-default-features gemini_soak -- --ignored --nocapture
//
// CUE_SOAK_AUDIO is a 16 kHz mono 16-bit WAV, such as one of Cue's own
// recordings, or raw PCM in the same format. CUE_SOAK_LANGS defaults to
// "zh-TW, en-US". The key, the URL and server diagnostics are never printed;
// finals are, since they are the transcript of the audio you chose.
use super::*;
use crate::stamp;
use anyhow::{Context, bail};
use std::time::Instant as Wall;

fn samples(bytes: &[u8]) -> Result<&[u8]> {
    if !bytes.starts_with(b"RIFF") {
        ensure!(bytes.len().is_multiple_of(2), "raw PCM must be 16-bit");
        return Ok(bytes);
    }
    ensure!(bytes.get(8..12) == Some(b"WAVE"), "not a WAV file");
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into()?) as usize;
        let body = at + 8;
        if id == b"fmt " {
            let fmt = bytes.get(body..body + 16).context("short fmt chunk")?;
            let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            let rate = u32::from_le_bytes(fmt[4..8].try_into()?);
            let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            ensure!(
                (channels, rate, bits) == (1, SAMPLE_RATE, 16),
                "expected 16 kHz mono 16-bit audio, got {channels} ch {rate} Hz {bits}-bit"
            );
        }
        if id == b"data" {
            let end = (body + size).min(bytes.len());
            return Ok(&bytes[body..end - (end - body) % 2]);
        }
        at = body + size + size % 2;
    }
    bail!("no data chunk")
}

#[derive(Default)]
struct Tally {
    turns: usize,
    finals: usize,
    dropped: usize,
    reconnects: usize,
    gaps: Vec<String>,
    max_lag: f64,
}

#[tokio::test]
#[ignore = "requires GEMINI_API_KEY and CUE_SOAK_AUDIO, streams the whole file to Gemini in real time"]
async fn gemini_soak() -> Result<()> {
    let key = std::env::var("GEMINI_API_KEY").context("set GEMINI_API_KEY")?;
    ensure!(valid_api_key(&key), "unexpected key format");
    let path = std::env::var_os("CUE_SOAK_AUDIO").context("set CUE_SOAK_AUDIO")?;
    let bytes = std::fs::read(path)?;
    let pcm = samples(&bytes)?.to_vec();
    let langs: Vec<String> = std::env::var("CUE_SOAK_LANGS")
        .unwrap_or_else(|_| "zh-TW, en-US".into())
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    let total = pcm.len() / 2 / SAMPLE_RATE as usize;
    println!(
        "soak: {} min {} s of audio, languages {langs:?}",
        total / 60,
        total % 60
    );

    let begun = Wall::now();
    let (out, events) = std::sync::mpsc::channel::<Event>();
    // Log events as they arrive, with the backlog each new turn reveals.
    let logger = std::thread::spawn(move || {
        let mut t = Tally::default();
        let mut previewed = false;
        for event in events {
            let now = begun.elapsed().as_secs_f64();
            let clock = format!("{:02}:{:04.1}", (now / 60.) as u64, now % 60.);
            match event {
                Event::TurnStarted(at) => {
                    t.turns += 1;
                    previewed = false;
                    let lag = now - at as f64;
                    t.max_lag = t.max_lag.max(lag);
                    if lag > 5. {
                        println!("[{clock}] turn at {} starts {lag:.1} s late", stamp(at));
                    }
                }
                Event::Preview(text) if text.is_empty() && previewed => {
                    t.dropped += 1;
                    println!("[{clock}] turn finished without a final");
                }
                Event::Preview(text) => previewed |= !text.is_empty(),
                Event::Final(text) => {
                    t.finals += 1;
                    println!("[{clock}] final: {text}");
                }
                Event::Reconnecting => {
                    t.reconnects += 1;
                    println!("[{clock}] reconnecting");
                }
                Event::Gap(msg) => {
                    println!("[{clock}] GAP: {msg}");
                    t.gaps.push(msg);
                }
                _ => {}
            }
        }
        t
    });

    let (tx, rx) = mpsc::channel(QUEUE_FRAMES);
    // The app's capture loop, minus devices: one frame every 100 ms. The app
    // carries on when the queue is full, but here it means speech was lost.
    let producer = async move {
        let mut clock = tokio::time::interval(FRAME_TIME);
        let mut deepest = 0;
        for (i, chunk) in pcm.chunks(FRAME * 2).enumerate() {
            clock.tick().await;
            let frame = Frame {
                at: (i / 10) as u64,
                pcm: chunk.to_vec(),
            };
            if tx.try_send(frame).is_err() {
                bail!("the queue is full at {}", stamp((i / 10) as u64));
            }
            deepest = deepest.max(QUEUE_FRAMES - tx.capacity());
        }
        Ok(deepest)
    };
    let (deepest, result) = {
        let lines = backup::Lines::new(&langs, &out, Default::default(), false);
        let transport = stream::transcribe(Some(|| stream::connect(&key)), &lines, rx);
        tokio::join!(producer, transport)
    };
    drop(out);
    let t = logger.join().expect("logger");
    let wall = begun.elapsed().as_secs();
    println!(
        "soak done in {} min {} s: {} turns, {} finals, {} without a final, {} reconnects, \
         {} gaps, deepest queue {:?} frames, latest turn start {:.1} s behind",
        wall / 60,
        wall % 60,
        t.turns,
        t.finals,
        t.dropped,
        t.reconnects,
        t.gaps.len(),
        deepest.as_ref().ok(),
        t.max_lag
    );
    result?;
    deepest?;
    ensure!(t.gaps.is_empty(), "gaps: {:?}", t.gaps);
    Ok(())
}
