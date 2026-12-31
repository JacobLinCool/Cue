use anyhow::{Context, Result, bail, ensure};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    *,
};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    Muted,
    #[default]
    Mic,
    System,
    Both,
}
impl Source {
    pub fn set(self, id: usize, on: bool) -> Self {
        let mut states = [self.inputs().contains(&0), self.inputs().contains(&1)];
        states[id] = on;
        match states {
            [true, true] => Self::Both,
            [true, false] => Self::Mic,
            [false, true] => Self::System,
            _ => Self::Muted,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Muted => t!("已靜音", "Muted"),
            Self::Mic => t!("麥克風", "Microphone"),
            Self::System => t!("系統音訊", "System audio"),
            Self::Both => t!("麥克風＋系統音訊", "Microphone and system audio"),
        }
    }
    pub fn inputs(self) -> &'static [usize] {
        match self {
            Self::Muted => &[],
            Self::Mic => &[0],
            Self::System => &[1],
            Self::Both => &[0, 1],
        }
    }
}

// The audio and error callbacks can run independently. Each fault is latched
// until the route is dropped, even if no more samples can enter its queue.
#[derive(Default)]
struct CaptureFaults {
    overflow: AtomicBool,
    device: AtomicBool,
}

#[derive(Clone)]
pub(crate) struct CaptureTx {
    samples: mpsc::Sender<Vec<i16>>,
    faults: Arc<CaptureFaults>,
}

pub(crate) struct CaptureRx {
    samples: mpsc::Receiver<Vec<i16>>,
    faults: Arc<CaptureFaults>,
}

pub(crate) fn capture_channel(capacity: usize) -> (CaptureTx, CaptureRx) {
    let (tx, rx) = mpsc::channel(capacity);
    let faults = Arc::new(CaptureFaults::default());
    (
        CaptureTx {
            samples: tx,
            faults: faults.clone(),
        },
        CaptureRx {
            samples: rx,
            faults,
        },
    )
}

impl CaptureTx {
    pub(crate) fn push(&self, samples: Vec<i16>) -> bool {
        if samples.is_empty() {
            return true;
        }
        match self.samples.try_send(samples) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.faults.overflow.store(true, Ordering::Relaxed);
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    pub(crate) fn device_error(&self) {
        self.faults.device.store(true, Ordering::Relaxed);
    }
}

impl CaptureRx {
    pub(crate) fn try_recv(&mut self) -> Result<Option<Vec<i16>>, &'static str> {
        let chunk = self.samples.try_recv();
        let overflow = self.faults.overflow.load(Ordering::Relaxed);
        let interrupted = self.faults.device.load(Ordering::Relaxed)
            || matches!(chunk, Err(mpsc::error::TryRecvError::Disconnected));
        match (overflow, interrupted) {
            (true, true) => Err(t!(
                "收音佇列已滿且裝置中斷，部分音訊遺失，請檢查裝置及連線後重新開啟",
                "Sound arrived too fast and the device stopped. Some audio was lost. Check the device and connection, then turn it on again"
            )),
            (true, false) => Err(t!(
                "收音佇列已滿，部分音訊遺失，請檢查連線後重新開啟",
                "Sound arrived too fast and some was lost. Check the connection, then turn it on again"
            )),
            (false, true) => Err(t!(
                "收音中斷，請檢查裝置後重新開啟",
                "The sound stopped. Check the device, then turn it on again"
            )),
            (false, false) => Ok(chunk.ok()),
        }
    }
}

pub const FRAME: usize = 1600;
#[derive(Default)]
pub struct Mixer {
    buffers: [VecDeque<i16>; 2],
}
impl Mixer {
    pub fn push(&mut self, (id, data): (usize, Vec<i16>)) -> Result<()> {
        let q = &mut self.buffers[id];
        ensure!(
            q.len() + data.len() <= 48000,
            t!(
                "積壓超過三秒，部分音訊遺失，請檢查連線後重新開啟",
                "Sound fell over three seconds behind and some was lost. Check the connection, then turn it on again"
            )
        );
        q.extend(data);
        Ok(())
    }
    pub fn clear(&mut self, id: usize) {
        self.buffers[id].clear()
    }
    pub fn levels(&self) -> [f32; 2] {
        std::array::from_fn(|i| {
            let peak = self.buffers[i]
                .iter()
                .take(FRAME)
                .map(|v| v.unsigned_abs())
                .max()
                .unwrap_or(0);
            (peak as f32 / 32768.).sqrt()
        })
    }
    pub fn remaining(&self) -> usize {
        self.buffers[0].len().max(self.buffers[1].len())
    }
    pub fn render(&mut self, mode: Source, n: usize) -> Vec<u8> {
        if mode == Source::Muted {
            return vec![0; 2 * n];
        }
        let mut out = Vec::with_capacity(2 * n);
        for _ in 0..n {
            let mut sample = 0i32;
            for &id in mode.inputs() {
                sample += self.buffers[id].pop_front().unwrap_or_default() as i32
            }
            // Equal gain, with headroom for two simultaneous full-scale signals.
            out.extend(((sample / mode.inputs().len() as i32) as i16).to_le_bytes());
        }
        out
    }
}
struct Converter {
    rate: u32,
    channels: usize,
    phase: u32,
    sum: f32,
    count: u32,
}
impl Converter {
    fn convert<T: Sample>(&mut self, data: &[T]) -> Vec<i16>
    where
        f32: FromSample<T>,
    {
        let mut out = Vec::with_capacity(data.len() / self.channels);
        for frame in data.chunks_exact(self.channels) {
            self.sum +=
                frame.iter().map(|v| v.to_sample::<f32>()).sum::<f32>() / self.channels as f32;
            self.count += 1;
            self.phase += 16000;
            while self.phase >= self.rate {
                self.phase -= self.rate;
                out.push(((self.sum / self.count as f32).clamp(-1., 1.) * 32767.) as i16);
            }
            if self.phase < 16000 {
                self.sum = 0.;
                self.count = 0
            }
        }
        out
    }
}
fn capture<T: SizedSample + Sample>(
    dev: &Device,
    cfg: StreamConfig,
    tx: CaptureTx,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    ensure!(
        cfg.sample_rate > 0 && cfg.channels > 0,
        t!("音源格式無效", "Invalid sound format")
    );
    let mut converter = Converter {
        rate: cfg.sample_rate,
        channels: cfg.channels as usize,
        phase: 0,
        sum: 0.,
        count: 0,
    };
    let err = tx.clone();
    Ok(dev.build_input_stream(
        cfg,
        move |data: &[T], _| {
            tx.push(converter.convert(data));
        },
        move |_| err.device_error(),
        Some(Duration::from_secs(6)),
    )?)
}
fn native(id: usize, tx: CaptureTx) -> Result<Stream> {
    let host = default_host();
    let (dev, cfg) = if id == 0 {
        let d = host
            .default_input_device()
            .context(t!("找不到預設麥克風", "No default microphone found"))?;
        let c = d.default_input_config()?;
        (d, c)
    } else {
        let d = host
            .default_output_device()
            .context(t!("找不到預設輸出", "No default output found"))?;
        // CPAL treats duplex CoreAudio devices as microphone inputs. Fail closed.
        ensure!(
            !d.supports_input(),
            t!(
                "此輸出裝置也有輸入通道，請改用獨立輸出裝置",
                "This output device also has inputs. Choose an output-only device"
            )
        );
        let c = d.default_output_config()?;
        (d, c)
    };
    match cfg.sample_format() {
        SampleFormat::F32 => capture::<f32>(&dev, cfg.config(), tx),
        SampleFormat::I16 => capture::<i16>(&dev, cfg.config(), tx),
        SampleFormat::I32 => capture::<i32>(&dev, cfg.config(), tx),
        SampleFormat::U16 => capture::<u16>(&dev, cfg.config(), tx),
        SampleFormat::F64 => capture::<f64>(&dev, cfg.config(), tx),
        _ => bail!(t!("不支援此音源格式", "This sound format is not supported")),
    }
}

pub(crate) enum Input {
    Native {
        _stream: Stream,
    },
    #[cfg(target_os = "linux")]
    Monitor {
        child: std::process::Child,
    },
}
#[cfg(target_os = "linux")]
impl Drop for Input {
    fn drop(&mut self) {
        if let Self::Monitor { child } = self {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
#[cfg(target_os = "linux")]
fn monitor(tx: CaptureTx) -> Result<Input> {
    use std::{
        io::Read,
        process::{Command, Stdio},
    };
    let output = Command::new("pactl")
        .arg("get-default-sink")
        .output()
        .context(t!("請安裝 pulseaudio-utils", "Install pulseaudio-utils"))?;
    let sink = std::str::from_utf8(&output.stdout)?.trim();
    ensure!(
        output.status.success() && !sink.is_empty(),
        t!(
            "找不到 PulseAudio 或 PipeWire 預設輸出",
            "No default PulseAudio or PipeWire output found"
        )
    );
    let mut child = Command::new("parec")
        .arg(format!("--device={sink}.monitor"))
        .args([
            "--raw",
            "--format=s16le",
            "--rate=16000",
            "--channels=1",
            "--latency-msec=40",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .context(t!("無法啟動 parec", "Could not start parec"))?;
    let mut pipe = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        let mut buf = [0u8; 640];
        while pipe.read_exact(&mut buf).is_ok() {
            let samples = buf
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(i16::from_le_bytes)
                .collect();
            if !tx.push(samples) {
                return;
            }
        }
        tx.device_error();
    });
    Ok(Input::Monitor { child })
}
impl Input {
    pub(crate) fn start(id: usize, tx: CaptureTx) -> Result<Self> {
        #[cfg(target_os = "linux")]
        if id == 1 {
            return monitor(tx);
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        if id == 1 {
            bail!(t!(
                "此平台不支援系統音訊",
                "System audio is not supported on this platform"
            ));
        }
        let err = if id == 0 {
            t!(
                "麥克風無法啟動，請檢查權限",
                "The microphone could not start. Check its permission"
            )
        } else {
            t!(
                "系統音訊無法啟動，請檢查權限和輸出裝置",
                "System audio could not start. Check its permission and the output device"
            )
        };
        let stream = native(id, tx).context(err)?;
        stream
            .play()
            .context(t!("音源啟動失敗", "The sound source could not start"))?;
        Ok(Self::Native { _stream: stream })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn decode(buf: Vec<u8>) -> Vec<i16> {
        buf.as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(i16::from_le_bytes)
            .collect()
    }
    #[test]
    fn routes() {
        assert_eq!(Source::default(), Source::Mic);
        for (mode, expected) in [
            (Source::Mic, 1000),
            (Source::System, 3000),
            (Source::Both, 2000),
        ] {
            let mut m = Mixer::default();
            for &id in mode.inputs() {
                m.push((id, vec![[1000, 3000][id]; FRAME])).unwrap()
            }
            assert_eq!(decode(m.render(mode, FRAME)), vec![expected; FRAME]);
            assert_eq!(m.remaining(), 0)
        }
    }
    #[test]
    fn silent_channel_and_headroom() {
        let mut m = Mixer::default();
        m.push((0, vec![32767, -32768, 2400])).unwrap();
        m.push((1, vec![32767, -32768])).unwrap();
        assert_eq!(m.levels(), [1., 1.]);
        assert_eq!(
            decode(m.render(Source::Both, 4)),
            vec![32767, -32768, 1200, 0]
        );
        assert_eq!(m.levels(), [0., 0.]);
    }
    #[test]
    fn two_clocks() {
        let mut m = Mixer::default();
        for (id, rate) in [44100, 48000].into_iter().enumerate() {
            let mut c = Converter {
                rate,
                channels: 2,
                phase: 0,
                count: 0,
                sum: 0.,
            };
            let signal = vec![[0.5f32, 0.0]; rate as usize];
            for buf in signal.chunks(137) {
                m.push((id, c.convert(buf.as_flattened()))).unwrap()
            }
            assert_eq!(m.buffers[id].len(), 16000)
        }
        let out = decode(m.render(Source::Both, 16000));
        assert_eq!(out.len(), 16000);
        assert!(out.iter().all(|&v| v == 8191));
    }
    #[test]
    fn mixer_rejects_excess_backlog_before_appending() {
        let mut m = Mixer::default();
        m.push((0, vec![0; 48000])).unwrap();
        assert!(m.push((0, vec![1])).is_err());
        assert_eq!(m.remaining(), 48000);
    }
}
