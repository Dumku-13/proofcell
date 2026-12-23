//! The running app as `send` sees it: whether it still answers, and starting it again
//! when it does not, so that one bad request cannot fail every later one.

use crate::gateway::Gateway;
use crate::watch::Watch;
use crate::{FILE_CANARY_PATH, docker, wait_for};
use anyhow::Result;
use bollard::Docker;
use pc_core::{EventSink, Guard, TargetError};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MAX_RESTARTS: u32 = 10;
/// How long a stuck app gets to answer anything at all.
const PING: Duration = Duration::from_secs(3);
/// A connection breaks a little before Docker notices that the process is gone.
const EXIT_POLLS: u32 = 15;

pub(crate) struct App {
    pub docker: Docker,
    pub name: String,
    pub sandbox: String,
    pub guard: Guard,
    pub sink: Arc<dyn EventSink>,
    pub gateway: Arc<Gateway>,
    pub watch: Watch,
    pub port: u16,
    pub file_canary: String,
    pub born: Instant,
    pub lifetime: Duration,
    pub startup: Duration,
    /// Set while a request is unanswered: the app may be stuck.
    pub unanswered: AtomicBool,
    /// A restart began and did not get as far as planting the file canary again.
    pub incomplete: AtomicBool,
    /// Restarts so far. Held while restarting, so only one happens at a time.
    pub restarts: tokio::sync::Mutex<u32>,
}

impl App {
    /// What is wrong with the app, if anything.
    async fn fault(&self) -> Option<String> {
        if let Some(code) = docker::exit_code(&self.docker, &self.name).await {
            return Some(format!("stopped with exit code {code}"));
        }
        // Answering is not enough: without its canary a leak would go unseen.
        if self.incomplete.load(Ordering::SeqCst) {
            return Some("was not started again completely".to_owned());
        }
        if !self.unanswered.load(Ordering::SeqCst) {
            return None;
        }
        let ping = json!({
            "op": "http",
            "method": "HEAD",
            "path": "/__proofcell_ping",
            "headers": {},
            "body": Value::Null,
            "timeout": PING.as_millis() as u64,
        });
        match self.gateway.call(ping, PING + Duration::from_secs(2)).await {
            Ok(reply) if reply["timeout"] == true => Some("stopped answering".to_owned()),
            Ok(reply)
                if reply["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("ECONNREFUSED")) =>
            {
                Some("stopped listening".to_owned())
            }
            Ok(_) => {
                self.unanswered.store(false, Ordering::SeqCst);
                None
            }
            // The gateway itself is the problem; the request will say so.
            Err(_) => None,
        }
    }

    /// Restarts the app if it died or got stuck. Run it as a task of its own, so that a
    /// caller giving up does not leave the restart half done.
    pub async fn recover(self: Arc<Self>) -> Result<(), TargetError> {
        let mut restarts = self.restarts.lock().await;
        let Some(fault) = self.fault().await else {
            return Ok(());
        };
        let give_up = |why: &str| {
            Err(TargetError::Unreachable(format!(
                "the app {fault} and {why}"
            )))
        };
        if *restarts >= MAX_RESTARTS {
            return give_up("was already restarted too often to try again");
        }
        if self.born.elapsed() >= self.lifetime {
            return give_up("the sandbox's lifetime is over");
        }
        self.guard.check(&self.sandbox, "sandbox.restart")?;
        *restarts += 1;
        self.sink.log(
            "system",
            &format!("the app {fault}; restarting it ({restarts} of {MAX_RESTARTS})"),
        );
        self.restart().await.map_err(|error| {
            TargetError::Unreachable(format!(
                "the app {fault} and could not be started again: {error:#}"
            ))
        })
    }

    async fn restart(&self) -> Result<()> {
        self.incomplete.store(true, Ordering::SeqCst);
        docker::restart(&self.docker, &self.name).await?;
        self.watch.follow_again().await;
        wait_for(
            &self.docker,
            &self.gateway,
            &self.name,
            ("app", self.port),
            self.startup,
            (&self.guard, self.sink.as_ref()),
        )
        .await?;
        // Its private memory, and the file canary in it, started empty.
        docker::write_file(
            &self.docker,
            &self.name,
            FILE_CANARY_PATH,
            &self.file_canary,
        )
        .await?;
        self.incomplete.store(false, Ordering::SeqCst);
        self.unanswered.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// The error for a request during which the app died, if it did.
    pub async fn died(&self) -> Option<TargetError> {
        for _ in 0..EXIT_POLLS {
            if let Some(code) = docker::exit_code(&self.docker, &self.name).await {
                return Some(TargetError::Unreachable(format!(
                    "the app stopped with exit code {code} while handling this request:\n{}",
                    docker::last_log_lines(&self.docker, &self.name, 15).await
                )));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        None
    }
}
