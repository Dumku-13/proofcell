//! The production engine: the analyzer, sandbox and scanner crates.

use crate::engine::{DynamicRun, Engine, SandboxRequest};
use anyhow::Result;
use async_trait::async_trait;
use pc_core::{
    BuildPlan, DependencyGraph, Endpoint, EventSink, Finding, Guard, HttpResponse, ProjectConfig,
    Target,
};
use pc_sandbox::{Sandbox, SandboxSpec};
use pc_scanners::DynamicContext;
use std::path::Path;
use std::sync::Arc;
use uuid::Uuid;

pub struct RealEngine {
    /// Marks our sandboxes, so that several servers can share one Docker.
    pub instance: String,
}

#[async_trait]
impl Engine for RealEngine {
    fn endpoints(&self, root: &Path) -> Result<Vec<Endpoint>> {
        pc_analyzer::list_endpoints(root)
    }

    fn trace(&self, root: &Path, endpoint: &Endpoint) -> Result<DependencyGraph> {
        pc_analyzer::trace(root, endpoint)
    }

    fn config(&self, root: &Path) -> Result<ProjectConfig> {
        pc_analyzer::load_config(root)
    }

    fn plan(&self, root: &Path, endpoint: &Endpoint) -> Result<BuildPlan> {
        pc_analyzer::plan(root, endpoint)
    }

    fn scan(&self, root: &Path, project_id: Uuid) -> Result<pc_scanners::StaticScan> {
        let mut scan = pc_scanners::run_static(root, project_id)?;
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
