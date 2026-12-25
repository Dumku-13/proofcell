//! Reads an Express or FastAPI project without running it: which endpoints it has, what
//! one of them depends on, and what a sandbox needs to contain to serve it.

mod aliases;
mod analysis;
mod bindings;
mod chain;
mod config;
mod deps;
mod examples;
mod graph;
mod guards;
mod hosts;
mod interp;
pub mod npm;
mod outline;
mod params;
pub mod pypi;
mod python;
mod routes;
mod secrets;
mod select;
mod stack;

#[cfg(test)]
mod examples_tests;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
mod usage;
#[cfg(test)]
mod usage_tests;

pub use config::load_config;

pub use select::is_secret;
pub use stack::{is_plain_file, is_python_leftover, stack};

/// Packages the sandbox replaces with a stand-in of its own, and why. Each needs an install
/// script for its native part, and those are never run.
pub const STAND_INS: [(&str, &str); 1] = [(
    "sqlite3",
    "not the real package: a stand-in on Node's built-in SQLite, because sqlite3 needs an \
     install script and install scripts are never run. Queries still run on real SQLite",
)];

/// What is written to a file made for `ProjectConfig::placeholders`, and what that is, for
/// display.
pub fn placeholder(path: &str) -> (&'static str, &'static str) {
    // Reading an empty file as JSON fails.
    if path.to_ascii_lowercase().ends_with(".json") {
        (
            "{}",
            "an empty JSON object: the project does not have the real file",
        )
    } else {
        ("", "an empty file: the project does not have the real one")
    }
}

use analysis::Analysis;
use anyhow::Result;
use pc_core::{BuildPlan, DependencyGraph, Endpoint};
use select::{KeyCheck, Selection, fake_env};
use std::path::{Path, PathBuf};

/// A project read once, to ask several things about. Reading and parsing it is most of the
/// time a map takes. It shows the sources as they were when it was opened: open it again
/// when they change.
pub struct Workspace(Read);

enum Read {
    Express(Box<Express>),
    Python(Box<python::Workspace>),
}

struct Express {
    root: PathBuf,
    analysis: Analysis,
    keys: KeyCheck,
}

/// A server keeps one and asks it from any thread.
const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<Workspace>();
};

impl Workspace {
    pub fn open(root: &Path) -> Result<Self> {
        Ok(Self(match stack(root) {
            Some(pc_core::Stack::Fastapi) => Read::Python(Box::new(python::Workspace::open(root)?)),
            // Anything else is read as before, and says what it lacks.
            _ => Read::Express(Box::new(Express {
                root: root.to_owned(),
                analysis: Analysis::load(root)?,
                keys: KeyCheck::default(),
            })),
        }))
    }

    /// Every route that can be resolved statically, with its full mounted path.
    pub fn endpoints(&self) -> Vec<Endpoint> {
        match &self.0 {
            Read::Express(express) => express.endpoints(),
            Read::Python(python) => python.endpoints(),
        }
    }

    pub fn trace(&self, endpoint: &Endpoint) -> Result<DependencyGraph> {
        match &self.0 {
            Read::Express(express) => express.trace(endpoint),
            Read::Python(python) => python.trace(endpoint),
        }
    }

    pub fn plan(&self, endpoint: &Endpoint) -> Result<BuildPlan> {
        match &self.0 {
            Read::Express(express) => express.plan(endpoint),
            Read::Python(python) => python.plan(endpoint),
        }
    }
}

impl Express {
    fn endpoints(&self) -> Vec<Endpoint> {
        let routes = self.analysis.routes.iter();
        routes.map(|r| r.endpoint.clone()).collect()
    }

    fn trace(&self, endpoint: &Endpoint) -> Result<DependencyGraph> {
        let (root, analysis) = (self.root.as_path(), &self.analysis);
        let route = analysis.route(&endpoint.id)?;
        let selection = Selection::new(root, analysis, route, &self.keys)?;
        let mut coarse = usage::whole_files(root, analysis, route);
        let named = usage::usage(root, analysis, route);
        // A path put together while running may name any file, so none is surely unused.
        coarse.any_asset = coarse.builds_paths || named.builds_paths;
        let mut graph = graph::build(analysis, &selection, &route.endpoint, &coarse);
        // Gave up, or nothing to tell apart: then the whole files are all that is known.
        if coarse.unknown.is_some() || named.unknown.is_some() {
            return Ok(graph);
        }
        let exact = graph::build(analysis, &selection, &route.endpoint, &named);
        // Same project and selection, so the same nodes in the same order.
        for (node, exact) in graph.nodes.iter_mut().zip(exact.nodes) {
            node.use_uncertain =
                node.used_by_endpoint == Some(true) && exact.used_by_endpoint != Some(true);
            if exact.used_by_endpoint == Some(true) {
                node.used_by_endpoint = Some(true);
            }
        }
        Ok(graph)
    }

    fn plan(&self, endpoint: &Endpoint) -> Result<BuildPlan> {
        let analysis = &self.analysis;
        let route = analysis.route(&endpoint.id)?;
        let selection = Selection::new(&self.root, analysis, route, &self.keys)?;
        let env = fake_env(analysis, &selection);
        let files: Vec<String> = selection
            .sources
            .union(&selection.assets)
            .cloned()
            .collect();
        let excluded = selection.total_files.saturating_sub(files.len()) as u32;
        Ok(BuildPlan {
            stack: pc_core::Stack::Express,
            asgi: None,
            entry: selection.entry,
            files,
            excluded,
            stub_modules: selection.stubbed.into_iter().collect(),
            placeholders: selection.placeholders,
            packages: selection.packages.into_iter().collect(),
            not_installed: Default::default(),
            env,
            services: selection.services,
        })
    }
}

/// Every route that can be resolved statically, with its full mounted path.
pub fn list_endpoints(root: &Path) -> Result<Vec<Endpoint>> {
    Ok(Workspace::open(root)?.endpoints())
}

pub fn trace(root: &Path, endpoint: &Endpoint) -> Result<DependencyGraph> {
    Workspace::open(root)?.trace(endpoint)
}

pub fn plan(root: &Path, endpoint: &Endpoint) -> Result<BuildPlan> {
    Workspace::open(root)?.plan(endpoint)
}
