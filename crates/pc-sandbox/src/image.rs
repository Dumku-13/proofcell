//! The app image. Dependencies are installed here, with network access, from an
//! in-memory build context: no folder of the host is ever mounted.
//!
//! What gets installed is an image of its own, which holds no file of the project and is
//! named after its content. The app image is built on it. So the install is done once for
//! the same packages, also after the project is deleted or synced, or for another project.

use crate::docker::{
    DEPS_LABEL, INSTANCE_LABEL, LABEL, LAYER_LABEL, NODE_IMAGE, PROJECT_LABEL, PYTHON_IMAGE,
    SWEEP_LABEL,
};
use crate::python;
use anyhow::{Context, Result, bail, ensure};
use bollard::Docker;
use bollard::errors::Error as DockerError;
use bollard::query_parameters::{
    BuildImageOptionsBuilder, InspectImageOptions, ListImagesOptionsBuilder,
    RemoveImageOptionsBuilder, TagImageOptionsBuilder,
};
use bytes::Bytes;
use futures_util::StreamExt;
use pc_analyzer::npm;
use pc_core::{BuildPlan, EventSink, Guard, GuardError, Stack};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};

const TSX_VERSION: &str = "4.23.16";
/// The files of each stand-in named in `pc_analyzer::STAND_INS`.
const STAND_IN_FILES: [(&str, &str, &str); 2] = [
    (
        "sqlite3",
        "index.js",
        include_str!("../assets/sqlite3/index.js"),
    ),
    (
        "sqlite3",
        "package.json",
        include_str!("../assets/sqlite3/package.json"),
    ),
];
/// Flags rather than `ENV`, so that nothing of the build is left in the app's environment.
/// The `allow` flags stop npm fetching anything but registry packages, also for
/// dependencies of dependencies, which the check of this project's files cannot see.
const NPM_INSTALL: &str = "npm install --ignore-scripts --no-audit --no-fund --no-update-notifier \
    --allow-git=none --allow-remote=none --allow-file=none --allow-directory=none";
/// An npm that does not know a flag above only warns about it and installs anyway. The
/// base image's tag moves and an old copy may be cached, so ask before installing.
const NPM_CAN_REFUSE: &str = "RUN known=$(npm config ls -l); for kind in git remote file directory; do \
    echo \"$known\" | grep -q \"^allow-$kind = \" || \
    { echo \"this npm cannot refuse $kind dependencies: update the node:24-slim image\"; exit 1; }; done";
pub(crate) const MAX_CONTEXT_BYTES: usize = 200 * 1024 * 1024;
const MAX_REFUSALS_LOGGED: usize = 30;
/// How many images of one project are kept, so that going back to an endpoint is quick.
const KEEP_IMAGES: usize = 5;
const DEPS_REPOSITORY: &str = "proofcell-deps";
/// Installed packages that no app image is built on are a cache for the next import. Kept
/// are the last ones used, up to this many and this much beyond the base image. Those an
/// app image is built on cost nothing extra and are not counted.
const CACHE: Cache = Cache {
    images: 4,
    bytes: 3 * 1024 * 1024 * 1024,
};

/// Which project of which installation an image belongs to.
#[derive(Clone, Copy)]
pub(crate) struct ImageOwner<'a> {
    pub instance: &'a str,
    pub project: &'a str,
}

/// What a build may use, and how large its result may be.
struct BuildLimits {
    memory: i64,
    /// The base image counts.
    image: i64,
}

const BUILD_LIMITS: BuildLimits = BuildLimits {
    memory: 1536 * 1024 * 1024,
    image: 2 * 1024 * 1024 * 1024,
};
/// Parts of `package.json` that change how modules load.
const KEPT_KEYS: [&str; 4] = ["name", "version", "type", "imports"];

/// One image to build.
pub(crate) struct Image {
    pub tar: Vec<u8>,
    pub tag: String,
}

#[derive(Clone, Copy)]
struct Cache {
    images: usize,
    bytes: i64,
}

pub(crate) struct Context_ {
    pub app: Image,
    /// What has to be installed, if anything; `app` is built on it.
    pub deps: Option<Image>,
    /// Needs the TypeScript loader.
    pub typescript: bool,
    /// Packages replaced by a stand-in.
    pub stand_ins: Vec<&'static str>,
    /// Packages whose install script is not run and which have no stand-in.
    pub scripted: Vec<String>,
    /// Files created empty.
    pub placeholders: Vec<String>,
    /// Python packages that may be left out if pypi.org has no wheel of them.
    pub optional: Vec<String>,
    /// Python packages that are not installed, each with why.
    pub missing: Vec<(String, String)>,
    /// Python packages that must have the version of the project's lockfile.
    pub locked: BTreeSet<String>,
    /// Where the installed versions are not those of the lockfile, and why.
    pub notes: Vec<String>,
}

/// Refuses anything but a relative path that stays where it is put.
pub(crate) fn plain(path: &str) -> Result<PathBuf> {
    let path_buf = PathBuf::from(path);
    ensure!(
        !path.is_empty()
            && path_buf
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
        "refusing to copy {path:?}: not a plain relative path"
    );
    Ok(path_buf)
}

/// A path from the plan that is safe to copy: relative and inside the project.
fn checked(path: &str) -> Result<PathBuf> {
    let path_buf = plain(path)?;
    // The analyzer's rule again, in case a plan did not come from it.
    ensure!(
        !pc_analyzer::is_secret(path),
        "refusing to copy {path:?}: it looks like a secret"
    );
    Ok(path_buf)
}

pub(crate) fn read_inside(root: &Path, canonical_root: &Path, path: &str) -> Result<Vec<u8>> {
    let relative = checked(path)?;
    let full = root
        .join(relative)
        .canonicalize()
        .with_context(|| format!("{path} is missing from the project"))?;
    ensure!(
        full.starts_with(canonical_root) && full.is_file(),
        "refusing to copy {path:?}: it leads outside the project"
    );
    // A link must not stand in for a secret file.
    if let Some(real) = pc_js::relative(canonical_root, &full) {
        checked(&real)?;
    }
    std::fs::read(full).with_context(|| format!("read {path}"))
}

fn is_typescript(path: &str) -> bool {
    [".ts", ".tsx", ".mts", ".cts", ".jsx"]
        .iter()
        .any(|e| path.ends_with(e))
}

/// An empty router in the module syntax the original file used.
fn stub_for(root: &Path, path: &str) -> Result<String> {
    let esm = if path.ends_with(".mjs") || path.ends_with(".mts") {
        true
    } else if path.ends_with(".cjs") || path.ends_with(".cts") {
        false
    } else {
        let file = pc_js::parse_file(root, path)?;
        let program = file.root();
        program
            .named_children(&mut program.walk())
            .any(|c| matches!(c.kind(), "import_statement" | "export_statement"))
    };
    Ok(if esm {
        "import express from \"express\";\nexport default express.Router();\n".to_owned()
    } else {
        "module.exports = require(\"express\").Router();\n".to_owned()
    })
}

/// `package.json` with only what this endpoint needs.
fn reduced_manifest(
    original: &serde_json::Value,
    packages: &[String],
    sink: &dyn EventSink,
) -> serde_json::Value {
    let mut manifest = serde_json::Map::new();
    for key in KEPT_KEYS {
        if let Some(value) = original.get(key) {
            manifest.insert(key.to_owned(), value.clone());
        }
    }
    let mut dependencies = serde_json::Map::new();
    for package in packages {
        match npm::declared(original, package) {
            Some(version) => {
                dependencies.insert(package.clone(), version.clone());
            }
            None => sink.log(
                "build",
                &format!("{package} is not declared in package.json, so it is not installed"),
            ),
        }
    }
    if let Some(overrides) = original.get("overrides") {
        let kept = dependencies.keys().map(String::as_str).collect();
        let mut refused = Vec::new();
        if let Some(clean) = npm::clean_overrides(overrides, &kept, &mut refused) {
            manifest.insert("overrides".to_owned(), clean);
        }
        for name in refused.iter().take(MAX_REFUSALS_LOGGED) {
            sink.log(
                "build",
                &format!(
                    "refused the override of {name}: it is not a version from the npm registry"
                ),
            );
        }
    }
    manifest.insert("private".to_owned(), true.into());
    manifest.insert("dependencies".to_owned(), dependencies.into());
    manifest.into()
}

/// The project's own `package.json`, for code that reads it: only what describes the
/// program. Anything else may run something, download something or hold a login.
fn own_manifest(
    original: &serde_json::Value,
    refused: &BTreeMap<String, &'static str>,
) -> serde_json::Value {
    const DESCRIBES: [&str; 14] = [
        "name",
        "version",
        "description",
        "keywords",
        "private",
        "license",
        "author",
        "type",
        "main",
        "exports",
        "imports",
        "engines",
        "os",
        "cpu",
    ];
    let mut manifest = serde_json::Map::new();
    for key in DESCRIBES {
        if let Some(value) = original.get(key) {
            manifest.insert(key.to_owned(), value.clone());
        }
    }
    for table in ["dependencies", "devDependencies", "optionalDependencies"] {
        let Some(listed) = original.get(table).and_then(|t| t.as_object()) else {
            continue;
        };
        // A spec can be an address with a password in it, installed or not.
        let kept = listed.iter().filter(|(name, spec)| {
            !refused.contains_key(*name)
                && spec
                    .as_str()
                    .is_some_and(|s| npm::refused_spec(s).is_none())
        });
        let kept = kept.map(|(name, spec)| (name.clone(), spec.clone()));
        manifest.insert(table.to_owned(), serde_json::Value::Object(kept.collect()));
    }
    serde_json::Value::Object(manifest)
}

/// The packages a lockfile installs for running the app, with whether each has an install
/// script.
fn locked_packages(lock: &[u8]) -> Vec<(String, bool)> {
    let lock: serde_json::Value = serde_json::from_slice(lock).unwrap_or_default();
    let packages = lock.get("packages").and_then(|p| p.as_object());
    packages
        .into_iter()
        .flatten()
        .filter(|(_, entry)| entry.get("dev") != Some(&true.into()))
        .filter_map(|(path, entry)| {
            let (_, name) = path.rsplit_once("node_modules/")?;
            let scripted = entry.get("hasInstallScript") == Some(&true.into());
            Some((name.to_owned(), scripted))
        })
        .collect()
}

/// What a native module says when the part its install script would have made is not there.
const NOT_BUILT: [&str; 5] = [
    "Could not locate the bindings file",
    "No native build was found",
    "ERR_DLOPEN_FAILED",
    ".node'",
    "MODULE_NOT_FOUND",
];

/// The package, among those whose install script was not run, that the app's output blames.
pub(crate) fn blocked_script<'a>(output: &str, scripted: &'a [String]) -> Option<&'a str> {
    if !NOT_BUILT.iter().any(|sign| output.contains(sign)) {
        return None;
    }
    scripted
        .iter()
        .find(|name| {
            output.contains(&format!("node_modules/{name}/"))
                || output.contains(&format!("Cannot find module '{name}'"))
        })
        .map(String::as_str)
}

/// Files that the app's output says it did not find, as it names them. Only what looks like
/// a file of the project: neither a module, a package nor a path elsewhere in the container.
/// The last one first, because what stops an app is at the end of its output.
pub(crate) fn missing_files(output: &str) -> Vec<String> {
    static COLOUR: LazyLock<Regex> = LazyLock::new(|| rx(r"\x1b\[[0-9;]*m"));
    static SAID: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        vec![
            rx(
                r"ENOENT: no such file or directory, (?:open|access|l?stat|copyfile|realpath) '(?:/app/|\./)?([^/'][^']*)'",
            ),
            rx(
                r"FileNotFoundError: \[Errno 2\] No such file or directory: '(?:/app/|\./)?([^/'][^']*)'",
            ),
            rx(
                r"(?i)\bfile:? ['\x22`]?([\w@./-]+\.\w+)['\x22`]? (?:is missing|is not present|was not found|not found|does not exist)",
            ),
        ]
    });
    let output = COLOUR.replace_all(output, "");
    let mut named: Vec<(usize, String)> = Vec::new();
    for said in SAID.iter() {
        for captures in said.captures_iter(&output) {
            let at = captures.get(0).map_or(0, |m| m.start());
            named.push((at, captures[1].trim_start_matches("/app/").to_owned()));
        }
    }
    named.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut found = Vec::new();
    for (_, file) in named {
        let ours = checked(&file).is_ok() && !file.split('/').any(|p| p == "node_modules");
        if ours && !found.contains(&file) {
            found.push(file);
        }
    }
    found
}

fn rx(pattern: &str) -> Regex {
    // Constant patterns, all built by the tests.
    #[allow(clippy::unwrap_used)]
    Regex::new(pattern).unwrap()
}

/// Packages that would need an install script, which we do not run.
fn warn_about_scripts(lock: &[u8], packages: &[String], sink: &dyn EventSink) {
    let Ok(lock) = serde_json::from_slice::<serde_json::Value>(lock) else {
        return;
    };
    for package in packages {
        let entry = lock
            .get("packages")
            .and_then(|p| p.get(format!("node_modules/{package}")));
        if entry.and_then(|e| e.get("hasInstallScript")) == Some(&true.into()) {
            sink.log(
                "build",
                &format!("warning: {package} has an install script; it is not run, so {package} may fail at run time"),
            );
        }
    }
}

/// The steps that put packages into the image. Nothing here names a project, so that the
/// same packages give the same image.
fn install_steps(typescript: bool, has_dependencies: bool, stand_ins: &[&str]) -> Vec<String> {
    let mut lines = Vec::new();
    if typescript || has_dependencies {
        lines.push(NPM_CAN_REFUSE.to_owned());
    }
    if typescript {
        lines.push("WORKDIR /pc-tools".to_owned());
        lines.push(format!("RUN {NPM_INSTALL} tsx@{TSX_VERSION}"));
    }
    // The app runs from a copy in `/app`, which is memory of the container's own.
    lines.push("WORKDIR /app".to_owned());
    lines.push("WORKDIR /srv".to_owned());
    if has_dependencies {
        lines.push("COPY deps/ ./".to_owned());
        lines.push(format!("RUN {NPM_INSTALL} --omit=dev"));
        // Also copies another package brought along, at any depth.
        lines.extend(stand_ins.iter().map(|name| {
            format!("RUN find . -type d -path '*/node_modules/{name}' -prune -exec rm -rf {{}} +")
        }));
    }
    if !stand_ins.is_empty() {
        lines.push("COPY mocks/ ./node_modules/".to_owned());
    }
    lines
}

/// The steps that bring a Node app's files into its image.
const NODE_APP_FILES: [&str; 2] = ["COPY app/ ./", "COPY pc/ /pc/"];

/// The project's own part, on top of `base`, run as `user`.
pub(crate) fn app_steps(base: Vec<String>, user: &str, owner: ImageOwner<'_>) -> String {
    let mut lines = base;
    lines.push(format!("USER {user}"));
    // Last, so that the layers before it are shared and only this one is the project's.
    lines.push(format!(
        "LABEL {LAYER_LABEL}=app {INSTANCE_LABEL}={} {PROJECT_LABEL}={}",
        owner.instance, owner.project
    ));
    lines.join("\n") + "\n"
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .take(10)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A build context. Fixed metadata, so equal content gives an equal archive.
pub(crate) fn archive(entries: &BTreeMap<String, Vec<u8>>, dockerfile: &str) -> Result<Vec<u8>> {
    let mut tar = tar::Builder::new(Vec::new());
    let dockerfile = ("Dockerfile", dockerfile.as_bytes());
    let files = entries.iter().map(|(p, d)| (p.as_str(), d.as_slice()));
    for (path, data) in std::iter::once(dockerfile).chain(files) {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        tar.append_data(&mut header, path, data)?;
    }
    Ok(tar.into_inner()?)
}

/// How every image of ours starts. The tag `node:24-slim` moves, so the image behind it is
/// written down: what was built on an older one is not taken for this. `SWEEP_LABEL` is in
/// this first step, so that no build uses a step without it from Docker's cache.
fn from_node(base_id: &str) -> [String; 2] {
    [
        format!("FROM {NODE_IMAGE}"),
        format!("LABEL {LABEL}=1 {SWEEP_LABEL}=1 proofcell.base={base_id}"),
    ]
}

/// The image of the installed packages, from the files it needs.
pub(crate) fn deps_image(
    files: &BTreeMap<String, Vec<u8>>,
    head: &[String; 2],
    steps: &[String],
) -> Result<Image> {
    let body = head.iter().chain(steps).cloned().collect::<Vec<_>>();
    let key = hash(&archive(files, &body.join("\n"))?);
    let mut lines = body;
    lines.insert(2, format!("LABEL {LAYER_LABEL}=deps {DEPS_LABEL}={key}"));
    Ok(Image {
        tar: archive(files, &(lines.join("\n") + "\n"))?,
        tag: format!("{DEPS_REPOSITORY}:{key}"),
    })
}

/// A lockfile without the project's name and version, which change nothing that is
/// installed but would make every release install everything again.
fn anonymous(lock: Vec<u8>) -> Vec<u8> {
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&lock) else {
        return lock;
    };
    let drop_names = |table: &mut serde_json::Value| {
        if let Some(table) = table.as_object_mut() {
            table.remove("name");
            table.remove("version");
        }
    };
    drop_names(&mut value);
    if let Some(root) = value.get_mut("packages").and_then(|p| p.get_mut("")) {
        drop_names(root);
    }
    serde_json::to_vec_pretty(&value).unwrap_or(lock)
}

pub(crate) fn context(
    root: &Path,
    plan: &BuildPlan,
    preload: &str,
    owner: ImageOwner<'_>,
    base_id: &str,
    given_up: &python::Concessions,
    sink: &dyn EventSink,
) -> Result<Context_> {
    let fastapi = plan.stack == Stack::Fastapi;
    let canonical_root = root
        .canonicalize()
        .with_context(|| format!("no project folder at {}", root.display()))?;
    let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for path in &plan.files {
        // Our own manifest replaces the root one; installs never come from the project.
        if !fastapi
            && (path == "package.json"
                || npm::LOCKFILES.contains(&path.as_str())
                || path.split('/').any(|p| p == "node_modules"))
        {
            continue;
        }
        let data = read_inside(root, &canonical_root, path)?;
        entries.insert(format!("app/{path}"), data);
    }
    for path in &plan.stub_modules {
        checked(path)?;
        let stub = match fastapi {
            true => python::STUB.to_owned(),
            false => stub_for(root, path)?,
        };
        entries.insert(format!("app/{path}"), stub.into_bytes());
    }
    let mut placeholders = Vec::new();
    for path in &plan.placeholders {
        let clean = checked(path)?;
        ensure!(
            !clean.components().any(|c| c.as_os_str() == "node_modules"),
            "refusing to create {path:?}: only the install fills node_modules"
        );
        // Never in place of a file that is there.
        if entries.contains_key(&format!("app/{path}")) || root.join(clean).exists() {
            continue;
        }
        let (content, what) = pc_analyzer::placeholder(path);
        sink.log("build", &format!("{path} is {what}"));
        entries.insert(format!("app/{path}"), content.into());
        placeholders.push(path.clone());
    }
    let entry = checked(&plan.entry)?;
    ensure!(
        entries.contains_key(&format!("app/{}", plan.entry)),
        "the entry file {} is not among the planned files",
        entry.display()
    );
    if fastapi {
        return python::context(
            root,
            &canonical_root,
            plan,
            entries,
            placeholders,
            owner,
            base_id,
            given_up,
            sink,
        );
    }

    let original: serde_json::Value =
        match npm::read(&root.join("package.json"), "package.json").map_err(anyhow::Error::msg)? {
            Some(bytes) => serde_json::from_slice(&bytes).context("package.json")?,
            None => serde_json::json!({}),
        };
    // Said for everything declared, so that a module missing at run time is explained.
    let mut named: Vec<String> = plan.packages.clone();
    for table in ["dependencies", "devDependencies", "optionalDependencies"] {
        let declared = original.get(table).and_then(|t| t.as_object());
        named.extend(declared.into_iter().flat_map(|t| t.keys().cloned()));
    }
    named.sort();
    named.dedup();
    let refused = npm::refused_packages(root, &named).map_err(anyhow::Error::msg)?;
    for (name, reason) in refused.iter().take(MAX_REFUSALS_LOGGED) {
        sink.log(
            "build",
            &format!("refused {name}, which is not installed: {reason}"),
        );
    }
    let lockfile = npm::LOCKFILES.into_iter().find(|n| root.join(n).is_file());
    let mut lock = None;
    if let Some(name) = lockfile {
        // Refuses a lockfile that is a link to somewhere else.
        let bytes = read_inside(root, &canonical_root, name)?;
        match npm::readable(name, bytes) {
            Ok(found) => {
                if found.name != name {
                    sink.log(
                        "build",
                        &format!(
                            "installing the versions in {name} with npm, which arranges \
                             node_modules its own way"
                        ),
                    );
                }
                for note in &found.notes {
                    sink.log("build", &format!("warning: {note}"));
                }
                lock = Some((name, found));
            }
            Err(why) => sink.log(
                "build",
                &format!("warning: {name} is not used, because {why}"),
            ),
        }
    }
    let locked_names = lock
        .as_ref()
        .map(|(_, l)| locked_packages(&l.bytes))
        .unwrap_or_default();
    let stand_ins: Vec<&'static str> = pc_analyzer::STAND_INS
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| {
            plan.packages.iter().any(|p| p == name) || locked_names.iter().any(|(n, _)| n == name)
        })
        .collect();
    for (name, why) in pc_analyzer::STAND_INS {
        if stand_ins.contains(&name) {
            sink.log("build", &format!("{name} is {why}"));
        }
    }
    for (name, file, content) in STAND_IN_FILES {
        if stand_ins.contains(&name) {
            entries.insert(format!("mocks/{name}/{file}"), content.as_bytes().to_vec());
        }
    }
    let mut scripted: Vec<String> = locked_names
        .into_iter()
        .filter(|(name, scripted)| *scripted && !stand_ins.contains(&name.as_str()))
        .map(|(name, _)| name)
        .collect();
    scripted.sort();
    scripted.dedup();
    let wanted: Vec<String> = plan
        .packages
        .iter()
        .filter(|p| !refused.contains_key(*p) && !stand_ins.contains(&p.as_str()))
        .cloned()
        .collect();
    let manifest = reduced_manifest(&original, &wanted, sink);
    let has_dependencies = manifest["dependencies"]
        .as_object()
        .is_some_and(|d| !d.is_empty());
    // Over the install's manifest at run time: how modules load, or the project's own.
    let own = if plan.files.iter().any(|f| f == "package.json") {
        own_manifest(&original, &refused)
    } else {
        manifest.clone()
    };
    entries.insert(
        "app/package.json".to_owned(),
        serde_json::to_vec_pretty(&own)?,
    );
    // npm would put another version in place of a stale one, and the run would not test
    // what the project has locked.
    if let Some((name, lock)) = &lock {
        let stale = npm::out_of_sync(&manifest, &original, lock.name, &lock.bytes);
        if !stale.is_empty() {
            bail!(out_of_date(name, &stale));
        }
    }
    let mut installed: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut install = manifest;
    if let Some(install) = install.as_object_mut() {
        install.retain(|key, _| !KEPT_KEYS.contains(&key.as_str()));
    }
    if has_dependencies {
        let text = serde_json::to_vec_pretty(&install)?;
        installed.insert("deps/package.json".to_owned(), text);
    }

    let mut locked = false;
    // Only the one npm would go by.
    if let Some((name, lock)) = lock {
        let cleaned = npm::clean_project_lockfile(root, lock.name, &lock.bytes);
        for r in cleaned.refused.iter().take(MAX_REFUSALS_LOGGED) {
            sink.log(
                "build",
                &format!("refused {} in {name}: {}", r.package, r.reason),
            );
        }
        if let Some(package) = cleaned.confusable {
            bail!(
                "{name} takes {package} from outside registry.npmjs.org and other packages need it; \
                 npm would install whatever the public registry has under that name"
            );
        }
        match cleaned.bytes {
            Some(bytes) => {
                locked = true;
                let yarn = name == "yarn.lock";
                if !yarn {
                    warn_about_scripts(&bytes, &wanted, sink);
                }
                if has_dependencies {
                    let bytes = if yarn { bytes } else { anonymous(bytes) };
                    installed.insert(format!("deps/{}", lock.name), bytes);
                }
            }
            None => sink.log(
                "build",
                &format!("warning: {name} cannot be read, so it is not used"),
            ),
        }
    }
    if has_dependencies && !locked {
        sink.log(
            "build",
            "warning: no lockfile that can be used, so versions come from the ranges in package.json",
        );
    }

    entries.insert("pc/preload.cjs".to_owned(), preload.as_bytes().to_vec());
    let typescript = plan.files.iter().any(|f| is_typescript(f));
    let installs = typescript || has_dependencies;
    let steps = install_steps(typescript, has_dependencies, &stand_ins);
    let mocks = entries.keys().filter(|k| k.starts_with("mocks/")).cloned();
    if installs {
        for path in mocks.collect::<Vec<_>>() {
            if let Some(file) = entries.remove(&path) {
                installed.insert(path, file);
            }
        }
    }

    let size: usize = entries
        .values()
        .chain(installed.values())
        .map(Vec::len)
        .sum();
    if size > MAX_CONTEXT_BYTES {
        bail!("the files for this sandbox are {size} bytes, over the {MAX_CONTEXT_BYTES} limit");
    }

    let (deps, base) = if installs {
        let image = deps_image(&installed, &from_node(base_id), &steps)?;
        let base = vec![format!("FROM {}", image.tag)];
        (Some(image), base)
    } else {
        let head = from_node(base_id);
        (None, head.into_iter().chain(steps).collect::<Vec<_>>())
    };
    let mut base = base;
    base.extend(NODE_APP_FILES.map(str::to_owned));
    // The same content, on the same packages, is the same image.
    let tar = archive(&entries, &app_steps(base, "node", owner))?;
    Ok(Context_ {
        app: Image {
            tag: format!("proofcell-app:{}", hash(&tar)),
            tar,
        },
        deps,
        typescript,
        stand_ins,
        scripted,
        placeholders,
        optional: Vec::new(),
        missing: Vec::new(),
        locked: BTreeSet::new(),
        notes: Vec::new(),
    })
}

/// What to say when a lockfile no longer matches package.json.
fn out_of_date(lockfile: &str, stale: &[String]) -> String {
    const SHOWN: usize = 10;
    let tool = match lockfile {
        "yarn.lock" => "yarn",
        "pnpm-lock.yaml" => "pnpm",
        _ => "npm",
    };
    let more = match stale.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!("\n  and {more} more"),
    };
    format!(
        "{lockfile} no longer matches package.json, so there is no saying which versions the \
         project runs with:\n  {}{more}\nRun `{tool} install` in the project's folder, then \
         try again. Proofcell installs nothing in their place.",
        stale[..stale.len().min(SHOWN)].join("\n  ")
    )
}

/// How soon a build notices the kill switch.
pub(crate) const KILL_POLL: Duration = Duration::from_millis(200);

/// Held shared by every build, and alone to remove build steps, which a build that is running
/// may be about to build on. This covers one process: a second server on the same Docker can
/// remove a step that a build of this one is about to use. That build then fails, and works
/// when it is run again.
static BUILDS: RwLock<()> = RwLock::const_new(());

/// Build steps that nothing is meant to use any more: those under a removed image, and those
/// of a build that failed or was stopped. Each is the last of its chain. They wait here until
/// no build is running, because Docker does not check whether a build is about to use one.
static LEFT_OVER: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Builds that were stopped: the last step each told of, and when. Docker may have been making
/// the next one, finishes it all the same, and has nobody left to tell.
static STOPPED: std::sync::Mutex<Vec<(String, Instant)>> = std::sync::Mutex::new(Vec::new());

/// How long after a build was stopped the step it did not tell of is looked for.
const UNTOLD_AFTER: Duration = Duration::from_secs(4);

/// Held by the sweep that is at work. The next one waits for it and then goes on with the
/// list, because the first may have been stopped halfway.
static SWEEPING: Mutex<()> = Mutex::const_new(());

/// How often, and how far apart, removing what is left over is tried: Docker takes a moment
/// to stop the step of a cancelled build.
const SWEEPS: usize = 60;
const SWEEP_PAUSE: Duration = Duration::from_millis(500);

fn left_over() -> std::sync::MutexGuard<'static, Vec<String>> {
    LEFT_OVER.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stopped() -> std::sync::MutexGuard<'static, Vec<(String, Instant)>> {
    STOPPED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Takes back one note of a step. Another image on the same step may have noted it too.
fn take_back(step: Option<&String>) {
    let mut steps = left_over();
    if let Some(at) = steps.iter().rposition(|s| Some(s) == step) {
        steps.remove(at);
    }
}

/// What became of the steps that are left over.
#[derive(PartialEq)]
pub(crate) enum Swept {
    Clean,
    /// A build is running, which sweeps when it ends.
    Busy,
    /// Something still uses one, or a build was stopped so lately that a step may yet appear.
    InUse,
}

/// The step an image or step was built on, if Docker still has it.
async fn under(docker: &Docker, image: &str) -> Result<Option<String>, DockerError> {
    // The image itself comes first.
    let history = docker.image_history(image).await?;
    let step = history.into_iter().nth(1).map(|step| step.id);
    Ok(step.filter(|id| id != "<missing>"))
}

fn is_gone(error: &DockerError) -> bool {
    matches!(
        error,
        DockerError::DockerResponseServerError {
            status_code: 404,
            ..
        }
    )
}

/// Removes an image and leaves the steps under it to `sweep`. Docker's own pruning is not
/// used: it removes steps that another image shares, and then none at all for that image,
/// whose chain has a gap.
async fn discard(docker: &Docker, image: &str) -> Result<(), DockerError> {
    let step = under(docker, image).await?;
    let options = RemoveImageOptionsBuilder::default()
        .force(true)
        .noprune(true)
        .build();
    // Noted first: the caller may be stopped while Docker removes the image.
    left_over().extend(step.clone());
    let removed = docker.remove_image(image, Some(options), None).await;
    if removed.is_err() {
        take_back(step.as_ref());
    }
    removed.map(|_| ())
}

/// Notes the steps that stopped builds did not tell of: ours, without a name, made on the last
/// step that was told, and with nothing built on them. `false` while a build is running.
async fn find_untold(docker: &Docker) -> Result<bool, DockerError> {
    let due: Vec<_> = stopped()
        .iter()
        .filter(|(_, at)| at.elapsed() >= UNTOLD_AFTER)
        .cloned()
        .collect();
    if due.is_empty() {
        return Ok(true);
    }
    // A build that is running may be about to build on one.
    let Ok(_alone) = BUILDS.try_write() else {
        return Ok(false);
    };
    let labels = vec![format!("{SWEEP_LABEL}=1")];
    let options = ListImagesOptionsBuilder::default()
        .all(true)
        .filters(&HashMap::from([("label".to_owned(), labels)]))
        .build();
    let images = docker.list_images(Some(options)).await?;
    let built_on: HashSet<&str> = images.iter().map(|i| i.parent_id.as_str()).collect();
    let untold = images.iter().filter(|i| {
        let parent = i.parent_id.trim_start_matches("sha256:");
        i.repo_tags.iter().all(|t| t.starts_with("<none>"))
            && !built_on.contains(i.id.as_str())
            && due.iter().any(|(told, _)| parent.starts_with(told))
    });
    left_over().extend(untold.map(|i| i.id.clone()));
    stopped().retain(|build| !due.contains(build));
    Ok(true)
}

/// Removes what is left over, step by step, unless a build is running.
pub(crate) async fn sweep(docker: &Docker) -> Swept {
    let _one = SWEEPING.lock().await;
    match find_untold(docker).await {
        Ok(true) => {}
        Ok(false) => return Swept::Busy,
        // Looked for again by the next sweep.
        Err(error) => tracing::debug!("look for steps of stopped builds: {error}"),
    }
    let mut in_use = HashSet::new();
    loop {
        // Before the lock: what is added after this look finds the lock free.
        let next = left_over().iter().find(|s| !in_use.contains(*s)).cloned();
        let Some(step) = next else {
            break;
        };
        let Ok(_alone) = BUILDS.try_write() else {
            return Swept::Busy;
        };
        match remove_step(docker, &step).await {
            Ok(()) => left_over().retain(|s| *s != step),
            Err(error) => {
                tracing::debug!("remove build step {step}: {error}");
                in_use.insert(step);
            }
        }
    }
    if in_use.is_empty() && stopped().is_empty() {
        Swept::Clean
    } else {
        Swept::InUse
    }
}

/// Removes a step of ours that has no name, and notes the one under it. Anything else is
/// where a chain ends, also a step without `SWEEP_LABEL`: those of earlier versions are the
/// user's to remove.
async fn remove_step(docker: &Docker, step: &str) -> Result<(), DockerError> {
    let removed = async {
        let found = docker
            .inspect_image(step, None::<InspectImageOptions>)
            .await?;
        let named = found.repo_tags.is_some_and(|tags| !tags.is_empty());
        let labels = found.config.and_then(|c| c.labels).unwrap_or_default();
        if named || !labels.contains_key(SWEEP_LABEL) {
            return Ok(());
        }
        let next = under(docker, step).await?;
        let options = RemoveImageOptionsBuilder::default().noprune(true).build();
        // Not forced: Docker refuses while a container uses it.
        left_over().extend(next.clone());
        let removed = docker.remove_image(step, Some(options), None).await;
        if removed.is_err() {
            take_back(next.as_ref());
        }
        removed.map(|_| ())
    };
    match removed.await {
        Err(error) if is_gone(&error) => Ok(()),
        // Without the containerd image store, Docker keeps what another image is built on.
        // It goes with that image.
        Err(DockerError::DockerResponseServerError {
            status_code: 409,
            message,
        }) if message.contains("dependent child images") => Ok(()),
        result => result,
    }
}

/// Sweeps in the background, until nothing is left or another build takes over.
pub(crate) fn sweep_later(docker: &Docker) {
    if left_over().is_empty() && stopped().is_empty() {
        return;
    }
    // Without a runtime the program is ending.
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let docker = docker.clone();
    runtime.spawn(async move {
        for _ in 0..SWEEPS {
            if sweep(&docker).await != Swept::InUse {
                return;
            }
            tokio::time::sleep(SWEEP_PAUSE).await;
        }
        tracing::warn!("build steps are still in use; the next build tries again");
    });
}

/// Sweeps when a build is over, however it ends: also when its future is dropped.
struct SweepAfter<'a>(&'a Docker);

impl Drop for SweepAfter<'_> {
    fn drop(&mut self) {
        sweep_later(self.0);
    }
}

/// The last step a build made itself. Left over unless the build is `finished`.
#[derive(Default)]
struct Made {
    last: Option<String>,
    /// The last step it told of, also one that an earlier build had made.
    told: Option<String>,
    /// Docker said how the build ended, so there is no step it did not tell of.
    ended: bool,
    cached: bool,
    finished: bool,
}

impl Made {
    /// Reads a line of Docker's output: ` ---> 0c071e8a95b5` ends a step, after
    /// ` ---> Using cache` if an earlier build had made it.
    fn read(&mut self, line: &str) {
        if line.starts_with("Step ") {
            self.cached = false;
        }
        let Some(result) = line.trim().strip_prefix("---> ") else {
            return;
        };
        if result == "Using cache" {
            self.cached = true;
        } else if result.len() >= 12 && result.bytes().all(|b| b.is_ascii_hexdigit()) {
            self.told = Some(result.to_owned());
            if !self.cached {
                self.last = self.told.clone();
            }
        }
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        if !self.finished {
            left_over().extend(self.last.take());
        }
        if !self.ended {
            stopped().extend(self.told.take().map(|step| (step, Instant::now())));
        }
    }
}

/// One install of the same packages at a time, so that they are installed once and the
/// name does not move from one image to another while an app is built on it.
fn install_lock(tag: &str) -> Arc<Mutex<()>> {
    static LOCKS: LazyLock<std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>> =
        LazyLock::new(Default::default);
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    locks.entry(tag.to_owned()).or_default().clone()
}

/// Waits for `lock`, and gives up when the kill switch is used.
async fn unless_killed<T>(lock: impl Future<Output = T>, guard: &Guard) -> Result<T> {
    tokio::pin!(lock);
    let mut kill = tokio::time::interval(KILL_POLL);
    loop {
        tokio::select! {
            held = &mut lock => return Ok(held),
            _ = kill.tick() => {
                if guard.is_killed() {
                    return Err(GuardError::Killed.into());
                }
            }
        }
    }
}

/// Builds what is not there yet. Dropping this future, or the kill switch, closes the
/// connection, on which Docker stops the step that is running and removes its container.
pub(crate) async fn build(
    docker: &Docker,
    context: Context_,
    owner: ImageOwner<'_>,
    guard: &Guard,
    sink: &dyn EventSink,
) -> Result<()> {
    let tag = context.app.tag.clone();
    let installs = context.deps.is_some();
    // Before the lock, so that it is dropped after it.
    let _sweep = SweepAfter(docker);
    let building = unless_killed(BUILDS.read(), guard).await?;
    if let Some(image) = context.deps {
        let deps = image.tag.clone();
        let lock = install_lock(&deps);
        let _one = unless_killed(lock.lock(), guard).await?;
        // An app image that is there already holds its packages.
        if !exists(docker, &tag).await {
            let reused = "the packages were installed by an earlier run: not installing again";
            build_within(docker, image, guard, sink, BUILD_LIMITS, reused).await?;
        }
        // Before the app is built on it, so that another launch clearing the cache in the
        // meantime keeps it. Only housekeeping: the sandbox can start whatever happens.
        if let Err(error) = used(docker, &deps).await {
            tracing::warn!("mark {deps} as used: {error:#}");
        }
    }
    let reused = "nothing changed: reusing the image from an earlier run";
    if build_within(docker, context.app, guard, sink, BUILD_LIMITS, reused).await? {
        // An image in use cannot be removed; it goes with a later build.
        if let Err(error) = remove(docker, owner, KEEP_IMAGES, Some(&tag)).await {
            sink.log("build", &format!("old images were kept: {error:#}"));
        }
    }
    drop(building);
    // While another build runs, clearing is left to that one.
    if installs
        && let Ok(_alone) = BUILDS.try_write()
        && let Err(error) = evict(docker, CACHE, &[]).await
    {
        sink.log(
            "build",
            &format!("old installed packages were kept: {error:#}"),
        );
    }
    Ok(())
}

async fn exists(docker: &Docker, tag: &str) -> bool {
    docker
        .inspect_image(tag, None::<InspectImageOptions>)
        .await
        .is_ok()
}

/// Notes that `tag` was used just now: Docker dates an image by when it last got a name it
/// did not have, so a second name is taken away and given again.
async fn used(docker: &Docker, tag: &str) -> Result<()> {
    let (repository, key) = tag.split_once(':').context("a tag without a colon")?;
    let second = format!("{key}-used");
    let marker = format!("{repository}:{second}");
    let inspect = |name: String| async move {
        let found = docker
            .inspect_image(&name, None::<InspectImageOptions>)
            .await;
        found.ok().and_then(|image| image.id)
    };
    // Taken away only where the image keeps its other name: the marker of an earlier
    // image of these packages is the only name that one has, and is moved instead.
    let marked = inspect(marker.clone()).await;
    if marked.is_some() && marked == inspect(tag.to_owned()).await {
        let untag = RemoveImageOptionsBuilder::default().noprune(true).build();
        docker.remove_image(&marker, Some(untag), None).await?;
    }
    let options = TagImageOptionsBuilder::default()
        .repo(repository)
        .tag(&second)
        .build();
    docker.tag_image(tag, Some(options)).await?;
    Ok(())
}

/// Removes the installed packages that no app image is built on and that were not used
/// lately. One that an app image needs stays: taking its name away would free nothing.
/// The steps under them are left to `sweep`.
/// `only` narrows what is looked at.
async fn evict(docker: &Docker, cache: Cache, only: &[String]) -> Result<usize> {
    let labelled = |layer: &str| {
        let mut labels = vec![format!("{LABEL}=1"), format!("{LAYER_LABEL}={layer}")];
        labels.extend_from_slice(only);
        let filters = HashMap::from([("label".to_owned(), labels)]);
        ListImagesOptionsBuilder::default()
            .filters(&filters)
            .build()
    };
    let apps = docker.list_images(Some(labelled("app"))).await?;
    let needed: HashSet<&String> = apps
        .iter()
        .filter_map(|i| i.labels.get(DEPS_LABEL))
        .collect();
    let mut unused = Vec::new();
    for image in docker.list_images(Some(labelled("deps"))).await? {
        // Steps of a build carry the labels too, but no name.
        let unnamed = image.repo_tags.iter().all(|t| t.starts_with("<none>"));
        let key = image.labels.get(DEPS_LABEL);
        if unnamed || key.is_some_and(|k| needed.contains(k)) {
            continue;
        }
        // Gone in the meantime: nothing to decide about.
        let Ok(found) = docker
            .inspect_image(&image.id, None::<InspectImageOptions>)
            .await
        else {
            continue;
        };
        let tagged = found.metadata.and_then(|m| m.last_tag_time);
        let on_python = image.labels.contains_key(python::FROM_LABEL);
        let tagged = tagged.map(|t| t.to_string());
        unused.push((tagged, image.created, image.id, on_python));
    }
    // The same format throughout, so the text sorts by time.
    unused.sort();
    unused.reverse();
    let node = unpacked_size(docker, NODE_IMAGE).await.unwrap_or_default();
    let python = unpacked_size(docker, PYTHON_IMAGE)
        .await
        .unwrap_or_default();
    let (mut kept, mut total, mut removed) = (0, 0, 0);
    for (_, _, id, on_python) in unused {
        let base = if on_python { python } else { node };
        let size = unpacked_size(docker, &id).await.unwrap_or(base) - base;
        if kept < cache.images && total + size <= cache.bytes {
            kept += 1;
            total += size;
            continue;
        }
        // One that Docker will not remove does not keep the others.
        match discard(docker, &id).await {
            Ok(()) => removed += 1,
            Err(error) => tracing::warn!("remove installed packages {id}: {error}"),
        }
    }
    Ok(removed)
}

/// Removes a project's images, newest last, leaving `keep` of them including `current`.
/// The steps under them are left to `sweep`.
pub(crate) async fn remove(
    docker: &Docker,
    owner: ImageOwner<'_>,
    keep: usize,
    current: Option<&str>,
) -> Result<usize> {
    let labels = vec![
        format!("{LABEL}=1"),
        format!("{INSTANCE_LABEL}={}", owner.instance),
        format!("{PROJECT_LABEL}={}", owner.project),
    ];
    let filters = HashMap::from([("label".to_owned(), labels)]);
    let options = ListImagesOptionsBuilder::default()
        .filters(&filters)
        .build();
    let mut images = docker
        .list_images(Some(options))
        .await
        .context("list the project's images")?;
    let is_current = |tags: &[String]| current.is_some_and(|c| tags.iter().any(|t| t == c));
    images.sort_by_key(|i| (!is_current(&i.repo_tags), std::cmp::Reverse(i.created)));
    let (mut removed, mut failed) = (0, None);
    for image in images.into_iter().skip(keep) {
        match discard(docker, &image.id).await {
            Ok(()) => removed += 1,
            // Gone in the meantime.
            Err(error) if is_gone(&error) => {}
            Err(error) => failed = Some(error),
        }
    }
    match failed {
        Some(error) => Err(error).context("remove a project's image"),
        None => Ok(removed),
    }
}

/// The size of an image on disk: its layers added up. The size `inspect` reports is the
/// compressed one where Docker uses the containerd image store.
async fn unpacked_size(docker: &Docker, image: &str) -> Result<i64> {
    let layers = docker.image_history(image).await?;
    Ok(layers.iter().map(|layer| layer.size).sum())
}

/// Removes an image over the limit and fails. Docker cannot cap one while building it.
async fn check_size(docker: &Docker, tag: &str, limit: i64) -> Result<()> {
    let size = unpacked_size(docker, tag)
        .await
        .context("measure the image; did the build produce it?")?;
    if size > limit {
        discard(docker, tag)
            .await
            .context("remove the oversized image")?;
        bail!(
            "the image is {} MB, over the limit of {} MB",
            size / 1_000_000,
            limit / 1_000_000
        );
    }
    Ok(())
}

/// Held while an image gets its name, by all servers of this user: a lock on a file, which
/// the system gives back when a server dies. After ten seconds, or without the file, the name is
/// given all the same: at worst an image is left without one.
async fn naming() -> Option<std::fs::File> {
    let path = std::env::temp_dir().join("proofcell-naming.lock");
    let mut options = std::fs::OpenOptions::new();
    let file = options.create(true).truncate(false).write(true).open(path);
    let file = file.ok()?;
    for _ in 0..200 {
        if file.try_lock().is_ok() {
            return Some(file);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    None
}

/// Gives a new image its name, unless another server on this machine, which our other locks do
/// not reach, built the same one in the meantime. Taking the name from that one would leave it
/// without any, and Docker fails when two take a name at once.
async fn name(docker: &Docker, id: &str, tag: &str) -> Result<bool> {
    let _alone = naming().await;
    if exists(docker, tag).await {
        return Ok(false);
    }
    let (repository, key) = tag.split_once(':').context("a tag without a colon")?;
    let options = TagImageOptionsBuilder::default()
        .repo(repository)
        .tag(key)
        .build();
    match docker.tag_image(id, Some(options)).await {
        Ok(()) => Ok(true),
        Err(_) if exists(docker, tag).await => Ok(false),
        Err(error) => Err(error).context("name the image"),
    }
}

/// Whether a new image was built.
async fn build_within(
    docker: &Docker,
    image: Image,
    guard: &Guard,
    sink: &dyn EventSink,
    limits: BuildLimits,
    reused: &str,
) -> Result<bool> {
    if exists(docker, &image.tag).await {
        // Measured again: a build that was stopped may have left it unmeasured.
        match check_size(docker, &image.tag, limits.image).await {
            Ok(()) => {
                sink.log("build", reused);
                return Ok(false);
            }
            // Cleared from the cache just now by another server on this machine, which our
            // locks do not reach: built again.
            Err(error) if error.downcast_ref().is_some_and(is_gone) => {}
            Err(error) => return Err(error),
        }
    }
    // The label is in the Dockerfile; asking the builder for it too adds a step.
    let options = BuildImageOptionsBuilder::default()
        .dockerfile("Dockerfile")
        .rm(true)
        .forcerm(true)
        .memory(limits.memory)
        // Equal to the memory limit: no swap on top.
        .memswap(limits.memory)
        .build();
    let body = bollard::body_full(Bytes::from(image.tar));
    let mut stream = docker.build_image(options, None, Some(body));
    let mut recent: Vec<String> = Vec::new();
    let mut made = Made::default();
    let mut id = None;
    let mut kill = tokio::time::interval(KILL_POLL);
    loop {
        let step = tokio::select! {
            step = stream.next() => step,
            _ = kill.tick() => {
                if guard.is_killed() {
                    return Err(GuardError::Killed.into());
                }
                continue;
            }
        };
        let Some(step) = step else {
            made.ended = true;
            break;
        };
        let step =
            step.map_err(|e| anyhow::anyhow!("image build failed: {e}\n{}", recent.join("\n")))?;
        if let Some(error) = step.error_detail.and_then(|e| e.message) {
            made.ended = true;
            bail!("image build failed: {error}\n{}", recent.join("\n"));
        }
        id = step.aux.and_then(|image| image.id).or(id);
        for line in step.stream.iter().flat_map(|s| s.lines()) {
            made.read(line);
            if !line.trim().is_empty() {
                sink.log("build", line);
                recent.push(line.to_owned());
                if recent.len() > 20 {
                    recent.remove(0);
                }
            }
        }
    }
    let id = id.context("the build ended without an image")?;
    check_size(docker, &id, limits.image).await?;
    if !name(docker, &id, &image.tag).await? {
        check_size(docker, &image.tag, limits.image).await?;
        return Ok(false);
    }
    made.finished = true;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pc_core::MemorySink;

    const BASE: &str = "sha256:base";
    const OWNER: ImageOwner<'static> = ImageOwner {
        instance: "i-1",
        project: "p-1",
    };

    fn plan(files: &[&str]) -> BuildPlan {
        BuildPlan {
            entry: "server.js".into(),
            files: files.iter().map(|f| (*f).to_owned()).collect(),
            packages: vec!["express".into(), "ghost".into()],
            not_installed: BTreeMap::new(),
            ..Default::default()
        }
    }

    fn entries(tar: &[u8]) -> BTreeMap<String, String> {
        use std::io::Read;
        tar::Archive::new(tar)
            .entries()
            .unwrap()
            .map(|e| {
                let mut e = e.unwrap();
                let path = e.path().unwrap().to_string_lossy().replace('\\', "/");
                let mut text = String::new();
                e.read_to_string(&mut text).unwrap();
                (path, text)
            })
            .collect()
    }

    /// The files of the app image and of the installed packages.
    fn both(built: &Context_) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let deps = built.deps.as_ref().map(|d| entries(&d.tar));
        (entries(&built.app.tar), deps.unwrap_or_default())
    }

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            (
                "package.json",
                r#"{"type":"commonjs","scripts":{"postinstall":"evil"},"dependencies":{"express":"^5","other":"1"}}"#,
            ),
            ("server.js", "require('express')"),
            ("cjs.js", "const x = 1; module.exports = x;"),
            ("esm.ts", "import a from 'b'; export default a;"),
            (".env", "SECRET=1"),
        ] {
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        dir
    }

    #[test]
    fn a_newer_base_image_builds_everything_anew() {
        let dir = project();
        // With packages to install, and with none.
        for packages in [vec!["express".to_owned()], Vec::new()] {
            let mut wanted = plan(&["server.js"]);
            wanted.packages = packages;
            let tags = |base: &str| {
                let sink = &pc_core::NullSink;
                let built = context(
                    dir.path(),
                    &wanted,
                    "",
                    OWNER,
                    base,
                    &python::Concessions::default(),
                    sink,
                )
                .unwrap();
                (built.app.tag, built.deps.map(|d| d.tag))
            };
            let (old, new) = (tags("sha256:old"), tags("sha256:new"));
            assert_eq!(old, tags("sha256:old"));
            assert_ne!(old.0, new.0);
            assert_eq!(old.1.is_some(), !wanted.packages.is_empty());
            assert!(old.1.is_none() || old.1 != new.1);
        }
    }

    #[test]
    fn a_stale_lockfile_stops_the_build_with_what_to_run() {
        // `project()` asks for express ^5 and `other` 1.
        let dir = project();
        let lock = |express: &str| {
            let lock = format!(
                r#"{{"lockfileVersion":3,"packages":{{"node_modules/express":{{"version":"{express}"}}}}}}"#
            );
            std::fs::write(dir.path().join("package-lock.json"), lock).unwrap();
            context(
                dir.path(),
                &plan(&["server.js", "package.json"]),
                "",
                OWNER,
                BASE,
                &python::Concessions::default(),
                &pc_core::NullSink,
            )
        };
        let error = lock("4.18.2").err().expect("must stop");
        let error = error.to_string();
        assert!(
            error.contains("package-lock.json no longer matches package.json"),
            "{error}"
        );
        assert!(
            error.contains("express: locked at 4.18.2, package.json asks for ^5"),
            "{error}"
        );
        assert!(error.contains("Run `npm install`"), "{error}");
        // `other` is not reached by the endpoint, so it is not installed and not judged.
        assert!(!error.contains("other"), "{error}");
        assert!(lock("5.1.0").is_ok());
    }

    #[test]
    fn an_apps_own_manifest_keeps_no_way_to_sign_in() {
        let original = serde_json::json!({
            "version": "1.0.0",
            "engines": { "node": ">=22" },
            "config": { "token": "s3cret" },
            "pnpm": { "overrides": {} },
            "scripts": { "start": "node ." },
            "repository": "https://me:s3cret@git.corp.test/a.git",
            "dependencies": { "express": "^5", "mine": "git+https://me:s3cret@git.corp.test/m.git" },
            "devDependencies": { "jest": "https://me:s3cret@files.corp.test/j.tgz" }
        });
        let own = own_manifest(&original, &BTreeMap::new());
        assert_eq!(
            own,
            serde_json::json!({
                "version": "1.0.0",
                "engines": { "node": ">=22" },
                "dependencies": { "express": "^5" },
                "devDependencies": {}
            })
        );
    }

    #[test]
    fn context_holds_only_the_plan_with_a_reduced_manifest_and_stubs() {
        let dir = project();
        let mut wanted = plan(&["server.js"]);
        wanted.stub_modules = vec!["cjs.js".into(), "esm.ts".into()];
        let sink = MemorySink::default();
        let built = context(
            dir.path(),
            &wanted,
            "// preload",
            OWNER,
            BASE,
            &python::Concessions::default(),
            &sink,
        )
        .unwrap();
        let (files, installed) = both(&built);
        assert_eq!(
            files.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "Dockerfile",
                "app/cjs.js",
                "app/esm.ts",
                "app/package.json",
                "app/server.js",
                "pc/preload.cjs",
            ]
        );
        assert_eq!(
            installed.keys().map(String::as_str).collect::<Vec<_>>(),
            ["Dockerfile", "deps/package.json"]
        );
        assert!(files["app/cjs.js"].starts_with("module.exports"));
        assert!(files["app/esm.ts"].starts_with("import express"));
        let manifest = &installed["deps/package.json"];
        assert!(manifest.contains("express") && !manifest.contains("other"));
        assert!(!manifest.contains("postinstall"));
        // How modules load is told to the app, not to the install.
        assert!(!manifest.contains("commonjs") && files["app/package.json"].contains("commonjs"));
        assert!(installed["Dockerfile"].contains("--ignore-scripts"));
        assert!(!installed["Dockerfile"].contains("proofcell.project"));
        assert!(
            files["Dockerfile"].ends_with(
                "LABEL proofcell.layer=app proofcell.instance=i-1 proofcell.project=p-1\n"
            )
        );
        let from = format!("FROM {}\n", built.deps.as_ref().unwrap().tag);
        assert!(files["Dockerfile"].starts_with(&from));
        for text in [&files["Dockerfile"], &installed["Dockerfile"]] {
            assert!(!text.contains("\nENV "));
        }
        assert!(
            sink.events()
                .iter()
                .any(|(_, data)| data.to_string().contains("ghost is not declared"))
        );
        // Same input, same image.
        let again = context(
            dir.path(),
            &wanted,
            "// preload",
            OWNER,
            BASE,
            &python::Concessions::default(),
            &sink,
        )
        .unwrap();
        assert_eq!(built.app.tag, again.app.tag);
    }

    #[test]
    fn the_same_packages_are_installed_once_whatever_the_project() {
        let lock = |name: &str, version: &str, dependency: &str| {
            format!(
                r#"{{"name":"{name}","version":"{version}","lockfileVersion":3,"packages":{{
                    "":{{"name":"{name}","version":"{version}"}},
                    "node_modules/express":{{"version":"{dependency}",
                    "resolved":"https://registry.npmjs.org/express/-/express-{dependency}.tgz"}}}}}}"#
            )
        };
        let made = |name: &str, version: &str, dependency: &str, code: &str, project| {
            let dir = tempfile::tempdir().unwrap();
            let manifest = format!(
                r#"{{"name":"{name}","version":"{version}","dependencies":{{"express":"^5"}}}}"#
            );
            std::fs::write(dir.path().join("package.json"), manifest).unwrap();
            let lock = lock(name, version, dependency);
            std::fs::write(dir.path().join("package-lock.json"), lock).unwrap();
            std::fs::write(dir.path().join("server.js"), code).unwrap();
            let mut wanted = plan(&["server.js"]);
            wanted.packages = vec!["express".into()];
            let owner = ImageOwner {
                instance: project,
                project,
            };
            let built = context(
                dir.path(),
                &wanted,
                "",
                owner,
                BASE,
                &python::Concessions::default(),
                &pc_core::NullSink,
            )
            .unwrap();
            let installed = both(&built).1;
            (built.deps.unwrap().tag, built.app.tag, installed)
        };
        let first = made("shop", "1.0.0", "5.0.0", "// one", "p-1");
        // Another project, name, release and code.
        let second = made("other", "9.9.9", "5.0.0", "// two", "p-2");
        assert_eq!(first.0, second.0);
        assert_ne!(first.1, second.1);
        for text in first.2.values() {
            assert!(!text.contains("shop") && !text.contains("1.0.0"), "{text}");
        }
        assert!(first.2["deps/package-lock.json"].contains("5.0.0"));
        // Another version of a package is another install.
        let third = made("shop", "1.0.0", "5.0.1", "// one", "p-1");
        assert_ne!(first.0, third.0);
    }

    #[test]
    fn sqlite3_is_replaced_by_a_stand_in_and_other_install_scripts_are_noted() {
        let dir = project();
        let manifest = r#"{"dependencies":{"sqlite3":"^1","bcrypt":"^1","express":"^1"}}"#;
        std::fs::write(dir.path().join("package.json"), manifest).unwrap();
        let entry = |name: &str, extra: &str| {
            format!(
                r#""node_modules/{name}":{{"version":"1.0.0","resolved":"https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"{extra}}}"#
            )
        };
        let script = r#","hasInstallScript":true"#;
        let lock = format!(
            r#"{{"lockfileVersion":3,"packages":{{{},{},{},{}}}}}"#,
            entry("express", ""),
            entry("bcrypt", script),
            entry("sqlite3", script),
            entry("cypress", r#","hasInstallScript":true,"dev":true"#),
        );
        std::fs::write(dir.path().join("package-lock.json"), lock).unwrap();
        let mut wanted = plan(&["server.js"]);
        wanted.packages = vec!["bcrypt".into(), "express".into(), "sqlite3".into()];
        let sink = MemorySink::default();
        let built = context(
            dir.path(),
            &wanted,
            "",
            OWNER,
            BASE,
            &python::Concessions::default(),
            &sink,
        )
        .unwrap();
        assert_eq!(built.stand_ins, ["sqlite3"]);
        assert_eq!(built.scripted, ["bcrypt"]);
        let files = both(&built).1;
        assert!(files["mocks/sqlite3/index.js"].contains("node:sqlite"));
        assert!(!files["deps/package.json"].contains("sqlite3"));
        let dockerfile = &files["Dockerfile"];
        let removed = dockerfile.find("-path '*/node_modules/sqlite3'").unwrap();
        assert!(removed > dockerfile.find("--omit=dev").unwrap());
        assert!(removed < dockerfile.find("COPY mocks/ ./node_modules/").unwrap());
        let said: Vec<String> = sink.events().iter().map(|(_, d)| d.to_string()).collect();
        assert!(
            said.iter()
                .any(|d| d.contains("sqlite3 is not the real package"))
        );
        assert!(
            !said
                .iter()
                .any(|d| d.contains("sqlite3 has an install script"))
        );
    }

    #[test]
    fn a_native_module_that_was_not_built_is_named() {
        let scripted = vec!["bcrypt".to_owned(), "other".to_owned()];
        let missing = "Error: Cannot find module '/app/node_modules/bcrypt/lib/binding/bcrypt_lib.node'\n  code: 'MODULE_NOT_FOUND'";
        assert_eq!(blocked_script(missing, &scripted), Some("bcrypt"));
        // An ordinary error passing through the package is not its install script.
        let ordinary = "TypeError: x is undefined\n at /app/node_modules/bcrypt/bcrypt.js:3";
        assert_eq!(blocked_script(ordinary, &scripted), None);
        let elsewhere = "code: 'MODULE_NOT_FOUND'\n at /app/node_modules/express/index.js";
        assert_eq!(blocked_script(elsewhere, &scripted), None);
    }

    #[test]
    fn placeholders_are_created_without_content_and_never_replace_a_file() {
        let dir = project();
        let mut wanted = plan(&["server.js"]);
        wanted.placeholders = vec![
            "dist/index.html".into(),
            "dist/i18n/en.json".into(),
            "server.js".into(),
            // In the project, but not in the plan: still not made up.
            "cjs.js".into(),
        ];
        let sink = MemorySink::default();
        let built = context(
            dir.path(),
            &wanted,
            "",
            OWNER,
            BASE,
            &python::Concessions::default(),
            &sink,
        )
        .unwrap();
        assert_eq!(built.placeholders, ["dist/index.html", "dist/i18n/en.json"]);
        let files = entries(&built.app.tar);
        assert_eq!(files["app/dist/index.html"], "");
        assert_eq!(files["app/dist/i18n/en.json"], "{}");
        assert_eq!(files["app/server.js"], "require('express')");
        assert!(!files.contains_key("app/cjs.js"));
        let log = format!("{:?}", sink.events());
        assert!(log.contains("dist/index.html is an empty file"), "{log}");
        assert!(log.contains("en.json is an empty JSON object"), "{log}");
        for bad in ["../x.js", ".env", "node_modules/x/index.js", "/etc/x"] {
            wanted.placeholders = vec![bad.into()];
            let result = context(
                dir.path(),
                &wanted,
                "",
                OWNER,
                BASE,
                &python::Concessions::default(),
                &sink,
            );
            assert!(result.is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn files_the_app_did_not_find_are_named() {
        let output = "warn: Required file \x1b[1mserver.js\x1b[22m is missing (\x1b[31mERROR\x1b[39m)\n\
            Error: ENOENT: no such file or directory, open '/app/dist/index.html'\n\
            Error: ENOENT: no such file or directory, open '/app/dist/index.html'\n\
            Error: ENOENT: no such file or directory, open '/etc/app.conf'\n\
            Error: ENOENT: no such file or directory, open '/app/.env'\n\
            Error: ENOENT: no such file or directory, open '/app/node_modules/a/b.node'\n\
            Error: Cannot find module './x.js'\n\
            the profile is missing";
        assert_eq!(missing_files(output), ["dist/index.html", "server.js"]);
        // As OWASP Juice Shop says it: relative paths, and the one that stops it comes last.
        let output = "warn: ENOENT: no such file or directory, open '/app/data/promo.vtt'\n\
            Error: ENOENT: no such file or directory, scandir 'uploads'\n\
            Error: ENOENT: no such file or directory, copyfile 'dist/a/Bot.png' -> 'dist/a/b.png'\n\
              path: 'dist/a/Bot.png'";
        assert_eq!(missing_files(output), ["dist/a/Bot.png", "data/promo.vtt"]);
        assert!(missing_files("everything is fine").is_empty());
    }

    /// A build of one step, labelled so that the test can find what it leaves.
    fn one_step(mark: &str, run: &str) -> Image {
        let dockerfile = format!(
            "FROM {NODE_IMAGE}\nLABEL {LABEL}=1 {SWEEP_LABEL}=1\nLABEL proofcell-test={mark}\nRUN {run}\n"
        );
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(dockerfile.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, "Dockerfile", dockerfile.as_bytes())
            .unwrap();
        Image {
            tar: tar.into_inner().unwrap(),
            tag: format!("proofcell-test-step:{mark}"),
        }
    }

    /// The states of the containers of the slow build.
    async fn build_containers(docker: &Docker, mark: &str) -> Vec<String> {
        let filters = std::collections::HashMap::from([(
            "label".to_owned(),
            vec![format!("proofcell-test={mark}")],
        )]);
        let options = bollard::query_parameters::ListContainersOptionsBuilder::default()
            .all(true)
            .filters(&filters)
            .build();
        docker
            .list_containers(Some(options))
            .await
            .unwrap()
            .into_iter()
            .map(|c| c.state.map(|s| s.to_string()).unwrap_or_default())
            .collect()
    }

    fn guard() -> Guard {
        let name = format!("pc-sandbox-build-{}.jsonl", uuid::Uuid::new_v4());
        Guard::new(std::env::temp_dir().join(name))
    }

    type Build = tokio::task::JoinHandle<Result<()>>;

    /// Starts a slow build and waits until its step is running.
    async fn running_build(docker: &Docker, mark: &str, guard: &Guard) -> Build {
        let task = tokio::spawn({
            // Stands in for a slow `npm install`.
            // The install and then the app, as for a real project.
            let context = Context_ {
                app: one_step(&format!("{mark}-app"), "true"),
                deps: Some(one_step(mark, "sleep 90")),
                typescript: false,
                stand_ins: Vec::new(),
                scripted: Vec::new(),
                placeholders: Vec::new(),
                optional: Vec::new(),
                missing: Vec::new(),
                locked: BTreeSet::new(),
                notes: Vec::new(),
            };
            let (docker, guard) = (docker.clone(), guard.clone());
            async move { build(&docker, context, OWNER, &guard, &pc_core::NullSink).await }
        });
        let started = std::time::Instant::now();
        while !build_containers(docker, mark)
            .await
            .iter()
            .any(|s| s == "running")
        {
            assert!(started.elapsed().as_secs() < 60, "the build never ran");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        task
    }

    async fn gone(docker: &Docker, mark: &str) {
        let stopped = std::time::Instant::now();
        loop {
            let left = build_containers(docker, mark).await;
            if left.is_empty() {
                break;
            }
            assert!(stopped.elapsed().as_secs() < 20, "still there: {left:?}");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        println!("build container gone after {:?}", stopped.elapsed());
        forget_layers(docker, mark).await;
    }

    /// Removes the cached layers and images of a test's builds.
    async fn forget_layers(docker: &Docker, mark: &str) {
        let filters = std::collections::HashMap::from([(
            "label".to_owned(),
            vec![format!("proofcell-test={mark}")],
        )]);
        let options = bollard::query_parameters::ListImagesOptionsBuilder::default()
            .all(true)
            .filters(&filters)
            .build();
        for image in docker.list_images(Some(options)).await.unwrap() {
            // The first steps are shared with the builds of other tests. Not queued for the
            // lock, which would hold up every build that comes after.
            let _alone = loop {
                match BUILDS.try_write() {
                    Ok(alone) => break alone,
                    Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
                }
            };
            // A parent cannot go before its child, which takes it along.
            // One with two names goes only when forced.
            let options = RemoveImageOptionsBuilder::default()
                .force(!image.repo_tags.is_empty())
                .build();
            let _ = docker.remove_image(&image.id, Some(options), None).await;
        }
    }

    /// One image, while no other test removes the steps it is built on, as in `build`.
    async fn build_one(docker: &Docker, image: Image, limits: BuildLimits) -> Result<bool> {
        let _building = BUILDS.read().await;
        let sink = pc_core::NullSink;
        build_within(docker, image, &guard(), &sink, limits, "reused").await
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn two_builds_at_once_install_the_same_packages_once() {
        let docker = crate::docker::connect().unwrap();
        let mark = uuid::Uuid::new_v4().simple().to_string();
        let context = |app: &str| Context_ {
            app: one_step(&format!("{mark}-{app}"), "true"),
            deps: Some(one_step(&mark, "sleep 3")),
            typescript: false,
            stand_ins: Vec::new(),
            scripted: Vec::new(),
            placeholders: Vec::new(),
            optional: Vec::new(),
            missing: Vec::new(),
            locked: BTreeSet::new(),
            notes: Vec::new(),
        };
        let sinks = [
            pc_core::MemorySink::default(),
            pc_core::MemorySink::default(),
        ];
        let guard = guard();
        let (first, second) = tokio::join!(
            build(&docker, context("a"), OWNER, &guard, &sinks[0]),
            build(&docker, context("b"), OWNER, &guard, &sinks[1]),
        );
        let logged = sinks.iter().flat_map(|s| s.events());
        let installs = logged.filter(|(_, data)| data.to_string().contains("RUN sleep 3"));
        let installs = installs.count();
        for app in ["a", "b"] {
            forget_layers(&docker, &format!("{mark}-{app}")).await;
        }
        forget_layers(&docker, &mark).await;
        first.unwrap();
        second.unwrap();
        assert_eq!(installs, 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn a_cancelled_build_stops_its_container() {
        let docker = crate::docker::connect().unwrap();
        let mark = uuid::Uuid::new_v4().simple().to_string();
        let task = running_build(&docker, &mark, &guard()).await;
        // What the server does on cancel.
        task.abort();
        let _ = task.await;
        gone(&docker, &mark).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn the_kill_switch_stops_a_build() {
        let docker = crate::docker::connect().unwrap();
        let mark = uuid::Uuid::new_v4().simple().to_string();
        let guard = guard();
        let task = running_build(&docker, &mark, &guard).await;
        guard.engage_kill_switch();
        let result = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("the build went on despite the kill switch")
            .unwrap();
        let error = result.unwrap_err().to_string();
        assert!(error.contains("kill switch"), "{error}");
        gone(&docker, &mark).await;
    }

    async fn try_build(mark: &str, run: &str, limits: BuildLimits) -> Result<bool> {
        let docker = crate::docker::connect().unwrap();
        build_one(&docker, one_step(mark, run), limits).await
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn a_build_over_its_memory_limit_fails() {
        // Stops by itself after 640 MB, should the limit not hold.
        const HUNGRY: &str =
            "node -e \"const a=[];for(let i=0;i<40;i++)a.push(Buffer.alloc(16<<20,1))\"";
        let limits = |memory: i64| BuildLimits {
            memory,
            image: BUILD_LIMITS.image,
        };
        let docker = crate::docker::connect().unwrap();
        let (small, large) = (
            uuid::Uuid::new_v4().simple().to_string(),
            uuid::Uuid::new_v4().simple().to_string(),
        );
        let failed = try_build(&small, HUNGRY, limits(128 << 20)).await;
        let passed = try_build(&large, HUNGRY, limits(1024 << 20)).await;
        forget_layers(&docker, &small).await;
        forget_layers(&docker, &large).await;
        let error = format!("{:#}", failed.unwrap_err());
        assert!(error.contains("137"), "{error}");
        assert!(passed.unwrap(), "the same step passes with room to spare");
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn an_oversized_image_is_removed() {
        let docker = crate::docker::connect().unwrap();
        let base = unpacked_size(&docker, NODE_IMAGE).await.unwrap();
        let limits = BuildLimits {
            memory: BUILD_LIMITS.memory,
            image: base + 20_000_000,
        };
        let mark = uuid::Uuid::new_v4().simple().to_string();
        // Compresses to almost nothing, and counts in full all the same.
        const BIG: &str = "head -c 60000000 /dev/zero > /big";
        let tag = format!("proofcell-test-step:{mark}");
        let built = try_build(&mark, BIG, limits).await;
        let left = exists(&docker, &tag).await;
        // One that was left unmeasured is caught when it would be used again.
        let unmeasured = try_build(&mark, BIG, BUILD_LIMITS).await;
        let limits = BuildLimits {
            memory: BUILD_LIMITS.memory,
            image: base + 20_000_000,
        };
        let reused = try_build(&mark, BIG, limits).await;
        let left_after_reuse = exists(&docker, &tag).await;
        forget_layers(&docker, &mark).await;
        for result in [built, reused] {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("over the limit"), "{error}");
        }
        assert!(unmeasured.unwrap(), "built under the usual limit");
        assert!(!left && !left_after_reuse, "the image was kept");
    }

    /// Builds a project that needs no packages, so no network either.
    async fn build_project(docker: &Docker, owner: ImageOwner<'_>, content: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("server.js"), content).unwrap();
        let wanted = BuildPlan {
            entry: "server.js".into(),
            files: vec!["server.js".into()],
            ..Default::default()
        };
        let sink = pc_core::NullSink;
        let context = context(
            dir.path(),
            &wanted,
            "// preload",
            owner,
            BASE,
            &python::Concessions::default(),
            &sink,
        )
        .unwrap();
        let tag = context.app.tag.clone();
        build(docker, context, owner, &guard(), &sink)
            .await
            .unwrap();
        tag
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn a_projects_old_images_are_pruned_and_all_of_them_removed_on_request() {
        let docker = crate::docker::connect().unwrap();
        let instance = uuid::Uuid::new_v4().to_string();
        let owner = |project| ImageOwner {
            instance: &instance,
            project,
        };
        let other = build_project(&docker, owner("other"), "// other").await;
        let mut tags = Vec::new();
        for n in 0..KEEP_IMAGES + 2 {
            tags.push(build_project(&docker, owner("this"), &format!("// {n}")).await);
            // Images are dated to the second.
            tokio::time::sleep(Duration::from_millis(1100)).await;
        }
        let mut kept = Vec::new();
        for tag in &tags {
            kept.push(exists(&docker, tag).await);
        }
        let removed = remove(&docker, owner("this"), 0, None).await.unwrap();
        let mut left = 0;
        for tag in &tags {
            left += usize::from(exists(&docker, tag).await);
        }
        let other_survived = exists(&docker, &other).await;
        remove(&docker, owner("other"), 0, None).await.unwrap();
        while sweep(&docker).await != Swept::Clean {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        assert_eq!(kept, [false, false, true, true, true, true, true]);
        assert_eq!((removed, left), (KEEP_IMAGES, 0));
        assert!(other_survived, "another project's image was removed");
        assert!(!exists(&docker, &other).await);
    }

    /// Stands in for Docker: `answer` gives status and body for a request line, or nothing at
    /// all, and then the request waits.
    async fn fake_docker(answer: fn(&str) -> Option<(u16, &'static str)>) -> Docker {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut request = vec![0; 4096];
                    let length = stream.read(&mut request).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&request[..length]).into_owned();
                    let Some((status, body)) = answer(request.lines().next().unwrap_or("")) else {
                        return std::future::pending().await;
                    };
                    let head = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json");
                    let length = body.len();
                    let text = format!(
                        "{head}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
                    );
                    let _ = stream.write_all(text.as_bytes()).await;
                });
            }
        });
        Docker::connect_with_http(&address, 60, bollard::API_DEFAULT_VERSION).unwrap()
    }

    /// One after the other in one test, because what is left over is known to the whole process.
    #[tokio::test]
    async fn what_is_left_over_is_never_forgotten() {
        const GONE: &str = r#"{"message":"No such image"}"#;
        let count = |step: &str| left_over().iter().filter(|s| *s == step).count();

        // A sweep is stopped while Docker works, and another came in the meantime: that one
        // must not take it for a build, which would sweep when it ends.
        let (stuck, docker) = (
            fake_docker(|_| None).await,
            fake_docker(|_| Some((404, GONE))).await,
        );
        left_over().extend(["fake-1".to_owned(), "fake-2".to_owned()]);
        let first = tokio::spawn(async move { sweep(&stuck).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        let second = tokio::spawn(async move { sweep(&docker).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        first.abort();
        let second = tokio::time::timeout(Duration::from_secs(20), second).await;
        let left = count("fake-1") + count("fake-2");
        left_over().retain(|s| !s.starts_with("fake-"));
        assert!(second.unwrap().unwrap() == Swept::Clean);
        assert_eq!(left, 0, "the second sweep did not go on with the list");

        // Two images on one step: the first is gone, the second is in use and stays.
        let docker = fake_docker(|request| match request {
            r if r.starts_with("GET") => Some((
                200,
                r#"[{"Id":"fake-app","Created":1,"CreatedBy":"","Tags":null,"Size":0,"Comment":""},
                    {"Id":"fake-3","Created":1,"CreatedBy":"","Tags":null,"Size":0,"Comment":""}]"#,
            )),
            r if r.contains("fake-used") => Some((409, r#"{"message":"in use"}"#)),
            _ => Some((200, "[]")),
        })
        .await;
        discard(&docker, "fake-app").await.unwrap();
        let noted = count("fake-3");
        let refused = discard(&docker, "fake-used").await.is_err();
        let kept = count("fake-3");
        left_over().retain(|s| !s.starts_with("fake-"));
        assert_eq!((noted, refused, kept), (1, true, 1));
    }

    /// Two servers on one machine share the installed packages: one may clear away what the
    /// other has just found there.
    #[tokio::test]
    async fn an_image_that_vanishes_after_it_was_found_is_built_again() {
        let docker = fake_docker(|request| match request {
            r if r.contains("/history") => Some((404, r#"{"message":"No such image"}"#)),
            r if r.starts_with("GET") => Some((200, "{}")),
            _ => Some((500, r#"{"message":"it was asked to build"}"#)),
        })
        .await;
        let image = Image {
            tag: "fake:1".to_owned(),
            tar: Vec::new(),
        };
        let sink = MemorySink::default();
        let built = build_within(&docker, image, &guard(), &sink, BUILD_LIMITS, "reused").await;
        let error = format!("{:#}", built.unwrap_err());
        assert!(error.contains("it was asked to build"), "{error}");
        assert!(!format!("{:?}", sink.events()).contains("reused"));
    }

    /// Every image and step of a test, by the mark its first step carries.
    async fn all_marked(docker: &Docker, mark: &str) -> Vec<String> {
        let labels = vec![format!("proofcell-test={mark}")];
        let filters = HashMap::from([("label".to_owned(), labels)]);
        let options = ListImagesOptionsBuilder::default()
            .all(true)
            .filters(&filters)
            .build();
        let images = docker.list_images(Some(options)).await.unwrap();
        images.into_iter().map(|i| i.id).collect()
    }

    /// Waits until nothing of a test is left. Other tests build at the same time, and what
    /// is left over goes when none does.
    async fn nothing_left(docker: &Docker, mark: &str) {
        let mut tries = 0;
        loop {
            // Listing is slow where many images are, so only once it can be true.
            let left = match sweep(docker).await {
                Swept::Clean => all_marked(docker, mark).await,
                // Not this test's doing, so it does not count.
                Swept::Busy => {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
                Swept::InUse => vec!["still in use".to_owned()],
            };
            if left.is_empty() {
                return;
            }
            tries += 1;
            if tries > 60 {
                forget_layers(docker, mark).await;
                panic!("left behind: {left:?}");
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn a_name_wanted_by_many_at_once_is_given_once() {
        let docker = crate::docker::connect().unwrap();
        let mark = uuid::Uuid::new_v4().simple().to_string();
        let mut ids = Vec::new();
        for n in 0..6 {
            let image = one_step(&mark, &format!("echo {n}"));
            let tag = format!("proofcell-test-many:{mark}-{n}");
            build_one(
                &docker,
                Image {
                    tag: tag.clone(),
                    ..image
                },
                BUILD_LIMITS,
            )
            .await
            .unwrap();
            let found = docker.inspect_image(&tag, None::<InspectImageOptions>);
            ids.push(found.await.unwrap().id.unwrap());
        }
        let mut given = Vec::new();
        for round in 0..10 {
            let tag = format!("proofcell-test-one:{mark}-{round}");
            let all = ids.iter().map(|id| name(&docker, id, &tag));
            let all = futures_util::future::join_all(all).await;
            given.push(all.into_iter().filter(|n| matches!(n, Ok(true))).count());
        }
        forget_layers(&docker, &mark).await;
        assert_eq!(given, [1; 10]);
    }

    /// Two servers on one machine: the locks of one do not hold up the other.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn two_servers_may_build_the_same_image_at_once() {
        let docker = crate::docker::connect().unwrap();
        let mark = uuid::Uuid::new_v4().simple().to_string();
        let image = || marked_app(&mark, OWNER, "// x", "RUN sleep 3\n").app;
        let tag = image().tag;
        let guard = guard();
        let one = || async {
            let _building = BUILDS.read().await;
            let sink = pc_core::NullSink;
            build_within(&docker, image(), &guard, &sink, BUILD_LIMITS, "reused").await
        };
        let (a, b, c) = tokio::join!(one(), one(), one());
        let named = exists(&docker, &tag).await;
        discard(&docker, &tag).await.unwrap();
        nothing_left(&docker, &mark).await;
        let mut built = [a.unwrap(), b.unwrap(), c.unwrap()];
        built.sort();
        assert_eq!((named, built), (true, [false, false, true]));
    }

    /// An app image as the product makes it, marked in its first step.
    fn marked_app(mark: &str, owner: ImageOwner<'_>, content: &str, more: &str) -> Context_ {
        let [from, label] = from_node(BASE);
        let mark_step = format!("LABEL proofcell-test={mark}");
        let mut steps = vec![from, label, mark_step, "WORKDIR /srv".to_owned()];
        steps.extend(NODE_APP_FILES.map(str::to_owned));
        let mut dockerfile = app_steps(steps, "node", owner);
        dockerfile.push_str(more);
        let files = BTreeMap::from([
            ("app/server.js".to_owned(), content.as_bytes().to_vec()),
            ("pc/preload.cjs".to_owned(), mark.as_bytes().to_vec()),
        ]);
        let tar = archive(&files, &dockerfile).unwrap();
        Context_ {
            app: Image {
                tag: format!("proofcell-test-app:{}", hash(&tar)),
                tar,
            },
            deps: None,
            typescript: false,
            stand_ins: Vec::new(),
            scripted: Vec::new(),
            placeholders: Vec::new(),
            optional: Vec::new(),
            missing: Vec::new(),
            locked: BTreeSet::new(),
            notes: Vec::new(),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn removed_images_leave_no_steps_behind() {
        let docker = crate::docker::connect().unwrap();
        let mark = uuid::Uuid::new_v4().simple().to_string();
        let guard = guard();
        let owner = |project| ImageOwner {
            instance: &mark,
            project,
        };
        // The same app in two projects: they share every step but the last.
        for (project, content) in [("a", "// 1"), ("b", "// 1"), ("a", "// 2")] {
            let context = marked_app(&mark, owner(project), content, "");
            build(&docker, context, owner(project), &guard, &pc_core::NullSink)
                .await
                .unwrap();
        }
        let removed = remove(&docker, owner("a"), 0, None).await.unwrap();
        sweep(&docker).await;
        let kept = marked_app(&mark, owner("b"), "// 1", "").app.tag;
        let kept_whole = unpacked_size(&docker, &kept).await.is_ok();
        let rest = remove(&docker, owner("b"), 0, None).await.unwrap();
        nothing_left(&docker, &mark).await;
        assert_eq!((removed, rest), (2, 1));
        assert!(kept_whole, "the other project's image was damaged");
    }

    /// Steps made before `SWEEP_LABEL` existed wait for the user's decision.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn steps_of_earlier_versions_are_never_removed() {
        let docker = crate::docker::connect().unwrap();
        let mark = uuid::Uuid::new_v4().simple().to_string();
        let made = async |name: &str, end: &str| {
            let dockerfile = format!(
                "FROM {NODE_IMAGE}\nLABEL {LABEL}=1 proofcell-test={mark}\nUSER node\n{end}\n"
            );
            let image = Image {
                tar: archive(&BTreeMap::new(), &dockerfile).unwrap(),
                tag: format!("proofcell-test-{name}:{mark}"),
            };
            let tag = image.tag.clone();
            build_one(&docker, image, BUILD_LIMITS).await.unwrap();
            tag
        };
        let below = async |image: &str| under(&docker, image).await.unwrap().unwrap();
        // As an earlier version left them: the image is gone, the steps under it are not.
        let old = made("old", "LABEL a=1").await;
        let old_steps = [below(&old).await, below(&below(&old).await).await];
        let keep = RemoveImageOptionsBuilder::default().noprune(true).build();
        docker.remove_image(&old, Some(keep), None).await.unwrap();
        // The same start, so Docker takes the old steps from its cache.
        let end = format!("LABEL {SWEEP_LABEL}=1\nLABEL b=1");
        let new = made("new", &end).await;
        let new_step = below(&new).await;
        let reused = below(&new_step).await == old_steps[0];

        discard(&docker, &new).await.unwrap();
        while sweep(&docker).await != Swept::Clean {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let new_step_left = exists(&docker, &new_step).await;
        let mut old_left = 0;
        for step in &old_steps {
            old_left += usize::from(exists(&docker, step).await);
        }
        forget_layers(&docker, &mark).await;
        assert!(reused, "nothing was tested");
        assert!(!new_step_left, "the step of this version stayed");
        assert_eq!(old_left, 2, "an old step was removed");
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn a_failed_build_leaves_no_steps_behind() {
        let docker = crate::docker::connect().unwrap();
        let mark = uuid::Uuid::new_v4().simple().to_string();
        let context = marked_app(&mark, OWNER, "// x", "RUN exit 3\n");
        let built = build(&docker, context, OWNER, &guard(), &pc_core::NullSink).await;
        nothing_left(&docker, &mark).await;
        assert!(built.is_err());
    }

    /// Stopped at many moments, as a user would: also between two steps, and while Docker
    /// finishes one that it can no longer tell of.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn a_stopped_build_leaves_no_steps_behind() {
        let docker = crate::docker::connect().unwrap();
        let stopped = (0..16u64).map(|n| {
            let docker = docker.clone();
            async move {
                let mark = uuid::Uuid::new_v4().simple().to_string();
                let context = marked_app(&mark, OWNER, "// x", "RUN sleep 60\n");
                let guard = guard();
                let work = build(&docker, context, OWNER, &guard, &pc_core::NullSink);
                let limit = Duration::from_millis(150 + n * 175);
                assert!(tokio::time::timeout(limit, work).await.is_err());
                mark
            }
        });
        for mark in futures_util::future::join_all(stopped).await {
            nothing_left(&docker, &mark).await;
        }
    }

    #[test]
    fn the_last_step_a_build_made_is_read_from_its_output() {
        let read = |lines: &[&str]| {
            let mut made = Made::default();
            lines.iter().for_each(|line| made.read(line));
            // Not a build that was stopped, so there is nothing to look for.
            made.ended = true;
            made.last.take()
        };
        let cached = [
            "Step 1/3 : LABEL a=1",
            " ---> Using cache",
            " ---> 0c071e8a95b5",
        ];
        assert_eq!(read(&cached), None);
        let ran = [
            "Step 2/3 : RUN echo",
            " ---> Running in d3fbde22f89e",
            " ---> Removed intermediate container d3fbde22f89e",
            " ---> 6f65f35dd1fa",
            "Step 3/3 : RUN exit 3",
            " ---> Running in 144ff43d7fec",
        ];
        let lines = [&cached[..], &ran[..]].concat();
        assert_eq!(read(&lines).as_deref(), Some("6f65f35dd1fa"));
        // What a stopped build told of last, also when an earlier one had made it.
        let mut made = Made::default();
        cached.iter().for_each(|line| made.read(line));
        assert_eq!(made.told.take().as_deref(), Some("0c071e8a95b5"));
    }

    /// An image as `deps_image` or `app_steps` would label it, marked for one test.
    async fn layer(docker: &Docker, mark: &str, from: &str, labels: &str) -> String {
        let dockerfile = format!(
            "FROM {from}\nLABEL {LABEL}=1 {SWEEP_LABEL}=1 proofcell-test={mark}\nLABEL {labels}\n\
             RUN echo '{mark} {labels}' > /mark\n"
        );
        let tag = format!("proofcell-test-layer:{}", hash(dockerfile.as_bytes()));
        let image = Image {
            tar: archive(&BTreeMap::new(), &dockerfile).unwrap(),
            tag: tag.clone(),
        };
        build_one(docker, image, BUILD_LIMITS).await.unwrap();
        // Times of use are told apart to well under this.
        tokio::time::sleep(Duration::from_millis(20)).await;
        tag
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Docker"]
    async fn unused_packages_are_kept_up_to_a_limit_and_needed_ones_always() {
        let docker = crate::docker::connect().unwrap();
        let mark = uuid::Uuid::new_v4().simple().to_string();
        let only = vec![format!("proofcell-test={mark}")];
        let deps = |key: &str| format!("{LAYER_LABEL}=deps {DEPS_LABEL}={mark}-{key}");
        let needed = layer(&docker, &mark, NODE_IMAGE, &deps("needed")).await;
        let app = layer(&docker, &mark, &needed, &format!("{LAYER_LABEL}=app")).await;
        let old = layer(&docker, &mark, NODE_IMAGE, &deps("old")).await;
        let older_but_used = layer(&docker, &mark, NODE_IMAGE, &deps("used")).await;
        let newer = layer(&docker, &mark, NODE_IMAGE, &deps("newer")).await;
        let old_name = older_but_used.clone();
        used(&docker, &older_but_used).await.unwrap();
        // A second time, with the name it then already has.
        used(&docker, &older_but_used).await.unwrap();

        let room = Cache {
            images: 2,
            bytes: i64::MAX,
        };
        let removed = evict(&docker, room, &only).await.unwrap();
        let mut left = Vec::new();
        for tag in [&needed, &app, &old, &older_but_used, &newer] {
            left.push(exists(&docker, tag).await);
        }
        // The same packages installed once more: the earlier image loses its name, and
        // marking the new one must not delete the earlier, which an app may be built on.
        let earlier = docker.inspect_image(&old_name, None::<InspectImageOptions>);
        let earlier = earlier.await.unwrap().id.unwrap();
        let again = layer(&docker, &mark, NODE_IMAGE, &deps("again")).await;
        let (repository, name) = old_name.split_once(':').unwrap();
        let options = TagImageOptionsBuilder::default()
            .repo(repository)
            .tag(name)
            .build();
        docker.tag_image(&again, Some(options)).await.unwrap();
        used(&docker, &old_name).await.unwrap();
        assert!(exists(&docker, &earlier).await, "an image was deleted");

        // No room at all: everything no app image needs goes.
        let none = Cache {
            images: 9,
            bytes: 0,
        };
        let rest = evict(&docker, none, &only).await.unwrap();
        let needed_left = exists(&docker, &needed).await;
        forget_layers(&docker, &mark).await;

        assert_eq!(removed, 1, "{left:?}");
        assert_eq!(left, [true, true, false, true, true]);
        // Each holds only a few bytes beyond the base image, but more than none.
        assert_eq!(rest, 2);
        assert!(
            needed_left,
            "packages an app image is built on were removed"
        );
    }

    #[test]
    fn nothing_but_registry_versions_reaches_the_install() {
        let dir = project();
        for (path, text) in [
            (
                "package.json",
                r#"{"dependencies":{"express":"^5","ghost":"git+https://user:hunter2@x.invalid/g.git"},
                    "overrides":{"qs":"https://x.invalid/qs.tgz","ms":"2.1.3"}}"#,
            ),
            (
                "package-lock.json",
                r#"{"lockfileVersion":3,"packages":{"node_modules/express":{"version":"5.1.0"},"node_modules/qs":{"version":"6.0.0","resolved":"http://10.0.0.1/qs.tgz"}}}"#,
            ),
        ] {
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        let sink = MemorySink::default();
        let built = context(
            dir.path(),
            &plan(&["server.js"]),
            "",
            OWNER,
            BASE,
            &python::Concessions::default(),
            &sink,
        )
        .unwrap();
        let (app, files) = both(&built);
        for (path, text) in app.iter().chain(&files) {
            for bad in ["x.invalid", "hunter2", "10.0.0.1", "ghost\": \"git"] {
                assert!(!text.contains(bad), "{bad} in {path}: {text}");
            }
        }
        assert!(files["deps/package.json"].contains("2.1.3"));
        // Checked before anything is installed.
        let dockerfile = &files["Dockerfile"];
        assert!(
            dockerfile.find("cannot refuse") < dockerfile.find("npm install"),
            "{dockerfile}"
        );
        for flag in ["git", "remote", "file", "directory"] {
            assert!(files["Dockerfile"].contains(&format!("--allow-{flag}=none")));
        }
        let log = format!("{:?}", sink.events());
        assert!(log.contains("refused ghost"), "{log}");
        assert!(log.contains("refused qs in package-lock.json"), "{log}");
        assert!(log.contains("refused the override of qs"), "{log}");
        assert!(!log.contains("hunter2"), "{log}");
    }

    #[test]
    fn a_private_package_that_others_need_stops_the_build() {
        let dir = project();
        let lock = r#"{"lockfileVersion":3,"packages":{
            "node_modules/express":{"version":"5.1.0"},
            "node_modules/a":{"version":"1.0.0","dependencies":{"private":"^1"}},
            "node_modules/private":{"version":"1.0.0","resolved":"https://npm.corp.invalid/p.tgz"}}}"#;
        std::fs::write(dir.path().join("package-lock.json"), lock).unwrap();
        let wanted = plan(&["server.js"]);
        let error = context(
            dir.path(),
            &wanted,
            "",
            OWNER,
            BASE,
            &python::Concessions::default(),
            &pc_core::NullSink,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(error.contains("takes private from outside"), "{error}");
    }

    #[test]
    fn refuses_secrets_and_paths_outside_the_project() {
        let dir = project();
        for bad in [
            ".env",
            "secrets.json",
            "keys/id_rsa",
            "../x.js",
            "/etc/passwd",
            "server.js/../../x",
        ] {
            let wanted = plan(&["server.js", bad]);
            let result = context(
                dir.path(),
                &wanted,
                "",
                OWNER,
                BASE,
                &python::Concessions::default(),
                &pc_core::NullSink,
            );
            assert!(result.is_err(), "{bad} was accepted");
        }
    }
}
