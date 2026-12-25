//! Semgrep next to our own source analysis: whether it is installed, its installation when the
//! user asks for it, and its run over a project. A scan it had no part in always says so.

use crate::engine::ToolRun;
use crate::run::{destroy, stop};
use crate::state::{ActiveRun, Shared};
use anyhow::{Result, anyhow};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use pc_core::guard::GuardError;
use pc_core::{EventSink, NullSink, Project};
use pc_scanners::StaticScan;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{OwnedRwLockReadGuard, Semaphore, watch};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

// Until `pc_scanners::semgrep` is merged.
const IMAGE: &str = "semgrep/semgrep:1.190.0-nonroot";
const DOWNLOAD_MB: u32 = 449;
fn merge(mut own: StaticScan, other: StaticScan) -> StaticScan {
    own.findings.extend(other.findings);
    own.files_read.extend(other.files_read);
    own.skipped.extend(other.skipped);
    own
}

pub struct Semgrep {
    install: Mutex<Install>,
    /// One at a time: it takes a gigabyte and all processors.
    slot: Semaphore,
    /// By workspace path. A copy never changes in place, so neither does the result.
    done: Mutex<HashMap<String, Arc<StaticScan>>>,
}

#[derive(Default)]
struct Install {
    running: bool,
    /// Why the last one failed.
    error: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Default for Semgrep {
    fn default() -> Self {
        Self {
            install: Mutex::default(),
            slot: Semaphore::new(1),
            done: Mutex::default(),
        }
    }
}

impl Semgrep {
    pub fn forget(&self, workspace: &str) {
        lock(&self.done).remove(workspace);
    }

    fn known(&self, project: &Project) -> Option<Arc<StaticScan>> {
        lock(&self.done).get(&project.workspace_path).cloned()
    }
}

#[derive(Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Installed {
    Missing,
    Installing,
    Ready,
    Unavailable,
}

#[derive(Serialize)]
struct Status {
    state: Installed,
    image: &'static str,
    download_mb: u32,
    error: Option<String>,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/semgrep", get(status))
        .route("/semgrep/install", post(install))
}

async fn read_status(s: &Shared) -> Status {
    let status = |state, error| Status {
        state,
        image: IMAGE,
        download_mb: DOWNLOAD_MB,
        error,
    };
    if lock(&s.semgrep.install).running {
        return status(Installed::Installing, None);
    }
    match s.engine.semgrep_ready().await {
        Ok(true) => status(Installed::Ready, None),
        Ok(false) => status(Installed::Missing, lock(&s.semgrep.install).error.clone()),
        Err(e) => {
            tracing::debug!("Docker does not answer: {e:#}");
            status(Installed::Unavailable, None)
        }
    }
}

async fn status(State(s): State<Shared>) -> Json<Status> {
    Json(read_status(&s).await)
}

#[derive(Deserialize)]
struct Consent {
    #[serde(default)]
    allow_network: bool,
}

fn fail(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

async fn install(
    State(s): State<Shared>,
    Json(consent): Json<Consent>,
) -> Result<Json<Status>, Response> {
    if !consent.allow_network {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "This downloads Semgrep from Docker Hub. Set allow_network to true.",
        ));
    }
    if s.guard.is_killed() {
        return Err(fail(StatusCode::CONFLICT, "The kill switch is engaged"));
    }
    let now = read_status(&s).await;
    match now.state {
        Installed::Ready | Installed::Installing => return Ok(Json(now)),
        Installed::Unavailable => {
            return Err(fail(
                StatusCode::CONFLICT,
                "Docker is not running. Start Docker Desktop and try again.",
            ));
        }
        Installed::Missing => {}
    }
    {
        let mut install = lock(&s.semgrep.install);
        // Another request can have come first since the state was read.
        if !install.running {
            let what = format!("The image {IMAGE}, about {DOWNLOAD_MB} MB, from Docker Hub");
            s.guard
                .check_network("network.semgrep_image", &what)
                .map_err(|e| match e {
                    GuardError::Killed => fail(StatusCode::CONFLICT, "The kill switch is engaged"),
                    other => fail(StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
                })?;
            *install = Install {
                running: true,
                error: None,
            };
            tokio::spawn(download(s.clone()));
        }
    }
    Ok(Json(read_status(&s).await))
}

async fn download(s: Shared) {
    let (engine, guard) = (s.engine.clone(), s.guard.clone());
    // A task of its own, so that a panic cannot leave it "installing" for ever.
    let mut pull = tokio::spawn(async move { engine.install_semgrep(guard).await });
    let result = tokio::select! {
        done = &mut pull => done.unwrap_or_else(|e| Err(anyhow!("internal error: {e}"))),
        () = killed(&s) => Err(anyhow!("stopped by the kill switch")),
    };
    stop(pull).await;
    let error = result.err().map(|e| format!("{e:#}"));
    match &error {
        None => tracing::info!("Semgrep is installed"),
        Some(why) => tracing::warn!("Semgrep was not installed: {why}"),
    }
    *lock(&s.semgrep.install) = Install {
        running: false,
        error,
    };
}

async fn killed(s: &Shared) {
    while !s.guard.is_killed() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Why Semgrep had no part in a scan.
#[derive(Debug, Clone, PartialEq)]
pub enum Gap {
    /// It could not run here at all: not installed, or no Docker.
    NotRun(String),
    /// It was started and gave no result.
    Failed(String),
}

impl Gap {
    pub fn why(&self) -> &str {
        match self {
            Self::NotRun(why) | Self::Failed(why) => why,
        }
    }
}

/// What a scan of the source found.
pub struct Scanned {
    pub scan: StaticScan,
    /// Set if this is our own analysis alone.
    pub gap: Option<Gap>,
}

/// Our own analysis, then Semgrep's under the id of a run, which removes what is left of it.
pub async fn scan_in_run(
    s: &Shared,
    project: &Project,
    id: Uuid,
    sink: Arc<dyn EventSink>,
) -> Result<Scanned> {
    let own = own_scan(s, project).await?;
    let result = match ready(s, project).await {
        Ok(Some(known)) => Ok(known),
        Ok(None) => run(s, project, id, sink).await,
        Err(gap) => Err(gap),
    };
    Ok(joined(own, result))
}

/// The same for a scan that no run belongs to. `hold` keeps the copy in place until it ends.
pub async fn scan_alone(
    s: &Shared,
    project: Project,
    hold: OwnedRwLockReadGuard<()>,
) -> Result<Scanned> {
    let own = own_scan(s, &project).await?;
    let result = match ready(s, &project).await {
        Ok(Some(known)) => Ok(known),
        // As a task, so that a client that hangs up cannot leave a container behind.
        Ok(None) => tokio::spawn(run_alone(s.clone(), project, hold)).await?,
        Err(gap) => Err(gap),
    };
    Ok(joined(own, result))
}

async fn own_scan(s: &Shared, project: &Project) -> Result<StaticScan> {
    let (engine, id) = (s.engine.clone(), project.id);
    let root = PathBuf::from(&project.workspace_path);
    tokio::task::spawn_blocking(move || engine.scan(&root, id)).await?
}

fn joined(own: StaticScan, semgrep: Result<Arc<StaticScan>, Gap>) -> Scanned {
    match semgrep {
        Ok(other) => {
            let mut findings = other.findings.clone();
            // The result can be used many times, and each use is stored for itself.
            for finding in &mut findings {
                finding.id = Uuid::new_v4();
            }
            let other = StaticScan {
                findings,
                files_read: other.files_read.clone(),
                skipped: other.skipped.clone(),
            };
            Scanned {
                scan: merge(own, other),
                gap: None,
            }
        }
        Err(gap) => Scanned {
            scan: own,
            gap: Some(gap),
        },
    }
}

/// The result if there is one already, `None` if Semgrep can run.
async fn ready(s: &Shared, project: &Project) -> Result<Option<Arc<StaticScan>>, Gap> {
    if let Some(known) = s.semgrep.known(project) {
        return Ok(Some(known));
    }
    match s.engine.semgrep_ready().await {
        Ok(true) => Ok(None),
        Ok(false) => Err(Gap::NotRun("it is not installed".into())),
        Err(_) => Err(Gap::NotRun("Docker is not running".into())),
    }
}

async fn run(
    s: &Shared,
    project: &Project,
    id: Uuid,
    sink: Arc<dyn EventSink>,
) -> Result<Arc<StaticScan>, Gap> {
    let failed = |e: anyhow::Error| Gap::Failed(format!("it failed: {e:#}"));
    let _slot = s
        .semgrep
        .slot
        .acquire()
        .await
        .map_err(|e| failed(e.into()))?;
    // Whoever was first may have scanned this very copy.
    if let Some(known) = s.semgrep.known(project) {
        return Ok(known);
    }
    // Without endpoints there is still a scan; only its findings name none.
    let endpoints = s.endpoints(project).await.unwrap_or_default();
    let tool = ToolRun {
        id: id.to_string(),
        root: Path::new(&project.workspace_path).to_owned(),
        stack: project.stack,
        project_id: project.id,
        endpoints,
    };
    let scan = s.engine.semgrep(tool, s.guard.clone(), sink).await;
    let scan = Arc::new(scan.map_err(failed)?);
    lock(&s.semgrep.done).insert(project.workspace_path.clone(), scan.clone());
    Ok(scan)
}

async fn run_alone(
    s: Shared,
    project: Project,
    hold: OwnedRwLockReadGuard<()>,
) -> Result<Arc<StaticScan>, Gap> {
    let id = Uuid::new_v4();
    let cancel = CancellationToken::new();
    let (_keep, stored) = watch::channel(0);
    s.add_run(
        id,
        ActiveRun {
            hold,
            cancel: cancel.clone(),
            stored,
        },
    );
    let inner = s.clone();
    // A task of its own, so that a panic cannot skip the cleanup below.
    let mut work = tokio::spawn(async move { run(&inner, &project, id, Arc::new(NullSink)).await });
    let result = tokio::select! {
        done = &mut work => {
            done.unwrap_or_else(|e| Err(Gap::Failed(format!("internal error: {e}"))))
        }
        () = cancel.cancelled() => Err(Gap::Failed("it was stopped".into())),
        () = tokio::time::sleep(s.run_timeout) => Err(Gap::Failed("it took too long".into())),
    };
    stop(work).await;
    let cleaned = destroy(&s, &id.to_string()).await;
    s.remove_run(id);
    match cleaned {
        Ok(()) => result,
        Err(e) => Err(Gap::Failed(format!("{e:#}"))),
    }
}
