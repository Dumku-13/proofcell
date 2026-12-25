//! Which files, packages, variables and databases one endpoint needs.

use crate::analysis::Analysis;
use crate::npm;
use crate::routes::Route;
use anyhow::{Context, Result};
use pc_core::{ServiceKind, ServiceSpec};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

/// Libraries that load a database driver by name, so nothing imports it.
pub(crate) const LOADS_DRIVERS: [&str; 5] = [
    "sequelize",
    "knex",
    "typeorm",
    "@mikro-orm/core",
    "drizzle-orm",
];
const DRIVERS: [&str; 9] = [
    "pg",
    "pg-hstore",
    "postgres",
    "mysql",
    "mysql2",
    "mariadb",
    "sqlite3",
    "better-sqlite3",
    "mongodb",
];
const SEED_FILES: [&str; 8] = [
    "db/init.sql",
    "init.sql",
    "seed.sql",
    "db/seed.sql",
    "sql/init.sql",
    "schema.sql",
    "db/schema.sql",
    "sql/schema.sql",
];
/// Folders that are served or rendered whole.
const ASSET_DIRS: [&str; 5] = ["public", "static", "views", "templates", "assets"];
const MAX_ASSET_BYTES: u64 = 5 * 1024 * 1024;

pub(crate) struct Selection {
    pub entry: String,
    /// Source files copied as they are.
    pub sources: BTreeSet<String>,
    /// Non-source files copied: imported JSON, views, static files.
    pub assets: BTreeSet<String>,
    pub stubbed: BTreeSet<String>,
    /// Asked for in `proofcell.json` and not in the project: created empty.
    pub placeholders: Vec<String>,
    /// Read by the code under a fixed name, and neither in the project nor written by it.
    pub missing: BTreeSet<String>,
    pub total_files: usize,
    /// Packages to install.
    pub packages: BTreeSet<String>,
    /// Imported but not declared anywhere, so they cannot be installed.
    pub undeclared: BTreeSet<String>,
    /// Declared, but from somewhere it is not safe to install from, with the reason.
    pub refused: BTreeMap<String, &'static str>,
    pub services: Vec<ServiceSpec>,
}

/// Never copied into a sandbox, whatever refers to them.
pub fn is_secret(path: &str) -> bool {
    let path = path.to_lowercase();
    if path
        .split('/')
        .any(|p| matches!(p, ".ssh" | ".aws" | ".gnupg"))
    {
        return true;
    }
    let name = path.rsplit('/').next().unwrap_or(&path);
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let squashed: String = name.chars().filter(|c| !matches!(c, '-' | '_')).collect();
    let is_data = matches!(
        extension,
        "json" | "yaml" | "yml" | "toml" | "ini" | "txt" | "conf" | "properties" | ""
    );
    name.starts_with(".env")
        || extension == "env"
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.starts_with("id_ecdsa")
        || matches!(
            name,
            ".npmrc" | ".netrc" | ".git-credentials" | ".htpasswd" | "kubeconfig"
        )
        || (is_data
            && (matches!(stem, "secret" | "secrets")
                || [
                    "credential",
                    "serviceaccount",
                    "adminsdk",
                    "clientsecret",
                    "privatekey",
                ]
                .iter()
                .any(|w| squashed.contains(w))))
        || matches!(
            extension,
            "pem" | "key" | "p12" | "pfx" | "keystore" | "jks" | "p8" | "ppk" | "asc" | "gpg"
        )
}

/// A key file under an innocent name.
pub(crate) fn holds_a_private_key(root: &Path, path: &str) -> bool {
    std::fs::read(root.join(path)).is_ok_and(|bytes| {
        let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        has(b"PRIVATE KEY-----") || has(b"\"private_key\"")
    })
}

/// Which files were found to hold a private key, so that choosing the files of the next
/// endpoint does not read them all again. A file whose size or time changed is read again.
#[derive(Default)]
pub(crate) struct KeyCheck(Mutex<HashMap<String, (Stamp, bool)>>);

type Stamp = (u64, SystemTime);

impl KeyCheck {
    pub(crate) fn holds(&self, root: &Path, path: &str) -> bool {
        let found = std::fs::metadata(root.join(path));
        let stamp: Option<Stamp> = found.ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
        // Not held while the file is read, so that several can be read at once.
        let known = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(stamp) = stamp
            && let Some(&(seen, holds)) = known().get(path)
            && seen == stamp
        {
            return holds;
        }
        let holds = holds_a_private_key(root, path);
        if let Some(stamp) = stamp {
            known().insert(path.to_owned(), (stamp, holds));
        }
        holds
    }
}

/// Every folder, or run of folders, in `dirs`: `a`, `b` and `a/b` of `a/b`.
fn runs(dirs: &str) -> impl Iterator<Item = &str> {
    let breaks = || dirs.match_indices('/').map(|(at, _)| at);
    std::iter::once(0)
        .chain(breaks().map(|at| at + 1))
        .flat_map(move |from| {
            let ends = breaks().chain(std::iter::once(dirs.len()));
            ends.filter(move |to| *to > from)
                .map(move |to| &dirs[from..to])
        })
}

fn all_files(root: &Path) -> Vec<(String, u64)> {
    let mut walker = pc_js::SKIP_DIRS.to_vec();
    // `vendor`, `build` and friends may hold views; only these are never wanted.
    walker.retain(|d| matches!(*d, "node_modules" | ".git" | "coverage"));
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            // `file_type` does not follow links, so nothing outside the project gets in.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| walker.contains(&n))
                {
                    stack.push(entry.path());
                }
            } else if kind.is_file()
                && let Some(rel) = pc_js::relative(root, &entry.path())
            {
                let size = entry.metadata().map_or(0, |m| m.len());
                files.push((rel, size));
            }
        }
    }
    files.sort();
    files
}

impl Selection {
    pub fn new(root: &Path, analysis: &Analysis, route: &Route, keys: &KeyCheck) -> Result<Self> {
        let entry = analysis
            .config
            .entry
            .clone()
            .context("cannot find the app's entry file; set \"entry\" in proofcell.json")?;
        let entry = choose_entry(analysis, route, entry)?;
        let files = all_files(root);
        let known: BTreeSet<&str> = files.iter().map(|(p, _)| p.as_str()).collect();

        let mut candidates: BTreeSet<&str> = analysis
            .router_modules
            .keys()
            .filter(|id| !route.chain_files.contains(id))
            .map(|id| analysis.paths[*id].as_str())
            .filter(|p| *p != entry)
            .collect();
        let roots: Vec<&str> = std::iter::once(entry.as_str())
            .chain(
                route
                    .chain_files
                    .iter()
                    .map(|id| analysis.paths[*id].as_str()),
            )
            .collect();

        let (mut reached, mut stubbed) = closure(analysis, &roots, &candidates);
        // A router that needed code imports for more than mounting must stay real.
        loop {
            let needed: Vec<&str> = stubbed
                .iter()
                .filter(|target| {
                    let Some(id) = analysis.id_of(target) else {
                        return true;
                    };
                    let mounters = &analysis.router_modules[&id];
                    reached.iter().any(|from| {
                        analysis.id_of(from).is_some_and(|f| {
                            !mounters.contains(&f) && analysis.facts[f].files.contains(*target)
                        })
                    })
                })
                .map(String::as_str)
                .collect();
            if needed.is_empty() {
                break;
            }
            for path in needed {
                candidates.remove(path);
            }
            (reached, stubbed) = closure(analysis, &roots, &candidates);
        }

        let facts_of = |path: &String| analysis.id_of(path).map(|id| &analysis.facts[id]);
        let opaque = reached
            .iter()
            .filter_map(facts_of)
            .any(|f| f.dynamic_require || f.aliased_import);
        if opaque {
            // We cannot tell what gets loaded, so ship all of the source.
            reached.extend(analysis.paths.iter().cloned());
            stubbed.clear();
        }

        let mut sources = BTreeSet::new();
        let mut assets = BTreeSet::new();
        for path in &reached {
            if analysis.id_of(path).is_some() && !is_secret(path) {
                sources.insert(path.clone());
            } else if known.contains(path.as_str()) && !is_secret(path) {
                assets.insert(path.clone());
            }
        }
        let strings: BTreeSet<&str> = reached
            .iter()
            .filter_map(facts_of)
            .flat_map(|f| f.strings.iter().map(String::as_str))
            .collect();
        add_assets(&files, &strings, &mut sources, &mut assets);
        let libraries = reached.iter().filter_map(facts_of);
        if libraries.flat_map(|f| &f.packages).any(|p| p == "config") {
            add_config_folder(&files, &analysis.config.env, &mut assets);
        }
        // `tsx` reads these to follow the same aliases the analyzer did.
        if sources.iter().any(|p| {
            [".ts", ".tsx", ".mts", ".cts"]
                .iter()
                .any(|e| p.ends_with(e))
        }) {
            let configs = analysis.aliases.files.iter();
            assets.extend(
                configs
                    .filter(|p| known.contains(p.as_str()) && !is_secret(p))
                    .cloned(),
            );
        }
        // A listed file that the project does have is copied, never replaced.
        let mut placeholders = Vec::new();
        for path in &analysis.config.placeholders {
            if known.contains(path.as_str()) {
                if !sources.contains(path) && !stubbed.contains(path) {
                    assets.insert(path.clone());
                }
            } else if !root.join(path).exists() {
                placeholders.push(path.clone());
            }
        }
        let facts = || sources.iter().filter_map(facts_of);
        let written: BTreeSet<&String> = facts().flat_map(|f| &f.writes).collect();
        let missing = facts()
            .flat_map(|f| &f.reads)
            .filter(|p| !known.contains(p.as_str()) && !written.contains(p))
            .filter(|p| !placeholders.contains(p) && !root.join(p).exists())
            // Secrets and what describes the project are neither named nor made up.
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

        let (mut packages, undeclared) =
            packages(analysis, &reached, &strings, !stubbed.is_empty(), opaque);
        // A config that `extends` a package cannot be read without it.
        let declared = |name: &&String| {
            analysis.package.dependencies.contains_key(*name)
                || analysis.package.dev_dependencies.contains_key(*name)
        };
        packages.extend(analysis.aliases.packages.iter().filter(declared).cloned());
        let services = if analysis.config.services.is_empty() {
            detect_services(analysis, &sources, &packages, &known)
        } else {
            analysis.config.services.clone()
        };
        // A program that reads its own manifest may check that all it lists is there.
        if assets.contains("package.json") {
            let listed = analysis.package.dependencies.keys();
            packages.extend(listed.filter(|p| !p.starts_with("@types/")).cloned());
        }
        let refused = npm::refused_packages(root, &packages).map_err(anyhow::Error::msg)?;

        packages.retain(|p| !refused.contains_key(p));

        Ok(Self {
            entry,
            sources,
            assets,
            stubbed,
            placeholders,
            missing,
            total_files: files.len(),
            packages,
            undeclared,
            refused,
            services,
        })
    }
}

/// The configured or detected entry, unless it never loads the app that serves this route.
fn choose_entry(analysis: &Analysis, route: &Route, entry: String) -> Result<String> {
    let app = analysis.paths[route.app_file].as_str();
    let (reached, _) = closure(analysis, &[entry.as_str()], &BTreeSet::new());
    Ok(if reached.contains(app) {
        entry
    } else {
        app.to_owned()
    })
}

/// Follows imports from `roots`, stopping at modules that will be stubbed.
fn closure(
    analysis: &Analysis,
    roots: &[&str],
    stubs: &BTreeSet<&str>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut reached = BTreeSet::new();
    let mut stubbed = BTreeSet::new();
    let mut queue: Vec<String> = roots.iter().map(|r| (*r).to_owned()).collect();
    while let Some(path) = queue.pop() {
        if stubs.contains(path.as_str()) {
            stubbed.insert(path);
            continue;
        }
        if !reached.insert(path.clone()) {
            continue;
        }
        if let Some(id) = analysis.id_of(&path) {
            queue.extend(analysis.facts[id].files.iter().cloned());
        }
    }
    (reached, stubbed)
}

/// What among the strings written in code could name a file or folder of the project.
pub(crate) fn asset_names<'a>(strings: impl IntoIterator<Item = &'a str>) -> BTreeSet<&'a str> {
    let mut views = false;
    let mut names: BTreeSet<&str> = strings
        .into_iter()
        .inspect(|s| views |= *s == "view engine")
        .filter(|s| s.len() <= 100 && !s.contains([' ', '\n', ':', '?', '*', '<']))
        .map(|s| {
            s.trim_start_matches("./")
                .trim_start_matches("../")
                .trim_matches('/')
        })
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .collect();
    // Express looks in `views/` without being told.
    if views {
        names.insert("views");
    }
    names
}

/// Whether one of `names` is the file at `path`, or a folder it is in.
pub(crate) fn names_file(names: &BTreeSet<&str>, path: &str) -> bool {
    let (dirs, name) = path.rsplit_once('/').unwrap_or(("", path));
    // Looked up from the file's side: there are far more names than parts of a path.
    runs(dirs).any(|run| names.contains(run))
        || names.contains(name)
        || names.contains(path)
        // `new URL('../config/x.json', ...)` names a file by the end of its path.
        || path.match_indices('/').any(|(at, _)| {
            let end = &path[at + 1..];
            end.contains('/') && names.contains(end)
        })
}

/// As [`names_file`], but a folder only by a name that starts where the project does. A
/// word such as `app` in `'/app'` is weak evidence for `frontend/src/app`.
pub(crate) fn names_from_root(names: &BTreeSet<&str>, path: &str) -> bool {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    names.contains(name)
        || names.contains(path)
        || path.match_indices('/').any(|(at, _)| {
            let end = &path[at + 1..];
            names.contains(&path[..at]) || (end.contains('/') && names.contains(end))
        })
}

/// Adds the files that included code names by folder or by file name.
fn add_assets(
    files: &[(String, u64)],
    strings: &BTreeSet<&str>,
    sources: &mut BTreeSet<String>,
    assets: &mut BTreeSet<String>,
) {
    let names = asset_names(strings.iter().copied());
    for (path, size) in files {
        if *size > MAX_ASSET_BYTES || is_secret(path) || sources.contains(path) {
            continue;
        }
        let (dirs, name) = path.rsplit_once('/').unwrap_or(("", path));
        if matches!(
            name,
            "package.json"
                | "package-lock.json"
                | "yarn.lock"
                | "pnpm-lock.yaml"
                | "proofcell.json"
                | "Dockerfile"
        ) {
            continue;
        }
        let inside = |dir: &str| format!("/{dirs}/").contains(&format!("/{dir}/"));
        if !names_file(&names, path) {
            continue;
        }
        let is_code = [".js", ".cjs", ".mjs", ".jsx", ".ts", ".cts", ".mts", ".tsx"]
            .iter()
            .any(|e| name.ends_with(e));
        if !is_code {
            assets.insert(path.clone());
        } else if ASSET_DIRS.iter().any(|d| inside(d)) {
            sources.insert(path.clone());
        } else if inside("dist") || inside("build") {
            // Built output that is named: served or checked for, not read as source.
            assets.insert(path.clone());
        }
    }
}

/// What the `config` package reads in this sandbox: the defaults, the names of variables, and
/// the one environment the app runs as. Other environments' files stay out, as they are
/// where real passwords are usually written.
fn add_config_folder<'a>(
    files: &[(String, u64)],
    env: impl IntoIterator<Item = (&'a String, &'a String)>,
    assets: &mut BTreeSet<String>,
) {
    let formats = [
        "json", "json5", "yml", "yaml", "toml", "js", "cjs", "mjs", "ts",
    ];
    let env: BTreeMap<&str, &str> = env
        .into_iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let running = env.get("NODE_CONFIG_ENV").or_else(|| env.get("NODE_ENV"));
    let mut loaded: BTreeSet<&str> = running.unwrap_or(&"development").split(',').collect();
    loaded.extend(["default", "custom-environment-variables"]);
    for (path, size) in files {
        let Some((stem, extension)) = path
            .strip_prefix("config/")
            .and_then(|name| name.rsplit_once('.'))
        else {
            continue;
        };
        if *size <= MAX_ASSET_BYTES
            && loaded.contains(stem)
            && formats.contains(&extension)
            && !is_secret(path)
        {
            assets.insert(path.clone());
        }
    }
}

fn packages(
    analysis: &Analysis,
    reached: &BTreeSet<String>,
    strings: &BTreeSet<&str>,
    needs_express: bool,
    everything: bool,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let package = &analysis.package;
    let declared = |name: &str| {
        package.dependencies.contains_key(name) || package.dev_dependencies.contains_key(name)
    };
    let mut wanted: BTreeSet<String> = reached
        .iter()
        .filter_map(|p| analysis.id_of(p))
        .flat_map(|id| analysis.facts[id].packages.iter().cloned())
        .collect();
    if needs_express {
        wanted.insert("express".to_owned());
    }
    // Named in a string: view engines, log transports, dialect modules.
    wanted.extend(
        package
            .dependencies
            .keys()
            .filter(|d| strings.contains(d.as_str()))
            .cloned(),
    );
    if LOADS_DRIVERS.iter().any(|l| wanted.contains(*l)) {
        wanted.extend(
            DRIVERS
                .iter()
                .filter(|d| declared(d))
                .map(|d| (*d).to_owned()),
        );
    }
    if wanted.contains("@prisma/client") && declared("prisma") {
        wanted.insert("prisma".to_owned());
    }
    if everything {
        wanted.extend(package.dependencies.keys().cloned());
    }
    wanted.retain(|p| !p.starts_with("@types/"));
    wanted.into_iter().partition(|p| declared(p))
}

fn detect_services(
    analysis: &Analysis,
    sources: &BTreeSet<String>,
    packages: &BTreeSet<String>,
    known: &BTreeSet<&str>,
) -> Vec<ServiceSpec> {
    let has = |names: &[&str]| names.iter().any(|n| packages.contains(*n));
    let facts: Vec<_> = sources
        .iter()
        .filter_map(|p| analysis.id_of(p))
        .map(|id| &analysis.facts[id])
        .collect();
    let says = |word: &str| facts.iter().any(|f| f.strings.contains(word));
    let generic = has(&LOADS_DRIVERS) || has(&["@prisma/client"]);
    let prisma = prisma_provider(analysis, known);

    let mut kinds = Vec::new();
    if has(&["pg", "pg-promise", "postgres"])
        || (generic && (says("postgres") || says("postgresql") || says("pg")))
        || prisma.as_deref() == Some("postgresql")
    {
        kinds.push(ServiceKind::Postgres);
    }
    if has(&["mysql", "mysql2", "mariadb"])
        || (generic && (says("mysql") || says("mariadb")))
        || prisma.as_deref() == Some("mysql")
    {
        kinds.push(ServiceKind::Mysql);
    }
    if has(&["mongodb", "mongoose"]) || prisma.as_deref() == Some("mongodb") {
        kinds.push(ServiceKind::Mongo);
    }
    if has(&["redis", "ioredis", "bull", "bullmq", "connect-redis"]) {
        kinds.push(ServiceKind::Redis);
    }

    let env: BTreeSet<&str> = facts
        .iter()
        .flat_map(|f| f.env.keys().map(String::as_str))
        .collect();
    kinds
        .into_iter()
        .map(|kind| ServiceSpec {
            kind,
            env: url_variable(kind, &env),
            seed: seed_for(kind, known),
        })
        .collect()
}

fn prisma_provider(analysis: &Analysis, known: &BTreeSet<&str>) -> Option<String> {
    if !analysis.package.dependencies.contains_key("@prisma/client") {
        return None;
    }
    let env_default = known.contains("prisma/schema.prisma");
    env_default.then(|| "postgresql".to_owned())
}

/// The variable the code reads its connection URL from, or the usual name.
pub(crate) fn url_variable(kind: ServiceKind, env: &BTreeSet<&str>) -> String {
    let (words, fallback): (&[&str], &str) = match kind {
        ServiceKind::Postgres => (&["POSTGRES", "PG", "DATABASE", "DB"], "DATABASE_URL"),
        ServiceKind::Mysql => (&["MYSQL", "MARIADB", "DATABASE", "DB"], "MYSQL_URL"),
        ServiceKind::Mongo => (&["MONGO", "DATABASE", "DB"], "MONGO_URL"),
        ServiceKind::Redis => (&["REDIS"], "REDIS_URL"),
    };
    words
        .iter()
        .find_map(|word| {
            env.iter().find(|name| {
                let name = name.to_uppercase();
                name.contains(word)
                    && ["URL", "URI", "DSN", "CONNECTION"]
                        .iter()
                        .any(|s| name.contains(s))
            })
        })
        .map_or_else(|| fallback.to_owned(), |n| (*n).to_owned())
}

pub(crate) fn seed_for(kind: ServiceKind, known: &BTreeSet<&str>) -> Option<String> {
    let names: &[&str] = match kind {
        ServiceKind::Postgres | ServiceKind::Mysql => &SEED_FILES,
        ServiceKind::Mongo => &["mongo-init.js", "db/mongo-init.js", "db/seed.mongo.js"],
        ServiceKind::Redis => &[],
    };
    names
        .iter()
        .find(|n| known.contains(*n))
        .map(|n| (*n).to_owned())
}

/// Values for every variable the included code reads. All of them are made up.
pub(crate) fn fake_env(analysis: &Analysis, selection: &Selection) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let read = selection
        .sources
        .iter()
        .filter_map(|p| analysis.id_of(p))
        .flat_map(|id| analysis.facts[id].env.keys());
    let port = analysis.config.port.unwrap_or(3000);
    for name in read.filter(|name| !from_system(name)) {
        env.insert(name.clone(), fake_value(name, port, &selection.services));
    }
    env.insert("PORT".to_owned(), port.to_string());
    for service in &selection.services {
        if !service.env.is_empty() {
            env.insert(service.env.clone(), service_url(service.kind).to_owned());
        }
    }
    env.extend(analysis.config.env.clone());
    env
}

/// Variables that the system or Node sets. A made-up value in one of them can stop an app
/// that would otherwise run, so they are left as the sandbox has them, mostly unset, unless
/// proofcell.json gives them.
pub(crate) fn from_system(name: &str) -> bool {
    const SYSTEM: [&str; 39] = [
        // The shell and the account.
        "HOME",
        "PATH",
        "PWD",
        "OLDPWD",
        "USER",
        "LOGNAME",
        "SHELL",
        "HOSTNAME",
        "OSTYPE",
        "TERM",
        "TZ",
        "COLUMNS",
        "LINES",
        "NO_COLOR",
        "FORCE_COLOR",
        // Temporary folders and the language.
        "TMPDIR",
        "TMP",
        "TEMP",
        "LANG",
        "LANGUAGE",
        // Node and what runs it.
        "NODE_OPTIONS",
        "NODE_PATH",
        "NODE_DEBUG",
        "NODE_EXTRA_CA_CERTS",
        "UV_THREADPOOL_SIZE",
        "CI",
        // A made-up proxy would catch the app's own calls.
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        // Windows only, so never there in the sandbox.
        "USERPROFILE",
        "USERNAME",
        "APPDATA",
        "LOCALAPPDATA",
        "COMPUTERNAME",
        "COMSPEC",
        "SYSTEMROOT",
        "WINDIR",
        "PROGRAMFILES",
        "OS",
    ];
    let upper = name.to_ascii_uppercase();
    // Windows and proxy variables are written in either case; the rest only as here.
    let either_case = upper.ends_with("_PROXY")
        || matches!(
            upper.as_str(),
            "COMSPEC" | "SYSTEMROOT" | "WINDIR" | "PROGRAMFILES"
        );
    let written = if either_case { upper.as_str() } else { name };
    SYSTEM.contains(&written) || ["LC_", "npm_", "XDG_"].iter().any(|p| name.starts_with(p))
}

// The sandbox creates its databases with exactly these hosts and credentials.
pub(crate) fn service_url(kind: ServiceKind) -> &'static str {
    match kind {
        ServiceKind::Postgres => "postgres://proofcell:proofcell-fake@postgres:5432/app",
        ServiceKind::Mysql => "mysql://proofcell:proofcell-fake@mysql:3306/app",
        ServiceKind::Mongo => "mongodb://proofcell:proofcell-fake@mongo:27017/app?authSource=admin",
        ServiceKind::Redis => "redis://redis:6379",
    }
}

pub(crate) fn fake_value(name: &str, port: u16, services: &[ServiceSpec]) -> String {
    let upper = name.to_uppercase();
    let has = |words: &[&str]| words.iter().any(|w| upper.contains(w));
    let wants = |kind| services.iter().find(|s| s.kind == kind).map(|s| s.kind);
    let database = if has(&["REDIS"]) {
        wants(ServiceKind::Redis)
    } else if has(&["MONGO"]) {
        wants(ServiceKind::Mongo)
    } else if has(&["MYSQL", "MARIADB"]) {
        wants(ServiceKind::Mysql)
    } else if has(&["POSTGRES", "PG", "DB_", "DATABASE"]) || upper.ends_with("DB") {
        wants(ServiceKind::Postgres)
            .or_else(|| wants(ServiceKind::Mysql))
            .or_else(|| wants(ServiceKind::Mongo))
    } else {
        None
    };
    if let Some(kind) = database {
        let (host, port) = match kind {
            ServiceKind::Postgres => ("postgres", "5432"),
            ServiceKind::Mysql => ("mysql", "3306"),
            ServiceKind::Mongo => ("mongo", "27017"),
            ServiceKind::Redis => ("redis", "6379"),
        };
        if has(&["URL", "URI", "DSN", "CONNECTION"]) {
            return service_url(kind).to_owned();
        }
        if has(&["HOST", "SERVER"]) {
            return host.to_owned();
        }
        if has(&["PORT"]) {
            return port.to_owned();
        }
        if has(&["PASS", "PWD"]) {
            return "proofcell-fake".to_owned();
        }
        if has(&["USER"]) {
            return "proofcell".to_owned();
        }
        return "app".to_owned();
    }
    if upper == "PORT" {
        port.to_string()
    } else if upper == "NODE_ENV" {
        "development".to_owned()
    } else if upper == "HOST" {
        "0.0.0.0".to_owned()
    } else if has(&["SECRET", "KEY", "TOKEN", "PASSWORD", "SALT"]) {
        format!(
            "pc-fake-{}-0123456789abcdef0123456789abcdef",
            name.to_lowercase()
        )
    } else if has(&["URL", "URI", "ENDPOINT"]) {
        // Clients reject a wrong scheme before they ever try to connect.
        let scheme = if has(&["AMQP", "RABBIT"]) {
            "amqp"
        } else if has(&["SMTP", "MAIL_URL"]) {
            "smtp"
        } else if has(&["NATS"]) {
            "nats"
        } else if has(&["MQTT"]) {
            "mqtt"
        } else {
            "http"
        };
        // Reserved name that never resolves: there is no internet in the sandbox anyway.
        format!("{scheme}://external.invalid")
    } else if has(&["PORT", "TIMEOUT", "LIMIT", "MAX", "TTL", "SIZE", "ROUNDS"]) {
        "10".to_owned()
    } else {
        "pc-fake-value".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn a_folder_name_matches_any_run_of_folders_and_nothing_else() {
        let found: Vec<&str> = runs("a/bb/c").collect();
        assert_eq!(found, ["a", "a/bb", "a/bb/c", "bb", "bb/c", "c"]);
        assert_eq!(runs("views").collect::<Vec<_>>(), ["views"]);
        // A file at the top of the project is in no folder.
        assert_eq!(runs("").count(), 0);
    }
}
