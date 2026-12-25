//! Which files, packages, variables and databases one endpoint of a Python app needs.

use super::Project;
use super::env::{self, Usage};
use super::facts::{EnvRead, attributes_of};
use super::files::is_test_file;
use super::modules::{dotted_name, parent};
use super::packages::{Needs, packages};
use super::routes::Route;
use crate::select::{KeyCheck, asset_names, is_secret, names_file, seed_for};
use crate::stack::is_python_leftover;
use anyhow::{Context, Result, bail};
use pc_core::ServiceSpec;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MAX_ASSET_BYTES: u64 = 5 * 1024 * 1024;
const PORT: u16 = 8000;

pub(crate) struct Selection {
    pub entry: String,
    /// `module:variable`, for uvicorn.
    pub asgi: String,
    pub sources: BTreeSet<usize>,
    /// Files that are not Python: templates, static files, data.
    pub assets: BTreeSet<String>,
    pub stubbed: BTreeSet<usize>,
    pub placeholders: Vec<String>,
    pub missing: BTreeSet<String>,
    pub total_files: usize,
    pub packages: BTreeSet<String>,
    pub not_installed: BTreeMap<String, &'static str>,
    pub services: Vec<ServiceSpec>,
    pub env: BTreeMap<String, String>,
    pub declared: crate::pypi::Declared,
}

/// Every file of the project that could matter, with its size.
fn all_files(root: &Path) -> Vec<(String, u64)> {
    let mut files: Vec<(String, u64)> = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .follow_links(false)
        .filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_some_and(|t| t.is_dir()) {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            !(is_python_leftover(e.path(), &name)
                || matches!(name.as_ref(), "node_modules" | ".git" | "coverage"))
        })
        .build()
        .flatten()
        // Links are not followed, so nothing outside the project gets in.
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|e| {
            let size = e.metadata().map_or(0, |m| m.len());
            Some((pc_js::relative(root, e.path())?, size))
        })
        .collect();
    files.sort();
    files
}

/// Lists of packages and what builds the project: not data of the app.
fn is_manifest(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    crate::pypi::MANIFESTS.contains(&name)
        || crate::pypi::LOCKFILES.contains(&name)
        || (name.starts_with("requirements") && name.ends_with(".txt"))
        || matches!(
            name,
            "proofcell.json"
                | "Dockerfile"
                | ".dockerignore"
                | ".gitignore"
                | "pip.conf"
                | ".pypirc"
        )
}

/// The app a route is served by, and the file and variable that uvicorn is pointed at.
fn entry_of(project: &Project, route: &Route) -> Result<(usize, String)> {
    let app = &project.apps[route.app];
    let configured = project.configured_entry();
    if let Some((file, variable)) = &configured {
        let named = variable.as_ref().map(|v| (*file, v.clone()));
        let found = app
            .holders
            .iter()
            .find(|(f, v)| f == file && variable.as_ref().is_none_or(|n| n == v))
            .cloned();
        // A module that only passes the app on: `from app.core import app`.
        if let Some(found) =
            found.or_else(|| named.filter(|(f, _)| project.loads(*f).contains(&app.file)))
        {
            return Ok(found);
        }
    }
    let best = app.holders.iter().min_by_key(|(file, variable)| {
        let path = &project.modules.paths[*file];
        let name = path.rsplit('/').next().unwrap_or(path);
        let usual = matches!(name, "main.py" | "app.py" | "asgi.py" | "server.py");
        (
            is_test_file(path),
            !usual,
            variable != "app",
            path.matches('/').count(),
            path.clone(),
        )
    });
    best.cloned()
        .or_else(|| app.factory.clone())
        .with_context(|| {
            format!(
                "no module-level variable holds the app of {}; set \"entry\" in proofcell.json, \
                 as \"package.module:app\"",
                project.modules.paths[app.file]
            )
        })
}

/// The folder module names start from, as the project's own imports have it.
fn base_of(project: &Project, entry: usize, loaded: &BTreeSet<usize>) -> String {
    let path = &project.modules.paths[entry];
    let mut votes: BTreeMap<&str, usize> = BTreeMap::new();
    for id in loaded {
        for base in &project.facts[*id].bases {
            let inside = base.is_empty() || path.starts_with(&format!("{base}/"));
            if inside {
                *votes.entry(base.as_str()).or_default() += 1;
            }
        }
    }
    let voted = votes
        .iter()
        .max_by_key(|(base, n)| (**n, usize::MAX - base.len()));
    if let Some((base, _)) = voted
        && dotted_name(path, base).is_some()
    {
        return (*base).to_owned();
    }
    let is_package = |dir: &str| {
        let init = if dir.is_empty() {
            "__init__.py".to_owned()
        } else {
            format!("{dir}/__init__.py")
        };
        project.modules.id_of(&init).is_some()
    };
    let mut dir = parent(path);
    if !dir.is_empty() && is_package(dir) {
        while !dir.is_empty() && is_package(dir) {
            dir = parent(dir);
        }
        return dir.to_owned();
    }
    if path.starts_with("src/") {
        return "src".to_owned();
    }
    match dotted_name(path, "") {
        Some(_) => String::new(),
        None => parent(path).to_owned(),
    }
}

/// Modules whose routers are mounted and not otherwise used by what is kept: their
/// routes can be left out by putting an empty router in their place.
fn may_be_stubbed(project: &Project, target: usize, kept: &BTreeSet<usize>) -> bool {
    let routers = &project.routers[target];
    kept.iter().filter(|f| **f != target).all(|from| {
        project.facts[*from]
            .imports
            .iter()
            .filter(|i| i.file == target)
            .all(|import| match &import.names {
                Some(names) => names.iter().all(|n| routers.contains(n)),
                None => attributes_of(&project.files[*from], &import.local)
                    .is_some_and(|used| used.iter().all(|n| routers.contains(n))),
            })
    })
}

/// Follows imports from `roots`, not into modules that will be stubbed.
fn closure(
    project: &Project,
    roots: &BTreeSet<usize>,
    stubs: &BTreeSet<usize>,
) -> (BTreeSet<usize>, BTreeSet<usize>) {
    let mut reached = BTreeSet::new();
    let mut stubbed = BTreeSet::new();
    let mut queue: Vec<usize> = roots.iter().copied().collect();
    while let Some(id) = queue.pop() {
        if stubs.contains(&id) {
            stubbed.insert(id);
            // What loading its package runs is still loaded.
            queue.extend(project.modules.packages_of(&project.modules.paths[id]));
            continue;
        }
        if reached.insert(id) {
            queue.extend(project.facts[id].files.iter().copied());
        }
    }
    (reached, stubbed)
}

impl Selection {
    pub fn new(root: &Path, project: &Project, route: &Route, keys: &KeyCheck) -> Result<Self> {
        let (entry_file, variable) = entry_of(project, route)?;
        let entry = project.modules.paths[entry_file].clone();

        let mut roots = BTreeSet::from([entry_file]);
        roots.extend(route.chain_files.iter().copied());
        let hooks = &project.apps[route.app].hooks;
        roots.extend(hooks.iter().map(|(file, _, _)| *file));
        let packages_of: Vec<usize> = roots
            .iter()
            .flat_map(|id| project.modules.packages_of(&project.modules.paths[*id]))
            .collect();
        roots.extend(packages_of);

        let mut candidates: BTreeSet<usize> = (0..project.files.len())
            .filter(|id| {
                !project.routers[*id].is_empty()
                    && !roots.contains(id)
                    && !project.modules.paths[*id].ends_with("__init__.py")
            })
            .collect();
        let (mut reached, mut stubbed) = closure(project, &roots, &candidates);
        loop {
            let needed: Vec<usize> = stubbed
                .iter()
                .copied()
                .filter(|target| !may_be_stubbed(project, *target, &reached))
                .collect();
            if needed.is_empty() {
                break;
            }
            for id in needed {
                candidates.remove(&id);
            }
            (reached, stubbed) = closure(project, &roots, &candidates);
        }
        let opaque = reached.iter().any(|id| project.facts[*id].dynamic);
        if opaque {
            // We cannot tell what gets loaded, so ship all of the source.
            let all =
                (0..project.files.len()).filter(|id| !is_test_file(&project.modules.paths[*id]));
            reached.extend(all);
            stubbed.clear();
        }
        let base = base_of(project, entry_file, &reached);
        let module = dotted_name(&entry, &base)
            .with_context(|| format!("{entry} cannot be imported as a module by its name"))?;
        let asgi = format!("{module}:{variable}");
        let sources: BTreeSet<usize> = reached
            .iter()
            .copied()
            .filter(|id| !is_secret(&project.modules.paths[*id]))
            .collect();
        if !sources.contains(&entry_file) {
            bail!("{entry} is treated as a secret file and cannot be copied in");
        }

        let all = all_files(root);
        let known: BTreeSet<&str> = all.iter().map(|(p, _)| p.as_str()).collect();
        let strings: BTreeSet<&str> = sources
            .iter()
            .flat_map(|id| project.facts[*id].strings.iter().map(String::as_str))
            .collect();
        let names = asset_names(strings.iter().copied());
        let mut assets: BTreeSet<String> = all
            .iter()
            .filter(|(path, size)| {
                *size <= MAX_ASSET_BYTES
                    && !path.ends_with(".py")
                    && !path.ends_with(".pyc")
                    && !is_secret(path)
                    && !is_manifest(path)
                    && names_file(&names, path)
            })
            .map(|(path, _)| path.clone())
            .collect();
        let mut placeholders = Vec::new();
        for path in &project.config.placeholders {
            if known.contains(path.as_str()) {
                if !path.ends_with(".py") {
                    assets.insert(path.clone());
                }
            } else if !root.join(path).exists() {
                placeholders.push(path.clone());
            }
        }
        let written: BTreeSet<&String> = sources
            .iter()
            .flat_map(|id| &project.facts[*id].writes)
            .collect();
        let missing = sources
            .iter()
            .flat_map(|id| &project.facts[*id].reads)
            .filter(|p| !known.contains(p.as_str()) && !written.contains(p))
            .filter(|p| !placeholders.contains(p) && !root.join(p).exists())
            .filter(|p| crate::config::placeholder(root, p).is_ok())
            .cloned()
            .collect();
        let looked_at: Vec<&String> = assets.iter().collect();
        let holds = pc_js::on_threads(&looked_at, |path| keys.holds(root, path));
        let keys_found: Vec<String> = looked_at
            .into_iter()
            .zip(holds)
            .filter(|&(_, holds)| holds)
            .map(|(path, _)| path.clone())
            .collect();
        for path in &keys_found {
            assets.remove(path);
        }

        let imports: BTreeSet<&str> = sources
            .iter()
            .flat_map(|id| project.facts[*id].packages.iter().map(String::as_str))
            .collect();
        let text_has = |word: &str| {
            sources
                .iter()
                .any(|id| project.files[*id].source.contains(word))
        };
        let needs = Needs {
            forms: project
                .routes
                .iter()
                .any(|r| r.form && kept(&project.modules.paths, &stubbed, r, &sources)),
            email: route.email || text_has("EmailStr"),
            templates: text_has("Jinja2Templates"),
        };
        let declared = crate::pypi::declared(root, &crate::pypi::folders_above(&entry));
        let found = packages(imports.iter().copied(), &declared, &needs);
        let imported: BTreeSet<String> = imports
            .iter()
            .filter_map(|i| super::packages::package_of(i, &declared))
            .collect();

        let mut reads: BTreeMap<String, EnvRead> = BTreeMap::new();
        for id in &sources {
            for (name, read) in &project.facts[*id].env {
                let entry = reads.entry(name.clone()).or_insert_with(|| read.clone());
                entry.required |= read.required;
                entry.default = entry.default.take().or_else(|| read.default.clone());
            }
        }
        let usage = Usage {
            imported: &imported,
            installed: &found.install,
            strings: &strings,
            asynchronous: text_has("create_async_engine"),
        };
        let env_names: BTreeSet<&str> = reads.keys().map(String::as_str).collect();
        let services = if project.config.services.is_empty() {
            let mut services = env::services(&usage, &env_names);
            for service in &mut services {
                service.seed = seed_for(service.kind, &known);
            }
            services
        } else {
            project.config.services.clone()
        };
        let port = project.config.port.unwrap_or(PORT);
        let mut env = env::environment(&reads, port, &services, &usage);
        if !base.is_empty() {
            env.insert("PYTHONPATH".to_owned(), base.clone());
        }
        env.extend(project.config.env.clone());

        Ok(Self {
            entry,
            asgi,
            sources,
            assets,
            stubbed,
            placeholders,
            missing,
            total_files: all.len(),
            packages: found.install,
            not_installed: found.missing,
            services,
            env,
            declared,
        })
    }

    pub fn files(&self, project: &Project) -> Vec<String> {
        let mut files: BTreeSet<String> = self
            .sources
            .iter()
            .map(|id| project.modules.paths[*id].clone())
            .collect();
        files.extend(self.assets.iter().cloned());
        files.into_iter().collect()
    }
}

/// Whether a route of an app that is served is registered by code that is kept.
fn kept(
    paths: &[String],
    stubbed: &BTreeSet<usize>,
    route: &Route,
    sources: &BTreeSet<usize>,
) -> bool {
    let file = paths.iter().position(|p| *p == route.endpoint.file);
    file.is_some_and(|f| sources.contains(&f) && !stubbed.contains(&f))
}
