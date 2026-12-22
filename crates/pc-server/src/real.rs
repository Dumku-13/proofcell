//! The production engine: the analyzer, sandbox and scanner crates.

use crate::engine::{DynamicRun, Engine, SandboxRequest};
use anyhow::{Result, bail};
use async_trait::async_trait;
use pc_core::{
    BuildPlan, DependencyGraph, Endpoint, EventSink, Finding, Guard, HttpResponse, ProjectConfig,
    Target,
};
use pc_scanners::DynamicContext;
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

    fn scan(&self, root: &Path, project_id: Uuid) -> Result<Vec<Finding>> {
        pc_scanners::run_static(root, project_id)
    }

    fn reproduces(&self, finding: &Finding, response: &HttpResponse) -> Option<bool> {
        pc_scanners::reproduces(finding, response)
    }

    async fn docker_version(&self) -> Option<String> {
        None
    }

    async fn start(
        &self,
        _: SandboxRequest,
        _: Guard,
        _: Arc<dyn EventSink>,
    ) -> Result<Box<dyn Target>> {
        bail!("the sandbox is not merged yet")
    }

    async fn destroy(&self, _: &str) -> Result<()> {
        Ok(())
    }

    async fn cleanup_orphans(&self) -> Result<usize> {
        Ok(0)
    }

    async fn test(&self, run: DynamicRun<'_>) -> Result<()> {
        let context = DynamicContext {
            project_id: run.project_id,
            session_id: run.session_id,
            endpoint: run.endpoint,
            config: run.config,
            suites: run.suites,
            target: run.target,
            sink: run.sink,
        };
        pc_scanners::run_dynamic(context).await.map(drop)
    }
}
