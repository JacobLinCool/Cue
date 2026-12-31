//! Opt-in recording of the mix, independent of transcription and its retries.
use super::{Event, SAMPLE_RATE};
use std::{
    fs::OpenOptions,
    io::{self, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc::{
            Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel,
        },
    },
    thread,
    time::Duration,
};

// Ten minutes, about 19 MB. The recording is what a session falls back on when
// nothing can transcribe, so a disk that is busy, full or briefly gone gets time
// to come back. It must not block the live transport or grow RAM forever.
const QUEUE_FRAMES: usize = 6000;
const RETRY: Duration = Duration::from_secs(1);
const HEADER: u64 = 44;
const MAX_BYTES: u32 = u32::MAX - 36;

pub(super) struct Recorder {
    queue: SyncSender<Vec<u8>>,
    completion: Completion,
    disk: Arc<Disk>,
}

/// What the writer and the session tell each other besides audio.
#[derive(Default)]
struct Disk(AtomicU8);
impl Disk {
    const FAILING: u8 = 1;
    const STOPPING: u8 = 2;

    /// Whether a write has failed since this was last asked.
    fn take_failure(&self) -> bool {
        self.0.fetch_and(!Self::FAILING, Ordering::Relaxed) & Self::FAILING != 0
    }
}

// Only the session thread emits events. A disk that unblocks after the stop
// deadline can never send a late notification into the next notebook.
pub(super) struct Completion(Receiver<io::Result<Option<PathBuf>>>);

fn report(out: &Sender<Event>, message: String) {
    let _ = out.send(Event::RecordingError(message));
}

impl Recorder {
    pub(super) fn start(path: PathBuf, out: &Sender<Event>) -> Option<Self> {
        let (queue, rx) = sync_channel(QUEUE_FRAMES);
        let (done, completion) = channel();
        let disk = Arc::new(Disk::default());
        let writer = disk.clone();
        let task = thread::Builder::new()
            .name("cue-wav".into())
            .spawn(move || {
                // Publish the outcome before disconnecting rx so append can
                // deliver a specific error without waiting on the audio path.
                let _ = done.send(record(path, &rx, &writer));
            });
        if let Err(e) = task {
            report(
                out,
                tf!(
                    "無法啟動錄音檔寫入程序。{e}",
                    "Could not start writing the recording. {e}"
                ),
            );
            return None;
        }
        Some(Self {
            queue,
            completion: Completion(completion),
            disk,
        })
    }

    pub(super) fn append(&self, pcm: &[u8], out: &Sender<Event>) -> bool {
        if self.disk.take_failure() {
            let _ = out.send(Event::RecordingDelayed(
                t!("錄音檔暫時無法寫入，正在重試。請檢查磁碟空間，錄音內容會先保留在記憶體。", "The recording cannot be written right now. Cue is trying again and keeps the sound in memory. Check the disk space.").into(),
            ));
        }
        match self.queue.try_send(pcm.to_vec()) {
            Ok(()) => return true,
            Err(TrySendError::Full(_)) => report(
                out,
                t!("磁碟寫入速度不足，已停止儲存錄音，檔案可能只包含前段音訊。", "The disk is too slow, so the recording stopped. The file may have only the first part.").into(),
            ),
            Err(TrySendError::Disconnected(_)) => self.completion.wait(out, Duration::ZERO),
        }
        false
    }

    pub(super) fn stop(self) -> Completion {
        self.disk.0.fetch_or(Disk::STOPPING, Ordering::Relaxed);
        drop(self.queue);
        self.completion
    }
}

impl Completion {
    pub(super) fn wait(&self, out: &Sender<Event>, budget: Duration) {
        match self.0.recv_timeout(budget) {
            Ok(Ok(Some(path))) => {
                let _ = out.send(Event::RecordingSaved(path));
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => report(
                out,
                tf!("錄音檔寫入失敗。{e}", "Could not write the recording. {e}"),
            ),
            Err(RecvTimeoutError::Timeout) => report(
                out,
                t!(
                    "等待錄音檔寫入逾時，檔案可能不完整。",
                    "Writing the recording took too long. The file may be incomplete."
                )
                .into(),
            ),
            Err(RecvTimeoutError::Disconnected) => report(
                out,
                t!(
                    "錄音檔寫入程序中斷，檔案可能不完整。",
                    "Writing the recording was interrupted. The file may be incomplete."
                )
                .into(),
            ),
        }
    }
}

/// Write until it works or the session stops. Each attempt starts at a known
/// position, so a write that failed halfway leaves nothing behind.
fn persist(disk: &Disk, mut write: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut warned = false;
    loop {
        match write() {
            Err(_) if disk.0.load(Ordering::Relaxed) & Disk::STOPPING == 0 => {
                // Once per outage, not once per attempt.
                if !std::mem::replace(&mut warned, true) {
                    disk.0.fetch_or(Disk::FAILING, Ordering::Relaxed);
                }
                thread::sleep(RETRY);
            }
            result => return result,
        }
    }
}

fn record(path: PathBuf, rx: &Receiver<Vec<u8>>, disk: &Disk) -> io::Result<Option<PathBuf>> {
    let mut frames = rx.iter().peekable();
    if frames.peek().is_none() {
        return Ok(None);
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    let mut bytes = 0;
    file.write_all(&header(bytes))?;
    for pcm in frames {
        let end = HEADER + u64::from(bytes);
        bytes = next_size(bytes, pcm.len())?;
        // Keep the prefix playable even if the app exits before Stop. Advertise
        // only complete PCM writes, never queued audio or a partial last frame.
        persist(disk, || {
            file.seek(SeekFrom::Start(end))?;
            file.write_all(&pcm)?;
            file.rewind()?;
            file.write_all(&header(bytes))
        })?;
    }
    file.sync_all()?;
    Ok(Some(path))
}

fn next_size(bytes: u32, additional: usize) -> io::Result<u32> {
    u32::try_from(additional)
        .ok()
        .and_then(|n| bytes.checked_add(n))
        .filter(|&n| n <= MAX_BYTES)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::FileTooLarge,
                t!(
                    "已達 WAV 檔案大小上限",
                    "The WAV file has reached its size limit"
                ),
            )
        })
}

pub(crate) fn header(bytes: u32) -> [u8; 44] {
    let mut h = [0; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + bytes).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // Linear PCM.
    h[22..24].copy_from_slice(&1u16.to_le_bytes()); // Mono.
    h[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    h[28..32].copy_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&bytes.to_le_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_disk_cannot_block_capture_or_late_report_success() {
        let (out, events) = channel();
        let (queue, rx) = sync_channel(1);
        let (done, completion) = channel();
        let writer = Recorder {
            queue,
            completion: Completion(completion),
            disk: Arc::default(),
        };
        assert!(writer.append(&[1, 2], &out));
        assert!(!writer.append(&[3, 4], &out));
        drop(writer);
        assert_eq!(rx.into_iter().collect::<Vec<_>>(), [vec![1, 2]]);
        assert!(matches!(events.try_recv(), Ok(Event::RecordingError(_))));
        assert!(done.send(Ok(Some("stale.wav".into()))).is_err());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn a_failed_write_is_retried_and_reported_once() {
        let (out, events) = channel();
        let (queue, _rx) = sync_channel(4);
        let disk = Arc::new(Disk::default());
        let mut failures = 2;
        persist(&disk, || {
            if failures == 0 {
                return Ok(());
            }
            failures -= 1;
            Err(io::ErrorKind::StorageFull.into())
        })
        .unwrap();
        let writer = Recorder {
            queue,
            completion: Completion(channel().1),
            disk: disk.clone(),
        };
        assert!(writer.append(&[1, 2], &out) && writer.append(&[3, 4], &out));
        assert!(matches!(events.try_recv(), Ok(Event::RecordingDelayed(m)) if m.contains("重試")));
        assert!(events.try_recv().is_err());
        // After Stop there is nobody to wait for.
        drop(writer.stop());
        assert!(persist(&disk, || Err(io::ErrorKind::StorageFull.into())).is_err());
    }

    #[test]
    fn stop_does_not_wait_past_the_remaining_budget() {
        let (out, events) = channel();
        let (done, completion) = channel();
        Completion(completion).wait(&out, Duration::ZERO);
        assert!(matches!(events.try_recv(), Ok(Event::RecordingError(m)) if m.contains("逾時")));
        assert!(done.send(Ok(Some("stale.wav".into()))).is_err());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn no_frames_leave_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.wav");
        let (out, events) = channel();
        Recorder::start(path.clone(), &out)
            .unwrap()
            .stop()
            .wait(&out, Duration::from_secs(1));
        assert!(!path.exists());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn wav_size_never_wraps() {
        let last_even = MAX_BYTES - 1;
        assert_eq!(next_size(last_even - 2, 2).unwrap(), last_even);
        assert!(next_size(last_even, 2).is_err());
        assert!(next_size(last_even, 3200).is_err());
    }
}
