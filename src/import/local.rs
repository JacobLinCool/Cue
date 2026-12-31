//! Transcribes a file without sending it anywhere. The sentences are cut where
//! the speaker pauses, as they are during a live session.
use super::Event;
use crate::{
    Segment,
    audio::FRAME,
    live::{
        Frame,
        backup::{samples, spoken},
        stream::Turn,
    },
    local::{self, SPEECH},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::{
    fs::File,
    io::{BufReader, ErrorKind, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc::Sender,
};
use tokio::{process::Command, sync::oneshot};
use uuid::Uuid;

const FRAME_BYTES: usize = FRAME * 2;

/// A decoded copy, deleted when it is no longer needed.
struct Copy(PathBuf);

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(super) async fn run(
    path: &Path,
    data: &Path,
    langs: &[String],
    out: &Sender<Event>,
    stop: &mut oneshot::Receiver<()>,
) -> Result<Event> {
    ensure!(
        SPEECH.installed(data),
        t!(
            "尚未下載本機轉錄模型",
            "The local speech model is not downloaded"
        )
    );
    tokio::select! {
        biased;
        _ = stop => Ok(Event::Cancelled),
        result = transcribe(path, data, langs, out) => result,
    }
}

async fn transcribe(
    path: &Path,
    data: &Path,
    langs: &[String],
    out: &Sender<Event>,
) -> Result<Event> {
    let _ = out.send(Event::Progress(
        t!("正在讀取音檔…", "Reading the audio file…").into(),
    ));
    let copy = Copy(std::env::temp_dir().join(format!("cue-{}.wav", Uuid::new_v4().simple())));
    decode(path, &copy.0).await?;
    let (mut audio, bytes) = open(&copy.0)?;
    let model = local::backup(SPEECH.folder(data), langs.to_vec());
    let frames = bytes / FRAME_BYTES as u64;
    let mut segments = Vec::new();
    let mut turn = Turn::default();
    let mut percent = None;
    for i in 0..=frames {
        let mut pcm = vec![0; FRAME_BYTES];
        // The last frame is silence, which ends a sentence cut off by the file.
        if i < frames {
            audio
                .read_exact(&mut pcm)
                .context(t!("無法讀取音檔", "Could not read the audio file"))?;
        }
        if turn.frames.is_empty() {
            turn.feed(Frame { at: i / 10, pcm });
        } else {
            turn.push(pcm);
        }
        if turn.sealed || (i == frames && !turn.frames.is_empty()) {
            let turn = std::mem::take(&mut turn);
            let text = (model.ask(samples(&turn.frames)).await).map_err(|_| {
                anyhow!(t!(
                    "本機模型無法轉錄這個音檔",
                    "The local model could not transcribe this file"
                ))
            })?;
            if spoken(&text) {
                segments.push(Segment {
                    at: Some(turn.at),
                    text: text.trim().to_owned(),
                    marks: vec![],
                });
            }
            let done = i * 100 / frames.max(1);
            if percent.replace(done) != Some(done) {
                let _ = out.send(Event::Progress(tf!(
                    "在這台電腦上轉錄 {done}%",
                    "Transcribing on this computer {done}%"
                )));
            }
        }
    }
    ensure!(
        !segments.is_empty(),
        t!("音檔裡沒有聽到說話聲", "No speech was heard in the file")
    );
    Ok(Event::Done {
        segments,
        elapsed: frames / 10,
    })
}

async fn decode(path: &Path, copy: &Path) -> Result<()> {
    if !cfg!(target_os = "macos") {
        bail!(t!(
            "這個系統還不能在本機轉錄音檔",
            "This system cannot transcribe files on the computer yet"
        ));
    }
    let status = Command::new("/usr/bin/afconvert")
        .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
        .arg(path)
        .arg(copy)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status()
        .await;
    ensure!(
        status.is_ok_and(|s| s.success()),
        t!(
            "這台電腦無法讀取這個音檔，請先轉成 WAV、M4A 或 MP3",
            "This computer cannot read the file. Convert it to WAV, M4A or MP3 first"
        )
    );
    Ok(())
}

/// Skip to the sound of a WAV file. Returns the length of the sound in bytes.
fn open(path: &Path) -> Result<(BufReader<File>, u64)> {
    let mut file = BufReader::new(
        File::open(path).context(t!("無法讀取音檔", "Could not read the audio file"))?,
    );
    file.seek(SeekFrom::Start(12))?;
    loop {
        let mut head = [0; 8];
        match file.read_exact(&mut head) {
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                bail!(t!("音檔裡沒有聲音", "The audio file has no sound"))
            }
            result => result?,
        }
        let size = u32::from_le_bytes(head[4..].try_into().expect("four bytes"));
        if &head[..4] == b"data" {
            return Ok((file, size.into()));
        }
        file.seek_relative(i64::from(size) + i64::from(size % 2))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the model: CUE_DATA=folder that has models/ and CUE_SPEECH=audio file
    #[test]
    #[ignore = "requires the downloaded model below CUE_DATA and audio in CUE_SPEECH"]
    fn transcribes_a_file_offline() {
        let var = |name| PathBuf::from(std::env::var_os(name).unwrap());
        let engines = vec![super::super::Engine::Local(var("CUE_DATA"))];
        let (events, _cancel) =
            super::super::start(var("CUE_SPEECH"), engines, vec!["zh-TW".into()]);
        let last = events.iter().inspect(|e| println!("{e:?}")).last();
        assert!(matches!(last, Some(Event::Done { .. })));
    }
}
