//! Runs the downloaded language models. Each one has a llama.cpp process of its
//! own that only this app can use. It starts when it is first needed and ends
//! after a while without work, or together with the app.
use crate::local::{Package, runtime};
use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::Client;
use serde_json::Value;
use std::{
    collections::HashMap,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex as SyncMutex},
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    sync::Mutex,
    time::{Instant, sleep, timeout},
};
use uuid::Uuid;

/// The first start after a download is checked by the system and takes longest.
const START_TIME: Duration = Duration::from_secs(60);
/// The models take gigabytes of memory, which goes back after this long.
const IDLE: Duration = Duration::from_secs(600);
/// Room for the instructions, ten sentences and a long draft.
const CONTEXT: &str = "4096";
/// Ends the server when this app ends, however that happens: the pipe that `read`
/// waits on is then closed.
const GUARD: &str = r#""$@" & server=$!; read -r _; kill "$server""#;

struct Server {
    // Dropping it closes the pipe.
    _process: Child,
    url: String,
    key: String,
    used: Instant,
}

type Slot = Arc<Mutex<Option<Server>>>;

pub(crate) struct Servers {
    client: Client,
    slots: SyncMutex<HashMap<&'static str, Slot>>,
}

impl Servers {
    pub fn new() -> Result<Self> {
        Ok(Self {
            // What is written stays on this computer even if a proxy is set.
            client: Client::builder().no_proxy().build()?,
            slots: SyncMutex::default(),
        })
    }

    /// Start the model if it is not running. The start goes on when the caller
    /// no longer waits for it, as the next draft will need it too.
    pub async fn ready(&self, package: &'static Package, data: &Path) -> Result<(String, String)> {
        let slot = {
            let mut slots = self.slots.lock().expect("never panics");
            slots.entry(package.id).or_default().clone()
        };
        let (client, data) = (self.client.clone(), data.to_owned());
        tokio::spawn(async move {
            let mut slot = slot.lock().await;
            if let Some(server) = slot.as_mut()
                && healthy(&client, &server.url).await
            {
                server.used = Instant::now();
                return Ok((server.url.clone(), server.key.clone()));
            }
            *slot = None;
            let server = start(&client, package, data).await?;
            let address = (server.url.clone(), server.key.clone());
            *slot = Some(server);
            Ok(address)
        })
        .await
        .context(t!("無法啟動本機模型", "Could not start the local model"))?
    }

    pub async fn post(
        &self,
        package: &'static Package,
        data: &Path,
        path: &str,
        body: &Value,
        limit: Duration,
    ) -> Result<Value> {
        let (url, key) = self.ready(package, data).await?;
        let response = self
            .client
            .post(format!("{url}{path}"))
            .bearer_auth(key)
            .timeout(limit)
            .json(body)
            .send()
            .await
            .map_err(|_| anyhow!(t!("本機模型沒有回應", "The local model did not answer")))?;
        ensure!(
            response.status().is_success(),
            t!(
                "本機模型無法處理這段文字",
                "The local model could not process this text"
            )
        );
        response.json().await.context(t!(
            "無法讀取本機模型的回應",
            "Could not read the answer of the local model"
        ))
    }

    /// End the models that have had no work for a while.
    pub fn rest(&self) {
        for slot in self.slots.lock().expect("never panics").values() {
            if let Ok(mut slot) = slot.try_lock()
                && slot.as_ref().is_some_and(|s| s.used.elapsed() > IDLE)
            {
                *slot = None;
            }
        }
    }
}

async fn healthy(client: &Client, url: &str) -> bool {
    let request = client.get(format!("{url}/health"));
    let reply = request.timeout(Duration::from_secs(1)).send().await;
    reply.is_ok_and(|r| r.status().is_success())
}

async fn start(client: &Client, package: &Package, data: PathBuf) -> Result<Server> {
    ensure!(
        package.installed(&data),
        t!("尚未下載本機模型", "The local model is not downloaded")
    );
    // Free it again at once. The server takes it over a moment later.
    let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let key = Uuid::new_v4().simple().to_string();
    let mut process = Command::new("/bin/sh")
        .args(["-c", GUARD, "sh"])
        .arg(runtime(&data))
        .arg("--model")
        .arg(package.file(&data))
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(["--ctx-size", CONTEXT, "--batch-size", CONTEXT])
        .args(["--ubatch-size", CONTEXT, "--parallel", "1"])
        .args(["--cache-ram", "0", "--offline", "--no-ui", "--log-disable"])
        // Not an argument, as every user of this computer can see those.
        .env("LLAMA_API_KEY", &key)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context(t!("無法啟動本機模型", "Could not start the local model"))?;
    let url = format!("http://127.0.0.1:{port}");
    let up = timeout(START_TIME, async {
        while !healthy(client, &url).await {
            if process.try_wait().is_ok_and(|status| status.is_some()) {
                return false;
            }
            sleep(Duration::from_millis(50)).await;
        }
        true
    });
    if up.await != Ok(true) {
        bail!(t!("無法啟動本機模型", "Could not start the local model"));
    }
    Ok(Server {
        _process: process,
        url,
        key,
        used: Instant::now(),
    })
}
