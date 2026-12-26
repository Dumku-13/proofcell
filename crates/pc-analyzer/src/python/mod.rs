//! FastAPI projects, read without running them: the same questions as for Express.

mod calls;
mod depends;
mod env;
mod facts;
mod files;
#[cfg(test)]
mod fixture_tests;
mod gaps;
mod graph;
mod interp;
mod modules;
mod packages;
mod params;
mod routes;
mod select;
mod settings;
mod syntax;
mod types;
mod usage;
mod values;

#[cfg(test)]
mod tests;

use crate::select::KeyCheck;
use anyhow::{Context, Result, bail};
use facts::Facts;
use interp::{Interp, Val};
use modules::{Modules, Target};
use pc_core::{BuildPlan, DependencyGraph, Endpoint, ProjectConfig};
use pc_js::SourceFile;
use routes::{App, Route};
use select::Selection;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub(crate) struct Project {
    pub config: ProjectConfig,
    pub files: Vec<SourceFile>,
    pub modules: Modules,
    pub facts: Vec<Facts>,
    pub routes: Vec<Route>,
    pub apps: Vec<App>,
    /// For each file, the module-level names of the routers it makes.
    pub routers: Vec<BTreeSet<String>>,
    /// What could not be read and may hide a route or a guard.
    pub gaps: Vec<String>,
}

/// The folders whose lists of packages hold for the project: above each app's file and
/// the configured entry, and the root.
pub(crate) fn app_folders(root: &Path) -> Vec<String> {
    let mut folders = BTreeSet::new();
    if let Ok(project) = Project::load(root) {
        let apps = project.apps.iter();
        let held = apps.flat_map(|a| a.holders.iter().map(|(f, _)| *f).chain([a.file]));
        let configured = project.configured_entry().map(|(f, _)| f);
        for file in held.chain(configured) {
            let path = &project.modules.paths[file];
            if !files::is_test_file(path) {
                folders.extend(crate::pypi::folders_above(path));
            }
        }
    }
    folders.insert(String::new());
    // The nearest first: a longer path sorts after its parent.
    folders.into_iter().rev().collect()
}

/// The file of `package.module`, wherever in the project it is imported from.
fn module_file(modules: &Modules, module: &str) -> Option<usize> {
    if let (Target::File(id), _) = modules.absolute("", module) {
        return Some(id);
    }
    // `backend/app/main.py` served as `app.main`: take it if only one file fits.
    let path = module.replace('.', "/");
    let ends = [format!("/{path}.py"), format!("/{path}/__init__.py")];
    let mut found = (0..modules.paths.len())
        .filter(|id| ends.iter().any(|end| modules.paths[*id].ends_with(end)));
    found.next().filter(|_| found.next().is_none())
}

/// What `entry` in proofcell.json names: a file, and the variable if it is written.
fn entry_named(modules: &Modules, entry: &str) -> Option<(usize, Option<String>)> {
    match entry.split_once(':') {
        Some((module, variable)) => {
            let dotted = !module.contains(['/', '\\']) && !module.ends_with(".py");
            let file = if dotted {
                module_file(modules, module)
            } else {
                crate::config::clean_relative(module).and_then(|p| modules.id_of(&p))
            };
            let named =
                !variable.is_empty() && variable.chars().all(|c| c.is_alphanumeric() || c == '_');
            file.filter(|_| named)
                .map(|f| (f, Some(variable.to_owned())))
        }
        None => {
            let file = crate::config::clean_relative(entry).and_then(|p| modules.id_of(&p));
            file.map(|f| (f, None))
        }
    }
}

/// `entry` as it is kept: a file path without a variable, or `module:variable` as written.
pub(crate) fn check_entry(root: &Path, entry: &str) -> Option<String> {
    let modules = Modules::new(files::source_files(root));
    let (file, variable) = entry_named(&modules, entry)?;
    Some(match variable {
        Some(_) => entry.to_owned(),
        None => modules.paths[file].clone(),
    })
}

impl Project {
    pub fn load(root: &Path) -> Result<Self> {
        let config = crate::config::read_config(root)?;
        let (files, left_out) = files::parse_files(root);
        let modules = Modules::new(files.iter().map(|f| f.path.clone()).collect());
        let mut facts: Vec<Facts> =
            pc_js::on_threads(&(0..files.len()).collect::<Vec<_>>(), |id| {
                facts::facts(&modules, *id, &files[*id])
            });

        let mut interp = Interp::new(&files, &modules);
        let entry = config
            .entry
            .as_deref()
            .and_then(|e| entry_named(&modules, e));
        if let Some((file, _)) = entry {
            interp.run_module(file);
        }
        for (id, path) in modules.paths.iter().enumerate() {
            if !files::is_test_file(path) {
                interp.run_module(id);
            }
        }
        interp.run_factories();
        gaps::unrun(&mut interp);
        if interp.cut_short() {
            interp.incomplete = true;
            interp.gaps.insert(
                "the project is too large to be read to its end: routes and checks may be \
                 missing"
                    .to_owned(),
            );
        }
        if left_out > 0 {
            interp.incomplete = true;
            interp.gaps.insert(format!(
                "{left_out} Python files are too large or too many and were not read"
            ));
        }
        settings::add(&mut interp, &mut facts);
        let (routes, apps) = routes::flatten(&mut interp);
        let routers = (0..files.len())
            .map(|file| {
                interp.globals[file]
                    .iter()
                    .filter_map(|(name, value)| match value {
                        Val::Object(id) => {
                            let object = &interp.objects[*id];
                            (!object.is_app && object.file == file).then(|| (*name).to_owned())
                        }
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        let gaps: Vec<String> = std::mem::take(&mut interp.gaps).into_iter().collect();
        for gap in &gaps {
            tracing::warn!("{gap}");
        }
        drop(interp);

        Ok(Self {
            config,
            files,
            modules,
            facts,
            routes,
            apps,
            routers,
            gaps,
        })
    }

    pub fn configured_entry(&self) -> Option<(usize, Option<String>)> {
        entry_named(&self.modules, self.config.entry.as_deref()?)
    }

    /// What loading `file` loads: it and every project file it imports.
    pub fn loads(&self, file: usize) -> BTreeSet<usize> {
        let mut reached = BTreeSet::new();
        let mut queue = vec![file];
        while let Some(id) = queue.pop() {
            if reached.insert(id) {
                queue.extend(self.facts[id].files.iter().copied());
            }
        }
        reached
    }

    /// The entry uvicorn would be pointed at when proofcell.json names none.
    pub fn detected_entry(&self) -> Option<String> {
        let route = self.routes.first();
        let app = &self.apps[route
            .map_or(0, |r| r.app)
            .min(self.apps.len().checked_sub(1)?)];
        let (file, variable) = app
            .holders
            .iter()
            .min_by_key(|(f, v)| (files::is_test_file(&self.modules.paths[*f]), v != "app"))
            .or(app.factory.as_ref())?;
        let path = &self.modules.paths[*file];
        let base = if path.starts_with("src/") { "src" } else { "" };
        let module = modules::dotted_name(path, base)?;
        Some(format!("{module}:{variable}"))
    }

    fn route(&self, id: &str) -> Result<&Route> {
        self.routes
            .iter()
            .find(|r| r.endpoint.id == id)
            .with_context(|| format!("no endpoint {id} in this project"))
    }
}

/// A Python project read once. See [`crate::Workspace`].
pub(crate) struct Workspace {
    root: PathBuf,
    project: Project,
    keys: KeyCheck,
}

impl Workspace {
    pub fn open(root: &Path) -> Result<Self> {
        let project = Project::load(root)?;
        if project.routes.is_empty() && !project.files.is_empty() && project.apps.is_empty() {
            bail!("no FastAPI app was found in the Python files of this project");
        }
        // An empty list would read as a project without endpoints.
        if project.routes.is_empty() && !project.gaps.is_empty() {
            bail!("no endpoint could be listed: {}", project.gaps.join("; "));
        }
        Ok(Self {
            root: root.to_owned(),
            project,
            keys: KeyCheck::default(),
        })
    }

    pub fn endpoints(&self) -> Vec<Endpoint> {
        let routes = self.project.routes.iter();
        routes.map(|r| r.endpoint.clone()).collect()
    }

    pub fn trace(&self, endpoint: &Endpoint) -> Result<DependencyGraph> {
        let route = self.project.route(&endpoint.id)?;
        let selection = Selection::new(&self.root, &self.project, route, &self.keys)?;
        let usage = usage::usage(&self.project, route);
        Ok(graph::build(&self.project, &selection, route, &usage))
    }

    pub fn plan(&self, endpoint: &Endpoint) -> Result<BuildPlan> {
        let project = &self.project;
        let route = project.route(&endpoint.id)?;
        let selection = Selection::new(&self.root, project, route, &self.keys)?;
        let files = selection.files(project);
        let excluded = selection.total_files.saturating_sub(files.len()) as u32;
        let stubbed = selection.stubbed.iter();
        Ok(BuildPlan {
            stack: pc_core::Stack::Fastapi,
            asgi: Some(selection.asgi),
            entry: selection.entry,
            files,
            excluded,
            stub_modules: stubbed
                .map(|id| project.modules.paths[*id].clone())
                .collect(),
            placeholders: selection.placeholders,
            packages: selection.packages.into_iter().collect(),
            not_installed: selection
                .not_installed
                .into_iter()
                .map(|(name, why)| (name, why.to_owned()))
                .collect(),
            env: selection.env,
            services: selection.services,
        })
    }
}
