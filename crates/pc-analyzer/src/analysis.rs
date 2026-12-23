//! One pass over a project: parse, interpret, list routes, gather facts.

use crate::aliases::Aliases;
use crate::config::{self, PackageJson};
use crate::deps::{self, Facts};
use crate::interp::{FileId, Interp, Layer, ObjId, Object, Value};
use crate::routes::{self, Route};
use anyhow::{Context, Result};
use pc_core::ProjectConfig;
use pc_js::SourceFile;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

pub(crate) struct Analysis {
    pub config: ProjectConfig,
    pub package: PackageJson,
    /// Project source paths, indexed by `FileId`.
    pub paths: Vec<String>,
    /// The parsed files, indexed like `paths`.
    pub files: Vec<SourceFile>,
    pub facts: Vec<Facts>,
    /// Files that register routes or middleware.
    pub registrars: BTreeSet<FileId>,
    pub routes: Vec<Route>,
    /// Modules that only export one router, with the files that mount it.
    pub router_modules: BTreeMap<FileId, BTreeSet<FileId>>,
    pub aliases: Aliases,
}

fn is_test_file(path: &str) -> bool {
    let mut parts = path.split('/').rev();
    let name = parts.next().unwrap_or_default();
    name.contains(".test.")
        || name.contains(".spec.")
        || parts.any(|d| matches!(d, "__tests__" | "test" | "tests" | "spec" | "e2e"))
}

impl Analysis {
    pub fn load(root: &Path) -> Result<Self> {
        anyhow::ensure!(root.is_dir(), "{} is not a folder", root.display());
        let config = config::load_config(root)?;
        let package = config::package_json(root)?;

        let paths = pc_js::source_files(root);
        let files: Vec<SourceFile> = pc_js::parse_files(root, &paths)
            .into_iter()
            .zip(paths)
            .filter_map(|(parsed, path)| match parsed {
                Ok(file) => Some(file),
                Err(e) => {
                    tracing::warn!("skipped {path}: {e:#}");
                    None
                }
            })
            .collect();

        let aliases = Aliases::load(root);
        let mut interp = Interp::new(root, &files, &aliases);
        if let Some(entry) = config.entry.as_deref()
            && let Some(id) = interp.ids.get(entry).copied()
        {
            interp.run_module(id);
        }
        // Then whatever the entry never reaches, so their routers are still known.
        for (id, file) in files.iter().enumerate() {
            if !is_test_file(&file.path) {
                interp.run_module(id);
            }
        }
        interp.run_uncalled_factories();

        let routes = routes::flatten(&interp);
        let router_modules = router_modules(&mut interp, files.len());
        let registrars = registrars(&interp);
        drop(interp);
        let facts = pc_js::on_threads(&files, |f| deps::facts(root, f, &aliases));
        let paths = files.iter().map(|f| f.path.clone()).collect();
        Ok(Self {
            config,
            package,
            paths,
            files,
            facts,
            registrars,
            routes,
            router_modules,
            aliases,
        })
    }

    pub fn id_of(&self, path: &str) -> Option<FileId> {
        self.paths.iter().position(|p| p == path)
    }

    pub fn route(&self, endpoint_id: &str) -> Result<&Route> {
        self.routes
            .iter()
            .find(|r| r.endpoint.id == endpoint_id)
            .with_context(|| format!("no endpoint {endpoint_id:?} in this project"))
    }
}

fn registrars(interp: &Interp<'_>) -> BTreeSet<FileId> {
    let mut found = BTreeSet::new();
    for object in &interp.objects {
        if let Object::Router(router) = object {
            found.extend(router.layers.iter().map(|layer| match layer {
                Layer::Use { file, .. } | Layer::Route { file, .. } => *file,
            }));
        }
    }
    found
}

/// Modules whose whole export is a mounted router: these can be replaced by an empty one.
fn router_modules(
    interp: &mut Interp<'_>,
    file_count: usize,
) -> BTreeMap<FileId, BTreeSet<FileId>> {
    let mut found = BTreeMap::new();
    // Which files mount each router, gathered once.
    let mut mounted_by: HashMap<ObjId, BTreeSet<FileId>> = HashMap::new();
    for file in 0..file_count {
        interp.exports_of(file);
    }
    for object in &interp.objects {
        let Object::Router(parent) = object else {
            continue;
        };
        for layer in &parent.layers {
            let Layer::Use { items, file, .. } = layer else {
                continue;
            };
            for item in items {
                if let Value::Obj(child) = item.value {
                    mounted_by.entry(child).or_default().insert(*file);
                }
            }
        }
    }
    for file in 0..file_count {
        let exports = interp.exports_of(file);
        let router: Option<ObjId> = match exports {
            Value::Obj(id) => match &interp.objects[id] {
                Object::Router(_) => Some(id),
                Object::Plain(map) if map.len() == 1 => match map.get("default") {
                    Some(Value::Obj(id)) => Some(*id),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        let Some(router) = router else { continue };
        let Object::Router(r) = &interp.objects[router] else {
            continue;
        };
        if r.is_app || !r.mounted || r.file != file {
            continue;
        }
        found.insert(file, mounted_by.get(&router).cloned().unwrap_or_default());
    }
    found
}
