//! The language model that comes with macOS. A small program next to the app
//! asks it, because it can only be reached from Swift.
use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

fn program() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.with_file_name("cue-apple");
    path.is_file().then_some(path)
}

/// Whether the model is there and turned on. This takes a moment.
pub fn available() -> bool {
    let Some(program) = program() else {
        return false;
    };
    let reply = std::process::Command::new(program)
        .arg("check")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    reply
        .ok()
        .and_then(|r| serde_json::from_slice::<Value>(&r.stdout).ok())
        .is_some_and(|v| v["available"] == true)
}

pub(crate) async fn ask(request: &Value, limit: Duration) -> Result<Value> {
    let program = program().context(t!(
        "這台電腦沒有內建模型",
        "This computer has no built-in model"
    ))?;
    let answer = async {
        let mut process = Command::new(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = process.stdin.take().expect("piped");
        input.write_all(request.to_string().as_bytes()).await?;
        drop(input);
        let output = process.wait_with_output().await?;
        anyhow::Ok(serde_json::from_slice(&output.stdout)?)
    };
    timeout(limit, answer)
        .await
        .map_err(|_| anyhow!(t!("內建模型沒有回應", "The built-in model did not answer")))?
        .context(t!(
            "內建模型無法使用",
            "The built-in model is not available"
        ))
}
