use crate::engine::Engine;
use crate::semgrep::Semgrep;
use anyhow::Result;
use pc_core::{DependencyGraph, Endpoint, Guard, Project};
use pc_store::Store;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock, Semaphore, watch};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub struct ActiveRun {
    /// Keeps the project's copy in place until the run is over.
    pub hold: OwnedRwLockReadGuard<()>,
    pub cancel: CancellationToken,
    /// Highest event number that is safely in the database.
    pub stored: watch::Receiver<u64>,
}

pub struct AppState {
    pub store: Store,
    pub engine: Arc<dyn Engine>,
    pub guard: Guard,
    pub data_dir: PathBuf,
    pub audit_path: PathBuf,
    pub port: u16,
    /// Proves that a request comes from the user's own browser or script.
    pub token: String,
    /// What the browser gets in exchange for the token.
    pub cookie: String,
    pub run_timeout: Duration,
    /// One sandbox at a time: they are heavy, and results stay comparable.
    pub slots: Semaphore,
    pub semgrep: Semgrep,
    runs: Mutex<HashMap<Uuid, ActiveRun>>,
    endpoints: Mutex<HashMap<String, Arc<Vec<Endpoint>>>>,
    /// By workspace path and endpoint id.
    graphs: Mutex<HashMap<(String, String), Arc<DependencyGraph>>>,
    projects: Mutex<HashMap<Uuid, Arc<RwLock<()>>>>,
}

/// A graph of a large app is some hundred kilobytes.
const MAX_GRAPHS: usize = 200;

pub type Shared = Arc<AppState>;

pub const KILL_SETTING: &str = "kill_switch";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

impl AppState {
    pub async fn new(data_dir: PathBuf, port: u16, engine: Arc<dyn Engine>) -> Result<Shared> {
        let store = Store::open(&data_dir.join("proofcell.db")).await?;
        let audit_path = data_dir.join("audit.jsonl");
        let guard = Guard::new(&audit_path);
        if store.get(KILL_SETTING).await?.as_deref() == Some("on") {
            guard.engage_kill_switch();
        }
        store.fail_interrupted().await?;
        // New at every start and never written down.
        let secret = || format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        Ok(Arc::new(Self {
            store,
            engine,
            guard,
            data_dir,
            audit_path,
            port,
            token: secret(),
            cookie: secret(),
            run_timeout: Duration::from_secs(15 * 60),
            slots: Semaphore::new(1),
            semgrep: Semgrep::default(),
            runs: Mutex::default(),
            endpoints: Mutex::default(),
            graphs: Mutex::default(),
            projects: Mutex::default(),
        }))
    }

    pub fn add_run(&self, id: Uuid, run: ActiveRun) {
        lock(&self.runs).insert(id, run);
    }

    pub fn remove_run(&self, id: Uuid) {
        lock(&self.runs).remove(&id);
    }

    /// `None` when the run has ended, or never existed.
    pub fn watch_run(&self, id: Uuid) -> Option<watch::Receiver<u64>> {
        lock(&self.runs).get(&id).map(|r| r.stored.clone())
    }

    pub fn cancel_run(&self, id: Uuid) -> bool {
        lock(&self.runs)
            .get(&id)
            .map(|r| r.cancel.cancel())
            .is_some()
    }

    pub fn cancel_all(&self) {
        lock(&self.runs).values().for_each(|r| r.cancel.cancel());
    }

    pub fn has_runs(&self) -> bool {
        !lock(&self.runs).is_empty()
    }

    fn project_lock(&self, id: Uuid) -> Arc<RwLock<()>> {
        lock(&self.projects).entry(id).or_default().clone()
    }

    /// For everything that reads a project's copy for a while. `None` while the copy is
    /// being replaced or deleted. Load the project after this, not before.
    pub fn use_project(&self, id: Uuid) -> Option<OwnedRwLockReadGuard<()>> {
        self.project_lock(id).try_read_owned().ok()
    }

    /// For replacing or deleting a project's copy. `None` while anything uses it.
    pub fn change_project(&self, id: Uuid) -> Option<OwnedRwLockWriteGuard<()>> {
        self.project_lock(id).try_write_owned().ok()
    }

    /// Endpoints of the current workspace copy. The copy never changes in place, so
    /// its path is a safe cache key.
    pub async fn endpoints(&self, project: &Project) -> Result<Arc<Vec<Endpoint>>> {
        if let Some(hit) = lock(&self.endpoints).get(&project.workspace_path) {
            return Ok(hit.clone());
        }
        let (engine, root) = (self.engine.clone(), PathBuf::from(&project.workspace_path));
        let found = tokio::task::spawn_blocking(move || engine.endpoints(&root)).await??;
        let found = Arc::new(found);
        lock(&self.endpoints).insert(project.workspace_path.clone(), found.clone());
        Ok(found)
    }

    /// What `endpoint` needs, as traced in the current workspace copy.
    pub async fn graph(
        &self,
        project: &Project,
        endpoint: Endpoint,
    ) -> Result<Arc<DependencyGraph>> {
        let key = (project.workspace_path.clone(), endpoint.id.clone());
        if let Some(hit) = lock(&self.graphs).get(&key) {
            return Ok(hit.clone());
        }
        let (engine, root) = (self.engine.clone(), PathBuf::from(&project.workspace_path));
        let traced = tokio::task::spawn_blocking(move || engine.trace(&root, &endpoint));
        let traced = Arc::new(traced.await??);
        let mut graphs = lock(&self.graphs);
        if graphs.len() >= MAX_GRAPHS {
            graphs.clear();
        }
        graphs.insert(key, traced.clone());
        Ok(traced)
    }

    pub fn forget_workspace(&self, path: &str) {
        self.engine.forget(Path::new(path));
        self.semgrep.forget(path);
        lock(&self.endpoints).remove(path);
        lock(&self.graphs).retain(|(of, _), _| of != path);
    }
}
