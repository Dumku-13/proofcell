//! The production engine: the analyzer, sandbox and scanner crates.

use crate::engine::{DynamicRun, Engine, SandboxRequest, ToolRun};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use pc_analyzer::Workspace;
use pc_core::{
    BuildPlan, DependencyGraph, Endpoint, EventSink, Finding, Guard, HttpResponse, ProjectConfig,
    Target,
};
use pc_sandbox::{Sandbox, SandboxSpec, ToolSpec};
use pc_scanners::DynamicContext;
use pc_scanners::semgrep::{self, IMAGE};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use uuid::Uuid;

pub struct RealEngine {
    /// Marks our sandboxes, so that several servers can share one Docker.
    instance: String,
    /// The project asked about last. Reading a large one takes seconds and 100 MB, so one is
    /// kept. A copy never changes in place, so its path says which it is.
    opened: Mutex<Option<(PathBuf, Arc<Workspace>)>>,
}

impl RealEngine {
    pub fn new(instance: String) -> Self {
        Self {
            instance,
            opened: Mutex::default(),
        }
    }

    /// Whoever asks while the project is being read waits for it instead of reading it too.
    fn open(&self, root: &Path) -> Result<Arc<Workspace>> {
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((path, workspace)) = opened.as_ref()
            && path == root
        {
            return Ok(workspace.clone());
        }
        // Not both in memory.
        *opened = None;
        let started = Instant::now();
        let workspace = Arc::new(Workspace::open(root)?);
        tracing::info!("read {} in {:?}", root.display(), started.elapsed());
        *opened = Some((root.to_owned(), workspace.clone()));
        Ok(workspace)
    }
}

#[async_trait]
impl Engine for RealEngine {
    fn endpoints(&self, root: &Path) -> Result<Vec<Endpoint>> {
        Ok(self.open(root)?.endpoints())
    }

    fn trace(&self, root: &Path, endpoint: &Endpoint) -> Result<DependencyGraph> {
        self.open(root)?.trace(endpoint)
    }

    fn config(&self, root: &Path) -> Result<ProjectConfig> {
        pc_analyzer::load_config(root)
    }

    fn plan(&self, root: &Path, endpoint: &Endpoint) -> Result<BuildPlan> {
        self.open(root)?.plan(endpoint)
    }

    fn forget(&self, root: &Path) {
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        if opened.as_ref().is_some_and(|(path, _)| path == root) {
            *opened = None;
        }
    }

    fn scan(&self, root: &Path, project_id: Uuid) -> Result<pc_scanners::StaticScan> {
        let endpoints = self.endpoints(root).unwrap_or_default();
        let mut scan = pc_scanners::run_static_for(root, project_id, endpoints)?;
        for file in pc_js::oversized_files(root) {
            if !scan.skipped.iter().any(|(f, _)| *f == file) {
                scan.skipped.push((file, "it is over 1 MiB".into()));
            }
        }
        Ok(scan)
    }

    fn reproduces(&self, finding: &Finding, response: &HttpResponse) -> Option<bool> {
        pc_scanners::reproduces(finding, response)
    }

    async fn semgrep_ready(&self) -> Result<bool> {
        pc_sandbox::has_image(IMAGE).await
    }

    async fn install_semgrep(&self, guard: Guard) -> Result<()> {
        pc_sandbox::pull_image(IMAGE, guard).await
    }

    async fn semgrep(
        &self,
        run: ToolRun,
        guard: Guard,
        sink: Arc<dyn EventSink>,
    ) -> Result<pc_scanners::StaticScan> {
        let (root, stack) = (run.root, run.stack);
        let job = tokio::task::spawn_blocking(move || semgrep::job(&root, stack)).await??;
        let spec = ToolSpec {
            id: run.id,
            instance: self.instance.clone(),
            image: IMAGE.into(),
            command: job.command.clone(),
            files: job.files.clone(),
            env: job.env.clone(),
            memory_bytes: job.memory_bytes,
            timeout: job.timeout,
        };
        let output = pc_sandbox::run_tool(spec, guard, sink).await?;
        ensure!(
            !output.timed_out,
            "it did not finish within {} seconds",
            job.timeout.as_secs()
        );
        ensure!(!output.truncated, "its report was too long to read");
        semgrep::read(
            &job,
            &output.stdout,
            output.exit_code,
            run.project_id,
            &run.endpoints,
        )
        .with_context(|| match output.stderr.trim() {
            "" => "its report".to_owned(),
            said => {
                let from = said.char_indices().rev().nth(499).map_or(0, |(at, _)| at);
                format!("it said: {}", &said[from..])
            }
        })
    }

    async fn docker_version(&self) -> Option<String> {
        pc_sandbox::docker_version().await
    }

    async fn start(
        &self,
        request: SandboxRequest,
        guard: Guard,
        sink: Arc<dyn EventSink>,
    ) -> Result<Box<dyn Target>> {
        let SandboxRequest {
            id,
            project_id,
            root,
            config,
            plan,
        } = request;
        let instance = self.instance.clone();
        let spec = SandboxSpec {
            instance,
            id,
            project: project_id.to_string(),
            root,
            config,
            plan,
        };
        Ok(Box::new(Sandbox::start(spec, guard, sink).await?))
    }

    async fn destroy(&self, id: &str) -> Result<()> {
        pc_sandbox::destroy(id).await
    }

    async fn cleanup_orphans(&self) -> Result<usize> {
        pc_sandbox::cleanup_orphans(&self.instance).await
    }

    async fn remove_images(&self, project_id: Uuid) -> Result<usize> {
        pc_sandbox::remove_images(&self.instance, &project_id.to_string()).await
    }

    async fn test(&self, run: DynamicRun<'_>) -> Result<()> {
        let context = DynamicContext {
            project_id: run.project_id,
            session_id: run.session_id,
            endpoint: run.endpoint,
            endpoints: run.endpoints,
            config: run.config,
            suites: run.suites,
            target: run.target,
            sink: run.sink,
        };
        pc_scanners::run_dynamic(context).await.map(drop)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_project_is_read_once_until_it_is_forgotten() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let (one, other) = (
            fixtures.join("vuln-express"),
            fixtures.join("fixed-express"),
        );
        let engine = RealEngine::new("test".into());
        let first = engine.open(&one).unwrap();
        assert!(Arc::ptr_eq(&first, &engine.open(&one).unwrap()));

        engine.forget(&other);
        assert!(Arc::ptr_eq(&first, &engine.open(&one).unwrap()));
        engine.forget(&one);
        assert!(!Arc::ptr_eq(&first, &engine.open(&one).unwrap()));

        // Another project takes its place, and is not mistaken for it.
        let endpoint = &engine.endpoints(&one).unwrap()[0];
        assert!(!Arc::ptr_eq(
            &engine.open(&one).unwrap(),
            &engine.open(&other).unwrap()
        ));
        let graph = engine.trace(&one, endpoint).unwrap();
        assert!(graph.nodes.iter().any(|n| n.id.contains("server.js")));
        assert!(engine.open(&fixtures.join("no-such-app")).is_err());
    }
}
