//! Transcribers other than Gemini. They are used before it or take over when it
//! cannot be used, as people have ordered them. Each one receives a whole turn and answers with its text, so a switch never splits a sentence
//! and never repeats one that is already final.
use super::{Engine, Event, FRAME_TIME, stream::Turn};
use std::{
    pin::Pin,
    sync::{Arc, Mutex, mpsc::Sender},
    time::Duration,
};
use tokio::{
    sync::mpsc::Receiver,
    time::{Instant, timeout},
};

/// Longer than a 15-second turn needs, short enough to try the next one.
const REPLY_WAIT: Duration = Duration::from_secs(20);
/// A backup that failed rests, so each later turn does not wait for it again.
const REST: Duration = Duration::from_secs(30);
const REST_REFUSED: Duration = Duration::from_secs(300);
/// Frames of new speech between two previews.
const PREVIEW_EVERY: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// May work again soon: the network, a busy server, a timeout.
    Temporary,
    /// Will not work until someone changes a setting.
    Refused,
}

pub(crate) type Pcm = Arc<[i16]>;
pub(crate) type Reply = Pin<Box<dyn Future<Output = Result<String, Trouble>> + Send>>;

pub(crate) struct Backup {
    engine: Engine,
    run: Box<dyn Fn(Pcm) -> Reply + Send + Sync>,
    /// Fast and free enough to transcribe a sentence again while it grows.
    previews: bool,
    resting: Mutex<Option<Instant>>,
}

impl Backup {
    pub(crate) fn new(
        engine: Engine,
        previews: bool,
        run: impl Fn(Pcm) -> Reply + Send + Sync + 'static,
    ) -> Self {
        Self {
            engine,
            run: Box::new(run),
            previews,
            resting: Mutex::new(None),
        }
    }

    pub(crate) fn ask(&self, pcm: Pcm) -> Reply {
        (self.run)(pcm)
    }

    fn ready(&self) -> bool {
        let resting = *self.resting.lock().expect("never panics");
        resting.is_none_or(|until| Instant::now() >= until)
    }
}

/// The transcribers that people prefer over Gemini, and those that stand in for it.
#[derive(Clone, Copy, Default)]
pub(super) struct Order<'a> {
    pub before: &'a [Backup],
    pub after: &'a [Backup],
}

impl<'a> Order<'a> {
    fn all(self) -> impl Iterator<Item = &'a Backup> {
        self.before.iter().chain(self.after)
    }

    pub fn is_empty(self) -> bool {
        self.before.is_empty() && self.after.is_empty()
    }
}

/// What every transcriber of one session shares.
pub(super) struct Lines<'a> {
    pub langs: &'a [String],
    pub out: &'a Sender<Event>,
    pub order: Order<'a>,
    /// The audio is also kept on disk, so the session is worth keeping open
    /// even while nothing can transcribe it.
    pub recording: bool,
    engine: Mutex<Option<Engine>>,
}

impl<'a> Lines<'a> {
    pub fn new(
        langs: &'a [String],
        out: &'a Sender<Event>,
        order: Order<'a>,
        recording: bool,
    ) -> Self {
        Self {
            langs,
            out,
            order,
            recording,
            engine: Mutex::new(None),
        }
    }

    /// Report the transcriber in use, once per change.
    pub fn using(&self, engine: Engine) {
        let mut current = self.engine.lock().expect("never panics");
        if current.as_ref() != Some(&engine) {
            let _ = self.out.send(Event::Using(engine.clone()));
            *current = Some(engine);
        }
    }

    /// Whether the next turn should not go to Gemini.
    pub fn preferred(&self) -> bool {
        self.order.before.iter().any(Backup::ready)
    }

    /// Give a turn to those before Gemini. Returns false if none of them answers.
    pub async fn first(&self, turn: &mut Turn, rx: &mut Receiver<super::Frame>) -> bool {
        let before = Order {
            after: &[],
            ..self.order
        };
        self.answer(before, turn, rx).await
    }

    /// Collect the rest of a turn, then send its final from the first backup
    /// that answers.
    async fn answer(
        &self,
        order: Order<'_>,
        turn: &mut Turn,
        rx: &mut Receiver<super::Frame>,
    ) -> bool {
        let previewer = order.all().find(|b| b.previews && b.ready());
        let mut preview: Option<Reply> = None;
        let mut previewed = 0;
        while !turn.sealed {
            if let Some(backup) = previewer
                && preview.is_none()
                && rx.is_empty()
                && turn.frames.len() >= previewed + PREVIEW_EVERY
            {
                previewed = turn.frames.len();
                preview = Some((backup.run)(samples(&turn.frames)));
            }
            tokio::select! {
                biased;
                frame = rx.recv() => match frame {
                    Some(frame) => turn.push(frame.pcm),
                    None => turn.sealed = true,
                },
                text = async { preview.as_mut().expect("guarded").await }, if preview.is_some() => {
                    preview = None;
                    if let Ok(text) = text && spoken(&text) {
                        let _ = self.out.send(Event::Preview(text));
                    }
                }
            }
        }
        let pcm = samples(&turn.frames);
        for backup in order.all().filter(|b| b.ready()) {
            let reply = timeout(REPLY_WAIT, (backup.run)(pcm.clone()))
                .await
                .unwrap_or(Err(Trouble::Temporary));
            match reply {
                Ok(text) => {
                    self.using(backup.engine.clone());
                    // Room noise has no words. Clear what was previewed of it.
                    let _ = self.out.send(if spoken(&text) {
                        Event::Final(text.trim().to_owned())
                    } else {
                        Event::Preview(String::new())
                    });
                    return true;
                }
                Err(trouble) => {
                    let rest = match trouble {
                        Trouble::Temporary => REST,
                        Trouble::Refused => REST_REFUSED,
                    };
                    *backup.resting.lock().expect("never panics") = Some(Instant::now() + rest);
                }
            }
        }
        false
    }

    /// Give a turn to every backup in order, and say so if none of them answers.
    pub async fn finish(&self, turn: &mut Turn, rx: &mut Receiver<super::Frame>) {
        if self.answer(self.order, turn, rx).await {
            return;
        }
        let _ = self.out.send(Event::Preview(String::new()));
        // One message per outage. The turns after the first change nothing.
        let silent = *self.engine.lock().expect("never panics") == Some(Engine::Nothing);
        if !silent {
            let from = crate::stamp(turn.at);
            let _ = self.out.send(Event::Gap(if self.recording {
                tf!("{from} 起暫時無法轉錄，錄音仍在繼續。之後可在「錄音檔」重新轉錄。", "No transcription since {from}. Recording goes on, and you can transcribe it later under “Recordings”.")
            } else {
                tf!("{from} 起暫時無法轉錄，這段時間的內容不會寫入筆記。", "No transcription since {from}. What is said now will not be in the note.")
            }));
        }
        self.using(Engine::Nothing);
    }
}

/// Whether a transcript has any words, not only punctuation.
pub(crate) fn spoken(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

pub(crate) fn samples(frames: &[Vec<u8>]) -> Pcm {
    frames
        .iter()
        .flat_map(|f| f.as_chunks::<2>().0)
        .map(|s| i16::from_le_bytes(*s))
        .collect()
}

/// Stop waits longer when the last turn may have to go through a backup.
pub(super) const STOP_GRACE: Duration = Duration::from_secs(8);
const _: () = assert!(PREVIEW_EVERY as u128 * FRAME_TIME.as_millis() < 1000);
