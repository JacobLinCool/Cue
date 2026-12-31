//! Models that run on this computer. They are downloaded on request, are not
//! part of the app, and never send anything anywhere.
use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Debug)]
struct Asset {
    name: &'static str,
    size: u64,
    sha256: &'static str,
}

/// A model that people can download. The revision in `base` is pinned, so the
/// checksums always describe the files.
#[derive(Debug)]
pub struct Package {
    pub id: &'static str,
    pub name: &'static str,
    base: &'static str,
    assets: &'static [Asset],
    /// Needs llama.cpp to run, which is downloaded along with the first of these.
    pub served: bool,
}

/// Chinese and English speech, quantized to 8 bits by the sherpa-onnx project.
pub static SPEECH: Package = Package {
    id: "x-asr-zh-en",
    name: "X-ASR",
    base: "https://huggingface.co/csukuangfj2/sherpa-onnx-x-asr-zipformer-transducer-zh-en-punct-int8-2026-06-03/resolve/ce812cc05d858539a68dd42e86f4fd7a9ce1acf0",
    assets: ASSETS,
    served: false,
};
/// Chooses one of several answers without generating any text.
pub static CHOOSER: Package = Package {
    id: "d1-2b",
    name: "Liquid d1-2B",
    base: "https://huggingface.co/LiquidAI/d1-2B-GGUF/resolve/929bede74eacc1f46df9785207e979717818c639",
    assets: &[Asset {
        name: "d1-2B-Q4_K_M.gguf",
        size: 1_099_636_928,
        sha256: "cffbc50726df43a4e398253e160e3ea1f36ae9c8707082eabe1744016f97220a",
    }],
    served: true,
};
pub static WRITER: Package = Package {
    id: "qwen3.5-4b",
    name: "Qwen3.5-4B",
    base: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523",
    assets: &[Asset {
        name: "Qwen3.5-4B-Q4_K_M.gguf",
        size: 2_740_937_888,
        sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
    }],
    served: true,
};
/// Needs less memory than `WRITER` and strays from the draft more often.
pub static SMALL_WRITER: Package = Package {
    id: "minicpm5-2b",
    name: "MiniCPM5-2B",
    base: "https://huggingface.co/openbmb/MiniCPM5-2B-GGUF/resolve/8ad02b786ab81e33d465e1c80562640c55ab2877",
    assets: &[Asset {
        name: "MiniCPM5-2B-Q4_K_M.gguf",
        size: 1_561_318_368,
        sha256: "ec2d5801640099e97d8d7e8003ad4d81f336e757811f03a26173dddf386602fd",
    }],
    served: true,
};
pub static PACKAGES: [&Package; 4] = [&SPEECH, &WRITER, &SMALL_WRITER, &CHOOSER];

/// The release of llama.cpp that runs the served models.
const RUNTIME: &str = "llama-b13805";
const RUNTIME_BASE: &str = "https://github.com/ggml-org/llama.cpp/releases/download/b13805";
const RUNTIME_ASSETS: &[Asset] = &[Asset {
    name: "llama-b13805-bin-macos-arm64.tar.gz",
    size: 17_971_972,
    sha256: "5b5650479549b1f7d0d0a72d3155908a367d853402b3793b78609d8e15c6841b",
}];
/// Two models may be downloaded at a time, but they share one runtime.
static RUNTIME_LOCK: Mutex<()> = Mutex::new(());

const ASSETS: &[Asset] = &[
    Asset {
        name: "tokens.txt",
        size: 58_806,
        sha256: "b818a60878b9aae978cbb8ad594acbd403d76d1af2e31ef4197c84e2dbdba27c",
    },
    Asset {
        name: "encoder-epoch-99-avg-1.int8.onnx",
        size: 161_744_450,
        sha256: "fe0198b52626f2a1012ebb6d6a7259c5137c4c964f3a524135e353f4687b5d14",
    },
    Asset {
        name: "decoder-epoch-99-avg-1.onnx",
        size: 11_309_084,
        sha256: "a9fe7c320337e6f510809c028a8accf074d45f42aab852e2d29830babc41a3f9",
    },
    Asset {
        name: "joiner-epoch-99-avg-1.int8.onnx",
        size: 2_581_422,
        sha256: "aedb7fa697b2ab43f20499826fff7c997eea7d67db77be97769aeeeb726e63b3",
    },
];

fn models(data: &Path) -> PathBuf {
    data.join("models")
}

/// The program that serves the downloaded language models.
pub(crate) fn runtime(data: &Path) -> PathBuf {
    models(data).join(RUNTIME).join("llama-server")
}

fn total(assets: &[Asset]) -> u64 {
    assets.iter().map(|a| a.size).sum()
}

fn complete(dir: &Path, assets: &[Asset]) -> bool {
    assets
        .iter()
        .all(|a| fs::metadata(dir.join(a.name)).is_ok_and(|m| m.is_file() && m.len() == a.size))
}

impl PartialEq for Package {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Package {
    /// Whether this computer can run it. The runtime is built for Apple silicon.
    pub fn supported(&self) -> bool {
        !self.served || cfg!(all(target_os = "macos", target_arch = "aarch64"))
    }

    /// Bytes to download, including the runtime.
    pub fn size(&self) -> u64 {
        total(self.assets)
            + if self.served {
                total(RUNTIME_ASSETS)
            } else {
                0
            }
    }

    /// Where the files live below the folder that holds the notes.
    pub fn folder(&self, data: &Path) -> PathBuf {
        models(data).join(self.id)
    }

    /// The model itself, for packages with a single file.
    pub(crate) fn file(&self, data: &Path) -> PathBuf {
        self.folder(data).join(self.assets[0].name)
    }

    pub fn installed(&self, data: &Path) -> bool {
        complete(&self.folder(data), self.assets) && (!self.served || runtime(data).is_file())
    }

    /// Delete the downloaded files, and the folder if nothing else is in it.
    /// The runtime goes with the last model that needs it.
    pub fn remove(&self, data: &Path) -> Result<()> {
        let dir = self.folder(data);
        for asset in self.assets {
            for path in [dir.join(asset.name), part(&dir, asset)] {
                match fs::remove_file(&path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(e)
                            .context(t!("無法移除模型檔案", "Could not remove the model files"));
                    }
                    _ => {}
                }
            }
        }
        let _ = fs::remove_dir(dir);
        let needed = PACKAGES.iter().any(|p| p.served && p.installed(data));
        if self.served && !needed {
            let _ = fs::remove_dir_all(models(data).join(RUNTIME));
        }
        Ok(())
    }

    /// Download and check every file. `progress` receives the bytes so far.
    /// A file takes its final name only after its checksum matches.
    pub fn download(
        &self,
        data: &Path,
        cancel: &AtomicBool,
        mut progress: impl FnMut(u64),
    ) -> Result<()> {
        ensure!(
            self.supported(),
            t!(
                "這台電腦無法執行這個模型",
                "This computer cannot run this model"
            )
        );
        let mut done = 0;
        if self.served {
            let _guard = RUNTIME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if !runtime(data).is_file() {
                install_runtime(data, cancel, &mut progress)?;
            }
            done = total(RUNTIME_ASSETS);
        }
        let dir = self.folder(data);
        fetch(self.base, self.assets, &dir, cancel, |n| progress(done + n))
    }
}

fn install_runtime(data: &Path, cancel: &AtomicBool, progress: impl FnMut(u64)) -> Result<()> {
    let models = models(data);
    // Unpacked under another name first, so a complete folder is a complete runtime.
    let temporary = models.join(format!("{RUNTIME}.part"));
    let _ = fs::remove_dir_all(&temporary);
    let result = fetch(RUNTIME_BASE, RUNTIME_ASSETS, &temporary, cancel, progress).and_then(|()| {
        let unpacked = Command::new("/usr/bin/tar")
            .arg("xzf")
            .arg(temporary.join(RUNTIME_ASSETS[0].name))
            .arg("-C")
            .arg(&temporary)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status();
        ensure!(
            unpacked.is_ok_and(|s| s.success()),
            t!(
                "無法解開執行模型的程式",
                "Could not unpack the program that runs the model"
            )
        );
        let target = models.join(RUNTIME);
        let _ = fs::remove_dir_all(&target);
        fs::rename(temporary.join(RUNTIME), target).context(t!(
            "無法安裝執行模型的程式",
            "Could not install the program that runs the model"
        ))
    });
    let _ = fs::remove_dir_all(&temporary);
    result
}

fn part(dir: &Path, asset: &Asset) -> PathBuf {
    dir.join(format!("{}.part", asset.name))
}

fn fetch(
    base: &str,
    assets: &[Asset],
    dir: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    fs::create_dir_all(dir).context(t!(
        "無法建立模型資料夾",
        "Could not create the model folder"
    ))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()?;
    let mut done = 0;
    for asset in assets {
        let path = part(dir, asset);
        let result = rt.block_on(async {
            let response = client
                .get(format!("{base}/{}", asset.name))
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .context(t!(
                    "無法下載模型，請檢查網路",
                    "Could not download the model. Check the network"
                ))?;
            let mut file = fs::File::create(&path)
                .context(t!("無法寫入模型檔案", "Could not write the model file"))?;
            let mut hash = Sha256::new();
            let mut size = 0;
            let mut body = response.bytes_stream();
            while let Some(chunk) = body.next().await {
                if cancel.load(Ordering::Relaxed) {
                    bail!(t!("已取消下載", "Download canceled"));
                }
                let chunk = chunk.context(t!(
                    "模型下載中斷，請再試一次",
                    "The download was interrupted. Try again"
                ))?;
                size += chunk.len() as u64;
                ensure!(
                    size <= asset.size,
                    t!(
                        "模型檔案大小不符，請再試一次",
                        "The model file has the wrong size. Try again"
                    )
                );
                hash.update(&chunk);
                file.write_all(&chunk).context(t!(
                    "無法寫入模型檔案，請檢查磁碟空間",
                    "Could not write the model file. Check the disk space"
                ))?;
                progress(done + size);
            }
            file.sync_all()?;
            let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            ensure!(
                sum == asset.sha256,
                t!(
                    "模型檔案不完整，請再試一次",
                    "The model file is incomplete. Try again"
                )
            );
            Ok(())
        });
        if let Err(e) = result.and_then(|()| Ok(fs::rename(&path, dir.join(asset.name))?)) {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        done += asset.size;
    }
    Ok(())
}

#[cfg(feature = "local-asr")]
mod engine {
    use super::ASSETS;
    use crate::live::{
        Engine, SAMPLE_RATE,
        backup::{Backup, Trouble},
        numbers, script,
    };
    use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};
    use std::{
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
    };

    /// Decoding a sentence takes a fraction of its length on two cores, which
    /// leaves the rest of the computer to the call that is being recorded.
    const THREADS: i32 = 2;

    pub(crate) struct Recognizer(OfflineRecognizer);

    impl Recognizer {
        pub(crate) fn load(dir: &Path) -> Option<Self> {
            // The library may end the process on a damaged model.
            if !super::complete(dir, ASSETS) {
                return None;
            }
            let file = |i: usize| Some(dir.join(ASSETS[i].name).to_str()?.to_owned());
            let mut config = OfflineRecognizerConfig::default();
            config.model_config.tokens = Some(file(0)?);
            config.model_config.num_threads = THREADS;
            config.model_config.transducer = OfflineTransducerModelConfig {
                encoder: Some(file(1)?),
                decoder: Some(file(2)?),
                joiner: Some(file(3)?),
            };
            OfflineRecognizer::create(&config).map(Self)
        }

        pub(crate) fn text(&self, pcm: &[i16]) -> Option<String> {
            let samples: Vec<f32> = pcm.iter().map(|&s| f32::from(s) / 32768.).collect();
            let stream = self.0.create_stream();
            stream.accept_waveform(SAMPLE_RATE as i32, &samples);
            self.0.decode(&stream);
            Some(stream.get_result()?.text)
        }
    }

    /// The model is loaded for the first sentence that needs it, and freed when
    /// the session ends.
    pub(crate) fn backup(dir: PathBuf, langs: Vec<String>) -> Backup {
        let loaded: Arc<Mutex<Option<Recognizer>>> = Arc::default();
        Backup::new(Engine::Local, true, move |pcm| {
            let (loaded, dir, langs) = (loaded.clone(), dir.clone(), langs.clone());
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    let mut slot = loaded.lock().map_err(|_| Trouble::Refused)?;
                    if slot.is_none() {
                        *slot = Recognizer::load(&dir);
                    }
                    let recognizer = slot.as_ref().ok_or(Trouble::Refused)?;
                    let text = recognizer.text(&pcm).ok_or(Trouble::Temporary)?;
                    let text = numbers::to_digits(&script::close_up(&text));
                    Ok(script::localize(text, &langs))
                })
                .await
                .unwrap_or(Err(Trouble::Temporary))
            })
        })
    }
}
#[cfg(feature = "local-asr")]
pub(crate) use engine::backup;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };

    const GOOD: Asset = Asset {
        name: "a.txt",
        size: 5,
        sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    };

    fn serve(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(socket.try_clone().unwrap()).lines();
            while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
            write!(
                socket,
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        base
    }

    #[test]
    fn a_model_is_removed_without_touching_other_files() {
        let data = tempfile::tempdir().unwrap();
        let dir = CHOOSER.folder(data.path());
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(runtime(data.path()).parent().unwrap()).unwrap();
        fs::write(runtime(data.path()), "").unwrap();
        fs::write(CHOOSER.file(data.path()), "cut short").unwrap();
        fs::write(dir.join("mine.txt"), "").unwrap();
        assert!(!CHOOSER.installed(data.path()));
        CHOOSER.remove(data.path()).unwrap();
        assert!(dir.join("mine.txt").exists() && !CHOOSER.file(data.path()).exists());
        assert!(!runtime(data.path()).exists(), "nothing needs it any more");
    }

    #[test]
    fn only_a_complete_download_takes_its_final_name() {
        let dir = tempfile::tempdir().unwrap();
        let go = AtomicBool::new(false);
        for bad in ["hellO", "hell", "hello!"] {
            assert!(fetch(&serve(bad), &[GOOD], dir.path(), &go, |_| ()).is_err());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0, "{bad}");
        }
        let mut last = 0;
        fetch(&serve("hello"), &[GOOD], dir.path(), &go, |n| last = n).unwrap();
        assert_eq!(last, 5);
        assert_eq!(fs::read(dir.path().join("a.txt")).unwrap(), b"hello");
        let stop = AtomicBool::new(true);
        assert!(fetch(&serve("hello"), &[GOOD], dir.path(), &stop, |_| ()).is_err());
    }

    /// Needs the model: CUE_MODEL_DIR=folder CUE_SPEECH=16k-mono.wav
    #[cfg(feature = "local-asr")]
    #[tokio::test]
    #[ignore = "requires the downloaded model in CUE_MODEL_DIR and a WAV in CUE_SPEECH"]
    async fn transcribes_a_file() {
        let dir = PathBuf::from(std::env::var_os("CUE_MODEL_DIR").unwrap());
        let wav = fs::read(std::env::var_os("CUE_SPEECH").unwrap()).unwrap();
        let pcm: std::sync::Arc<[i16]> = wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        let backup = backup(dir, vec!["zh-TW".into()]);
        for _ in 0..2 {
            let start = std::time::Instant::now();
            let text = backup.ask(pcm.clone()).await.unwrap();
            println!("{:?} for {} s: {text}", start.elapsed(), pcm.len() / 16000);
            assert!(!text.trim().is_empty());
        }
    }
}
