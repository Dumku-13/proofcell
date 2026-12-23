//! Host side of the gateway: JSON lines over the container's attached stdin and stdout.

use anyhow::{Context, Result};
use bollard::Docker;
use bollard::container::{AttachContainerResults, LogOutput};
use bollard::query_parameters::AttachContainerOptionsBuilder;
use futures_util::StreamExt;
use pc_core::{Callback, TargetError};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

pub(crate) const SCRIPT: &str = include_str!("../assets/gateway.js");
/// A response line is at most a 256 KiB body, escaped, plus headers.
const MAX_LINE: usize = 4 * 1024 * 1024;
const MAX_QUEUED_CALLBACKS: usize = 500;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Default)]
struct Shared {
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    callbacks: Mutex<Vec<Callback>>,
}

pub(crate) struct Gateway {
    input: tokio::sync::Mutex<Pin<Box<dyn AsyncWrite + Send>>>,
    shared: Arc<Shared>,
    next: AtomicU64,
    reader: JoinHandle<()>,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        // Closing stdin also makes the gateway process exit.
        self.reader.abort();
    }
}

impl Gateway {
    /// Attaches to a created, not yet started container, so no output is missed.
    pub async fn attach(docker: &Docker, container: &str) -> Result<(Self, oneshot::Receiver<()>)> {
        let options = AttachContainerOptionsBuilder::default()
            .stdin(true)
            .stdout(true)
            .stderr(true)
            .stream(true)
            .build();
        let AttachContainerResults { mut output, input } = docker
            .attach_container(container, Some(options))
            .await
            .context("attach to the gateway")?;
        let shared = Arc::new(Shared::default());
        let (ready_tx, ready_rx) = oneshot::channel();
        let reader = tokio::spawn({
            let shared = shared.clone();
            async move {
                let mut ready = Some(ready_tx);
                let mut buffer = Vec::new();
                while let Some(Ok(chunk)) = output.next().await {
                    let message = match chunk {
                        LogOutput::StdOut { message } => message,
                        LogOutput::StdErr { message } => {
                            tracing::warn!("gateway: {}", String::from_utf8_lossy(&message));
                            continue;
                        }
                        _ => continue,
                    };
                    buffer.extend_from_slice(&message);
                    let mut start = 0;
                    while let Some(end) = buffer[start..].iter().position(|b| *b == b'\n') {
                        dispatch(&shared, &mut ready, &buffer[start..start + end]);
                        start += end + 1;
                    }
                    buffer.drain(..start);
                    if buffer.len() > MAX_LINE {
                        buffer.clear();
                    }
                }
                // Waiting requests learn that nothing more will come.
                lock(&shared.pending).clear();
            }
        });
        let gateway = Self {
            input: tokio::sync::Mutex::new(input),
            shared,
            next: AtomicU64::new(1),
            reader,
        };
        Ok((gateway, ready_rx))
    }

    pub async fn call(&self, mut message: Value, wait: Duration) -> Result<Value, TargetError> {
        let gone = || TargetError::Unreachable("the sandbox gateway stopped".to_owned());
        if self.reader.is_finished() {
            return Err(gone());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        message["id"] = json!(id);
        let (tx, rx) = oneshot::channel();
        lock(&self.shared.pending).insert(id, tx);
        let line = format!("{message}\n");
        let sent = tokio::time::timeout(wait, async {
            let mut input = self.input.lock().await;
            input.write_all(line.as_bytes()).await?;
            input.flush().await
        })
        .await;
        if !matches!(sent, Ok(Ok(()))) {
            lock(&self.shared.pending).remove(&id);
            return Err(gone());
        }
        match tokio::time::timeout(wait, rx).await {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(_)) => Err(gone()),
            Err(_) => {
                lock(&self.shared.pending).remove(&id);
                Err(TargetError::Timeout)
            }
        }
    }

    /// Can the gateway open a TCP connection to `host:port` inside the sandbox?
    pub async fn probe(&self, host: &str, port: u16) -> bool {
        let message = json!({ "op": "probe", "host": host, "port": port });
        matches!(
            self.call(message, Duration::from_secs(3)).await,
            Ok(reply) if reply["ok"] == true
        )
    }

    /// Seconds the Docker host has been up, as the containers see it.
    pub async fn uptime(&self) -> Result<u64> {
        let reply = self
            .call(json!({ "op": "uptime" }), Duration::from_secs(5))
            .await?;
        reply["seconds"]
            .as_u64()
            .context("the gateway did not tell the time")
    }

    pub fn drain_callbacks(&self) -> Vec<Callback> {
        std::mem::take(&mut lock(&self.shared.callbacks))
    }
}

fn dispatch(shared: &Shared, ready: &mut Option<oneshot::Sender<()>>, line: &[u8]) {
    let Ok(message) = serde_json::from_slice::<Value>(line) else {
        return;
    };
    if let Some(id) = message["id"].as_u64() {
        if let Some(waiting) = lock(&shared.pending).remove(&id) {
            let _ = waiting.send(message);
        }
    } else if message["ready"] == true {
        if let Some(ready) = ready.take() {
            let _ = ready.send(());
        }
    } else if let Some(callback) = message.get("callback")
        && let Ok(callback) = serde_json::from_value::<Callback>(callback.clone())
    {
        let mut queue = lock(&shared.callbacks);
        if queue.len() < MAX_QUEUED_CALLBACKS {
            queue.push(callback);
        }
    }
}
