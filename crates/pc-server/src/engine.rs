//! Everything the server needs from the analyzer, sandbox and scanners, behind one
//! trait so the run lifecycle can be tested without Docker.

use anyhow::Result;
use async_trait::async_trait;
use pc_core::{
    BuildPlan, DependencyGraph, Endpoint, EventSink, Finding, Guard, HttpResponse, ProjectConfig,
    Stack, Suite, Target,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

pub struct SandboxRequest {
    pub id: String,
    pub project_id: Uuid,
    pub root: PathBuf,
    pub config: ProjectConfig,
    pub plan: BuildPlan,
}

/// A program run over the source of a project.
pub struct ToolRun {
    pub id: String,
    pub root: PathBuf,
    pub stack: Stack,
    pub project_id: Uuid,
    pub endpoints: Arc<Vec<Endpoint>>,
}

pub struct DynamicRun<'a> {
    pub project_id: Uuid,
    pub session_id: Uuid,
    pub endpoint: &'a Endpoint,
    pub endpoints: &'a [Endpoint],
    pub config: &'a ProjectConfig,
    pub suites: &'a [Suite],
    pub target: &'a dyn Target,
    pub sink: &'a dyn EventSink,
}

#[async_trait]
pub trait Engine: Send + Sync {
    fn endpoints(&self, root: &Path) -> Result<Vec<Endpoint>>;
    fn trace(&self, root: &Path, endpoint: &Endpoint) -> Result<DependencyGraph>;
    fn config(&self, root: &Path) -> Result<ProjectConfig>;
    fn plan(&self, root: &Path, endpoint: &Endpoint) -> Result<BuildPlan>;
    /// The copy at `root` is gone; whatever was kept of it can go too.
    fn forget(&self, _root: &Path) {}
    fn scan(&self, root: &Path, project_id: Uuid) -> Result<pc_scanners::StaticScan>;
    fn reproduces(&self, finding: &Finding, response: &HttpResponse) -> Option<bool>;

    /// Whether Semgrep is on this machine. Fails if Docker does not answer.
    async fn semgrep_ready(&self) -> Result<bool>;
    /// Downloads it. Only on the user's word, and stopped by the kill switch.
    async fn install_semgrep(&self, guard: Guard) -> Result<()>;
    /// Everything it finds in the project. `destroy` with the id of the run removes what is
    /// left of it.
    async fn semgrep(
        &self,
        run: ToolRun,
        guard: Guard,
        sink: Arc<dyn EventSink>,
    ) -> Result<pc_scanners::StaticScan>;

    async fn docker_version(&self) -> Option<String>;
    async fn start(
        &self,
        request: SandboxRequest,
        guard: Guard,
        sink: Arc<dyn EventSink>,
    ) -> Result<Box<dyn Target>>;
    /// Safe to call at any time, whatever `start` managed to create.
    async fn destroy(&self, id: &str) -> Result<()>;
    async fn cleanup_orphans(&self) -> Result<usize>;
    /// Images hold a copy of the project's source, so they go when the project goes.
    async fn remove_images(&self, project_id: Uuid) -> Result<usize>;
    /// Reports through `run.sink`; nothing else is returned.
    async fn test(&self, run: DynamicRun<'_>) -> Result<()>;
}
