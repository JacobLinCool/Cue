use crate::{
    audio::{FRAME, Source},
    routing::Routes,
};
use anyhow::{Result, anyhow, ensure};
use std::{path::PathBuf, pin::pin, sync::mpsc::Sender, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{mpsc, oneshot},
    time::{Instant, interval_at, timeout},
};
use tokio_tungstenite::WebSocketStream;

pub(crate) mod backup;
pub(crate) mod numbers;
mod recording;
#[cfg(test)]
pub(crate) use recording::header as wav_header;
pub(crate) mod script;
mod service;
pub(crate) mod stream;
#[cfg(test)]
mod tests;

pub use service::{PRESETS, Service};

pub const MODEL: &str = "gemini-transcribe-live-1";

pub(crate) const SAMPLE_RATE: u32 = 16_000;
const STOP_GRACE: Duration = Duration::from_secs(4);
const FRAME_TIME: Duration = Duration::from_millis(100);
// Sixty seconds of 16 kHz mono PCM, in addition to one outstanding turn.
const QUEUE_FRAMES: usize = 600;

/// Who writes the transcript at the moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    Gemini,
    /// A backup service, by the name people gave it.
    Service(String),
    /// The model on this computer.
    Local,
    /// Nobody. Audio is still captured, and recorded if that is on.
    Nothing,
}

/// Something that can write the transcript.
pub enum Transcriber {
    /// With its key, or none to use GEMINI_API_KEY.
    Gemini(String),
    Service(Service, String),
    /// The model on this computer, below this folder.
    Local(PathBuf),
}

/// Everything a live session needs to know before it starts.
pub struct Setup {
    pub langs: Vec<String>,
    pub source: Source,
    pub recording: Option<PathBuf>,
    /// In the order they are tried.
    pub transcribers: Vec<Transcriber>,
}

#[derive(Debug)]
pub enum Event {
    /// Audio is being captured. Transcription may still be connecting.
    Ready,
    Connecting,
    Using(Engine),
    /// Gemini refused the key, the language or the quota. The session goes on.
    Refused(String),
    Reconnecting,
    Reconnected,
    Gap(String),
    TurnStarted(u64),
    DeviceError(usize, u64, String),
    Active(Source),
    Levels([f32; 2]),
    Preview(String),
    Final(String),
    RecordingSaved(PathBuf),
    RecordingError(String),
    /// Writing failed for now and is tried again. Nothing is lost yet.
    RecordingDelayed(String),
    /// Holds the reason if something other than Stop ended the session.
    End(Option<String>),
}
pub type Change = (usize, bool, u64);

pub fn valid_api_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn start(
    out: Sender<Event>,
    setup: Setup,
) -> (oneshot::Sender<()>, mpsc::UnboundedSender<Change>) {
    let (control, changes) = mpsc::unbounded_channel();
    let (stop, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = out.send(Event::End(match run(&out, setup, rx, changes) {
            Ok(()) => None,
            Err(e) => Some(format!("{e:#}")),
        }));
    });
    (stop, control)
}

fn run(
    out: &Sender<Event>,
    setup: Setup,
    stop: oneshot::Receiver<()>,
    changes: mpsc::UnboundedReceiver<Change>,
) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    // Those before and after Gemini. Without it they are all one list.
    let mut order = [Vec::new(), Vec::new()];
    let mut gemini = None;
    let mut refused = None;
    for transcriber in setup.transcribers {
        let place = usize::from(gemini.is_some());
        match transcriber {
            Transcriber::Gemini(key) => {
                let key = if key.is_empty() {
                    std::env::var("GEMINI_API_KEY").unwrap_or_default()
                } else {
                    key
                };
                if valid_api_key(&key) {
                    gemini = Some(key);
                } else if !key.is_empty() {
                    refused = Some("請檢查 Gemini API Key");
                }
            }
            Transcriber::Service(service, key) => {
                // One wrong address must not take the other transcribers down.
                let name = service.name.clone();
                match service.backup(key, setup.langs.clone()) {
                    Ok(backup) => order[place].push(backup),
                    Err(e) => {
                        let _ = out.send(Event::Refused(format!("無法使用「{name}」。{e}")));
                    }
                }
            }
            #[cfg(feature = "local-asr")]
            Transcriber::Local(data) => {
                let dir = crate::local::SPEECH.folder(&data);
                order[place].push(crate::local::backup(dir, setup.langs.clone()));
            }
            #[cfg(not(feature = "local-asr"))]
            Transcriber::Local(_) => {}
        }
    }
    let order = backup::Order {
        before: &order[0],
        after: &order[1],
    };
    // A recording needs no transcriber at all.
    if gemini.is_none() {
        let enough = !order.is_empty() || setup.recording.is_some();
        ensure!(enough, refused.unwrap_or("請在設定選擇轉錄模型"));
        if let Some(message) = refused {
            let _ = out.send(Event::Refused(message.into()));
        }
    }
    let connect = gemini.as_ref().map(|key| || stream::connect(key));
    let result = rt.block_on(session(
        out,
        &setup.langs,
        stop,
        connect,
        order,
        Capture::new(setup.source, changes),
        setup.recording,
    ));
    // A cancelled DNS lookup may still be running on Tokio's blocking pool.
    rt.shutdown_background();
    result
}

pub(crate) struct Frame {
    pub at: u64,
    pub pcm: Vec<u8>,
}

/// Capture and recording come first and depend on nothing else. Whatever
/// happens to the transcribers, they run until Stop, unless there is neither a
/// recording nor anything left that could transcribe.
async fn session<S, F, Fut>(
    out: &Sender<Event>,
    langs: &[String],
    stop: oneshot::Receiver<()>,
    connect: Option<F>,
    order: backup::Order<'_>,
    mut capture: Capture,
    recording: Option<PathBuf>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnMut() -> Fut,
    Fut: Future<Output = stream::Result<WebSocketStream<S>>>,
{
    let (tx, rx) = mpsc::channel(QUEUE_FRAMES);
    let mut recorder = recording.and_then(|path| recording::Recorder::start(path, out));
    let recorded = recorder.is_some();
    let mut samples = 0u64;
    let mut behind = false;
    // Tap the mixer exactly once. Replayed turns and socket renewals never enter
    // this path, and even a frame refused by a full network queue is recorded.
    let mut enqueue = |pcm: Vec<u8>| {
        if let Some(active) = &recorder
            && !active.append(&pcm, out)
        {
            recorder = None;
        }
        let at = samples / u64::from(SAMPLE_RATE);
        samples += (pcm.len() / 2) as u64;
        // The queue fills only while Gemini is away and nothing can stand in.
        // Losing the transcript of a while must not end the session.
        let full = matches!(
            tx.try_send(Frame { at, pcm }),
            Err(mpsc::error::TrySendError::Full(_))
        );
        if full && !behind {
            let at = crate::stamp(at);
            let _ = out.send(Event::Gap(if recorder.is_some() {
                format!("連不上轉錄服務，{at} 起有部分內容沒有轉錄。錄音仍在繼續，之後可在「錄音檔」重新轉錄。")
            } else {
                format!("連不上轉錄服務，{at} 起有部分內容沒有轉錄。恢復連線後會繼續。")
            }));
        }
        // One message per outage: wait until the queue has drained again.
        behind = full || (behind && tx.capacity() < QUEUE_FRAMES / 2);
    };
    let _ = out.send(Event::Ready);
    let lines = backup::Lines::new(langs, out, order, recorded);
    let mut transport = pin!(stream::transcribe(connect, &lines, rx));
    let finished = tokio::select! {
        biased;
        result = &mut transport => Some(result),
        () = capture.run(stop, out, &mut enqueue) => None,
    };
    // A transport failure can cancel capture while samples are still queued in
    // the devices. Drain them even in that case, preserving the first error.
    capture.drain(out, &mut enqueue);
    drop(tx);
    // Let storage flush in parallel with the final network response. The
    // writer and transport share one stop deadline.
    let grace = if order.is_empty() {
        STOP_GRACE
    } else {
        backup::STOP_GRACE
    };
    let stopped = std::time::Instant::now();
    let pending = recorder.map(recording::Recorder::stop);
    let result = match finished {
        Some(result) => result,
        None => timeout(grace, transport)
            .await
            .unwrap_or_else(|_| Err(anyhow!("傳送或定稿逾時"))),
    };
    if result.is_err() {
        let _ = out.send(Event::Gap(
            "轉錄中斷，末段音訊可能遺失，請核對逐字稿。".into(),
        ));
    }
    if let Some(pending) = pending {
        pending.wait(out, grace.saturating_sub(stopped.elapsed()));
    }
    result
}

struct Capture {
    mode: Source,
    changes: mpsc::UnboundedReceiver<Change>,
    routes: Routes,
    revisions: [u64; 2],
}

impl Capture {
    fn new(mode: Source, changes: mpsc::UnboundedReceiver<Change>) -> Self {
        Self {
            mode,
            changes,
            routes: Routes::default(),
            revisions: [0; 2],
        }
    }

    async fn run(
        &mut self,
        mut stop: oneshot::Receiver<()>,
        out: &Sender<Event>,
        mut enqueue: impl FnMut(Vec<u8>),
    ) {
        while let Ok((id, on, rev)) = self.changes.try_recv() {
            self.mode = self.mode.set(id, on);
            self.revisions[id] = rev;
        }
        for &id in self.mode.inputs() {
            self.routes.change(id, true);
        }
        let mut previous = None;
        let mut clock = interval_at(Instant::now() + 2 * FRAME_TIME, FRAME_TIME);
        loop {
            tokio::select! {
                biased;
                _ = &mut stop => return,
                Some((id, on, revision)) = self.changes.recv() => {
                    self.revisions[id] = revision;
                    self.routes.change(id, on);
                }
                _ = clock.tick() => {
                    self.pump(out);
                    let active = self.routes.active;
                    if previous != Some(active) {
                        let _ = out.send(Event::Active(active));
                        previous = Some(active);
                    }
                    let _ = out.send(Event::Levels(self.routes.mixer.levels()));
                    enqueue(self.routes.mixer.render(active, FRAME));
                }
            }
        }
    }

    fn drain(&mut self, out: &Sender<Event>, mut enqueue: impl FnMut(Vec<u8>)) {
        while let Ok((id, on, _)) = self.changes.try_recv() {
            if !on {
                self.routes.change(id, false);
            }
        }
        self.pump(out);
        self.routes.stop();
        while self.routes.mixer.remaining() > 0 {
            let n = FRAME.min(self.routes.mixer.remaining());
            enqueue(self.routes.mixer.render(self.routes.active, n));
        }
    }

    fn pump(&mut self, out: &Sender<Event>) {
        for (id, msg) in self.routes.pump() {
            let _ = out.send(Event::DeviceError(id, self.revisions[id], msg));
        }
    }
}
