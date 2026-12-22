//! The production engine: the analyzer, sandbox and scanner crates.

use crate::engine::{DynamicRun, Engine, SandboxRequest};
use anyhow::{Result, bail};
use async_trait::async_trait;
use pc_core::{
    BuildPlan, DependencyGraph, Endpoint, EventSink, Finding, Guard, HttpResponse, ProjectConfig,
    Target,
};
use std::path::Path;
use std::sync::Arc;
use uuid::Uuid;

pub struct RealEngine;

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

    fn scan(&self, _root: &Path, _project_id: Uuid) -> Result<Vec<Finding>> {
        bail!("the white-box scanner is not merged yet")
    }

    fn reproduces(&self, _finding: &Finding, _response: &HttpResponse) -> Option<bool> {
        None
    }

    async fn docker_version(&self) -> Option<String> {
        None
    }

    async fn start(
        &self,
        _request: SandboxRequest,
        _guard: Guard,
        _sink: Arc<dyn EventSink>,
    ) -> Result<Box<dyn Target>> {
        bail!("the sandbox is not merged yet")
    }

    async fn destroy(&self, _id: &str) -> Result<()> {
        Ok(())
    }

    async fn cleanup_orphans(&self) -> Result<usize> {
        Ok(0)
    }

    async fn test(&self, _run: DynamicRun<'_>) -> Result<()> {
        bail!("the scanners are not merged yet")
    }
}
