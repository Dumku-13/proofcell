//! A stand-in for the sandbox, for tests only: a fixture runs in a container
//! with no network, no capabilities and a non-root user, and requests reach it
//! through a relay over `docker exec` stdio. The fixtures execute shell
//! commands, so they must never run on the host.

// Each test binary uses a different part of this.
#![allow(dead_code)]
#![allow(
    clippy::unwrap_used,
    reason = "a helper that fails should fail its test"
)]

use async_trait::async_trait;
use pc_core::{
    Callback, Canary, CanaryKind, Endpoint, HttpRequest, HttpResponse, Param, ParamLocation,
    ProjectConfig, Target, TargetError,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::Mutex;

const LABELS: [&str; 4] = [
    "--label",
    "proofcell=1",
    "--label",
    "proofcell.test=scanners",
];
const CANARY_FILE: &str = "/tmp/proofcell-canary.txt";

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub fn config(fixture: &str) -> ProjectConfig {
    let path = fixtures().join(fixture).join("proofcell.json");
    if !path.exists() {
        return ProjectConfig::default();
    }
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// How a FastAPI fixture is served: the app for uvicorn and, where the fixture does not list
/// them itself, its packages.
fn python_app(fixture: &str) -> Option<(&'static str, Option<&'static str>)> {
    match fixture {
        "vuln-fastapi" | "fixed-fastapi" => Some(("app.main:app", None)),
        "engine-fastapi-src" => Some((
            "notes.main:app",
            Some("fastapi==0.168.5\nuvicorn==0.58.0\njinja2==3.1.6\npython-multipart==0.0.32\n"),
        )),
        _ => None,
    }
}

/// An endpoint as the analyzer would describe it. `params` are `location:name`.
pub fn endpoint(
    method: &str,
    path: &str,
    file: &str,
    middlewares: &[&str],
    params: &[&str],
) -> Endpoint {
    Endpoint {
        id: format!("{method} {path}"),
        method: method.into(),
        path: path.into(),
        file: file.into(),
        line: 1,
        handler: None,
        handler_file: None,
        handler_line: None,
        middlewares: middlewares.iter().map(|m| (*m).to_owned()).collect(),
        params: params
            .iter()
            .map(|p| {
                let (location, name) = p.split_once(':').unwrap();
                let form = location == "form";
                Param {
                    name: name.into(),
                    location: match location {
                        "path" => ParamLocation::Path,
                        "query" => ParamLocation::Query,
                        "body" | "form" => ParamLocation::Body,
                        "header" => ParamLocation::Header,
                        _ => ParamLocation::Cookie,
                    },
                    file: file.into(),
                    line: 1,
                    examples: vec![],
                    form,
                }
            })
            .collect(),
    }
}

fn docker(args: &[&str]) -> String {
    let out = Command::new("docker")
        .args(args)
        .output()
        .expect("docker is not installed");
    assert!(
        out.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_name() == "node_modules" {
            continue;
        }
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// One cell per fixture, so that each image is built once.
type Images = HashMap<&'static str, Arc<OnceLock<String>>>;

/// Builds one image per fixture, once per test run. Dependencies are installed
/// here, with install scripts off; the containers that run them have no network.
fn image(fixture: &'static str) -> String {
    static BUILT: LazyLock<std::sync::Mutex<Images>> = LazyLock::new(Default::default);
    let cell = Arc::clone(BUILT.lock().unwrap().entry(fixture).or_default());
    cell.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        copy_dir(&fixtures().join(fixture), &dir.path().join("app"));
        let dockerfile = if let Some((_, packages)) = python_app(fixture) {
            if let Some(packages) = packages {
                std::fs::write(dir.path().join("app/requirements.txt"), packages).unwrap();
            }
            std::fs::write(dir.path().join("relay.py"), include_str!("relay.py")).unwrap();
            "FROM python:3.13-slim\n\
             WORKDIR /app\n\
             COPY app/requirements.txt ./\n\
             RUN pip install --no-cache-dir --only-binary=:all: -r requirements.txt\n\
             COPY app/ ./\n\
             COPY relay.py /opt/relay.py\n\
             USER nobody\n"
        } else {
            std::fs::write(dir.path().join("relay.js"), include_str!("relay.js")).unwrap();
            "FROM node:24-slim\n\
             WORKDIR /app\n\
             COPY app/package.json app/package-lock.json ./\n\
             RUN npm ci --ignore-scripts --omit=dev --no-audit --no-fund\n\
             COPY app/ ./\n\
             COPY relay.js /opt/relay.js\n\
             USER node\n"
        };
        std::fs::write(dir.path().join("Dockerfile"), dockerfile).unwrap();
        let tag = format!("proofcell-test-{fixture}:scanners");
        let mut args = vec!["build", "-q", "-t", &tag];
        args.extend(LABELS);
        let path = dir.path().to_str().unwrap().to_owned();
        args.push(&path);
        docker(&args);
        tag
    })
    .clone()
}

struct Relay {
    _child: Child,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
}

pub struct DockerTarget {
    name: String,
    relay: Mutex<Relay>,
    next: AtomicU64,
    canaries: Vec<Canary>,
    logs_seen: Mutex<usize>,
    /// Everything sent, for assertions about what a scanner did.
    pub sent: std::sync::Mutex<Vec<HttpRequest>>,
}

impl Drop for DockerTarget {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

impl DockerTarget {
    pub async fn start(fixture: &'static str, config: &ProjectConfig) -> Self {
        let tag = tokio::task::spawn_blocking(move || image(fixture))
            .await
            .unwrap();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let name = format!("pcst-{id}");
        let canaries = vec![
            Canary {
                kind: CanaryKind::Env,
                location: "SERVICE_TOKEN".into(),
                value: format!("pccanary-env-{id}"),
            },
            Canary {
                kind: CanaryKind::File,
                location: CANARY_FILE.into(),
                value: format!("pccanary-file-{id}"),
            },
        ];
        let mut env: Vec<String> = config.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        env.push(format!("SERVICE_TOKEN={}", canaries[0].value));
        env.push(format!("PC_FILE_CANARY={}", canaries[1].value));
        let python = python_app(fixture);
        let serve = match python {
            Some((app, _)) => {
                env.push("PYTHONUNBUFFERED=1".into());
                env.push("PYTHONDONTWRITEBYTECODE=1".into());
                env.push("PYTHONPATH=/app:/app/src".into());
                let port = config.port.unwrap_or(8000);
                env.push(format!("PC_PORT={port}"));
                format!("uvicorn {app} --host 127.0.0.1 --port {port}")
            }
            None => "node server.js".to_owned(),
        };
        let start = format!(
            "printf %s \"$PC_FILE_CANARY\" > {CANARY_FILE}; unset PC_FILE_CANARY; exec {serve}"
        );
        let mut args = vec![
            "run",
            "-d",
            "--name",
            &name,
            "--network",
            "none",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--user",
            if python.is_some() { "nobody" } else { "node" },
            "--read-only",
            "--tmpfs",
            "/tmp",
            "--memory",
            "384m",
            "--cpus",
            "1",
            "--pids-limit",
            "128",
            "--add-host",
            "callback.proofcell:127.0.0.1",
        ];
        args.extend(LABELS);
        for e in &env {
            args.push("-e");
            args.push(e);
        }
        args.extend([tag.as_str(), "sh", "-c", &start]);
        docker(&args);

        let relay_command = match python {
            Some(_) => ["python", "/opt/relay.py"],
            None => ["node", "/opt/relay.js"],
        };
        let mut child = tokio::process::Command::new("docker")
            .args(["exec", "-i", &name])
            .args(relay_command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut relay = Relay {
            _child: child,
            stdin,
            stdout,
        };
        let ready =
            tokio::time::timeout(std::time::Duration::from_secs(20), relay.stdout.next_line())
                .await;
        let ready = ready.ok().and_then(Result::ok).flatten();
        let target = Self {
            name,
            relay: Mutex::new(relay),
            next: AtomicU64::new(1),
            canaries,
            logs_seen: Mutex::new(0),
            sent: std::sync::Mutex::new(Vec::new()),
        };
        assert!(
            ready.is_some_and(|l| l.contains("ready")),
            "fixture did not start: {:?}",
            target.drain_logs().await
        );
        target
    }

    async fn call(&self, mut command: Value) -> Result<Value, TargetError> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        command["id"] = json!(id);
        let mut relay = self.relay.lock().await;
        let gone = |e: std::io::Error| TargetError::Unreachable(e.to_string());
        relay
            .stdin
            .write_all(format!("{command}\n").as_bytes())
            .await
            .map_err(gone)?;
        relay.stdin.flush().await.map_err(gone)?;
        loop {
            let line = relay
                .stdout
                .next_line()
                .await
                .map_err(gone)?
                .ok_or_else(|| TargetError::Unreachable("relay closed".into()))?;
            let message: Value =
                serde_json::from_str(&line).map_err(|e| TargetError::Other(e.to_string()))?;
            // Skip answers to requests that were given up on.
            if message["id"] == json!(id) {
                return Ok(message);
            }
        }
    }
}

#[async_trait]
impl Target for DockerTarget {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TargetError> {
        self.sent.lock().unwrap().push(request.clone());
        let message = self.call(json!({ "request": request })).await?;
        match message.get("error").and_then(Value::as_str) {
            Some("timeout") => Err(TargetError::Timeout),
            Some(other) => Err(TargetError::Other(other.to_owned())),
            None => serde_json::from_value(message["response"].clone())
                .map_err(|e| TargetError::Other(e.to_string())),
        }
    }

    async fn drain_logs(&self) -> Vec<String> {
        let out = tokio::process::Command::new("docker")
            .args(["logs", &self.name])
            .output()
            .await;
        let Ok(out) = out else { return Vec::new() };
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let mut seen = self.logs_seen.lock().await;
        let fresh = lines.get(*seen..).unwrap_or_default().to_vec();
        *seen = lines.len();
        fresh
    }

    fn canaries(&self) -> Vec<Canary> {
        self.canaries.clone()
    }

    fn callback_url(&self) -> Option<String> {
        Some("http://callback.proofcell:9000".into())
    }

    async fn drain_callbacks(&self) -> Vec<Callback> {
        match self.call(json!({ "callbacks": true })).await {
            Ok(message) => serde_json::from_value(message["callbacks"].clone()).unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }
}
