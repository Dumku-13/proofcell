//! The app image. Dependencies are installed here, with network access, from an
//! in-memory build context: no folder of the host is ever mounted.

use crate::docker::{INSTANCE_LABEL, LABEL, NODE_IMAGE, PROJECT_LABEL};
use anyhow::{Context, Result, bail, ensure};
use bollard::Docker;
use bollard::query_parameters::{
    BuildImageOptionsBuilder, InspectImageOptions, ListImagesOptionsBuilder,
    RemoveImageOptionsBuilder,
};
use bytes::Bytes;
use futures_util::StreamExt;
use pc_analyzer::npm;
use pc_core::{BuildPlan, EventSink, Guard, GuardError};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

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
const MAX_CONTEXT_BYTES: usize = 200 * 1024 * 1024;
const MAX_REFUSALS_LOGGED: usize = 30;
/// How many images of one project are kept, so that going back to an endpoint is quick.
const KEEP_IMAGES: usize = 5;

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

pub(crate) struct Context_ {
    pub tar: Vec<u8>,
    pub tag: String,
    /// Needs the TypeScript loader.
    pub typescript: bool,
    /// Packages replaced by a stand-in.
    pub stand_ins: Vec<&'static str>,
    /// Packages whose install script is not run and which have no stand-in.
    pub scripted: Vec<String>,
    /// Files created empty.
    pub placeholders: Vec<String>,
}

/// A path from the plan that is safe to copy: relative and inside the project.
fn checked(path: &str) -> Result<PathBuf> {
    let path_buf = PathBuf::from(path);
    ensure!(
        !path.is_empty()
            && path_buf
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
        "refusing to copy {path:?}: not a plain relative path"
    );
    // The analyzer's rule again, in case a plan did not come from it.
    ensure!(
        !pc_analyzer::is_secret(path),
        "refusing to copy {path:?}: it looks like a secret"
    );
    Ok(path_buf)
}

fn read_inside(root: &Path, canonical_root: &Path, path: &str) -> Result<Vec<u8>> {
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

fn dockerfile(
    typescript: bool,
    has_dependencies: bool,
    stand_ins: &[&str],
    owner: ImageOwner<'_>,
) -> String {
    let mut lines = vec![format!("FROM {NODE_IMAGE}"), format!("LABEL {LABEL}=1")];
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
    lines.push("COPY deps/ ./".to_owned());
    if has_dependencies {
        lines.push(format!("RUN {NPM_INSTALL} --omit=dev"));
        // Also copies another package brought along, at any depth.
        lines.extend(stand_ins.iter().map(|name| {
            format!("RUN find . -type d -path '*/node_modules/{name}' -prune -exec rm -rf {{}} +")
        }));
    }
    if !stand_ins.is_empty() {
        lines.push("COPY mocks/ ./node_modules/".to_owned());
    }
    lines.push("COPY app/ ./".to_owned());
    lines.push("COPY pc/ /pc/".to_owned());
    lines.push("USER node".to_owned());
    // Last, so that the layers before it are shared and only this one is the project's.
    lines.push(format!(
        "LABEL {INSTANCE_LABEL}={} {PROJECT_LABEL}={}",
        owner.instance, owner.project
    ));
    lines.join("\n") + "\n"
}

pub(crate) fn context(
    root: &Path,
    plan: &BuildPlan,
    preload: &str,
    owner: ImageOwner<'_>,
    sink: &dyn EventSink,
) -> Result<Context_> {
    let canonical_root = root
        .canonicalize()
        .with_context(|| format!("no project folder at {}", root.display()))?;
    let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for path in &plan.files {
        // Our own manifest replaces the root one; installs never come from the project.
        if path == "package.json"
            || npm::LOCKFILES.contains(&path.as_str())
            || path.split('/').any(|p| p == "node_modules")
        {
            continue;
        }
        let data = read_inside(root, &canonical_root, path)?;
        entries.insert(format!("app/{path}"), data);
    }
    for path in &plan.stub_modules {
        checked(path)?;
        entries.insert(format!("app/{path}"), stub_for(root, path)?.into_bytes());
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
        sink.log("build", &format!("{path} is {}", pc_analyzer::PLACEHOLDER));
        entries.insert(format!("app/{path}"), Vec::new());
        placeholders.push(path.clone());
    }
    let entry = checked(&plan.entry)?;
    ensure!(
        entries.contains_key(&format!("app/{}", plan.entry)),
        "the entry file {} is not among the planned files",
        entry.display()
    );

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
    let lockfile = npm::LOCKFILES.iter().find(|n| root.join(n).is_file());
    // Refuses a lockfile that is a link to somewhere else.
    let lock = lockfile
        .map(|name| read_inside(root, &canonical_root, name))
        .transpose()?;
    let locked_names = lock.as_deref().map(locked_packages).unwrap_or_default();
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
    if plan.files.iter().any(|f| f == "package.json") {
        let own = serde_json::to_vec_pretty(&own_manifest(&original, &refused))?;
        entries.insert("app/package.json".to_owned(), own);
    }
    let manifest = reduced_manifest(&original, &wanted, sink);
    let has_dependencies = manifest["dependencies"]
        .as_object()
        .is_some_and(|d| !d.is_empty());
    let text = serde_json::to_vec_pretty(&manifest)?;
    entries.insert("deps/package.json".to_owned(), text);

    let mut locked = false;
    // Only the one npm would go by.
    if let (Some(name), Some(lock)) = (lockfile, lock) {
        let cleaned = npm::clean_project_lockfile(root, name, &lock);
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
            Some(lock) => {
                if *name != "yarn.lock" {
                    warn_about_scripts(&lock, &wanted, sink);
                }
                entries.insert(format!("deps/{name}"), lock);
                locked = true;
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
            "warning: no npm or yarn lockfile, so versions come from the ranges in package.json",
        );
    }

    entries.insert("pc/preload.cjs".to_owned(), preload.as_bytes().to_vec());
    let typescript = plan.files.iter().any(|f| is_typescript(f));
    entries.insert(
        "Dockerfile".to_owned(),
        dockerfile(typescript, has_dependencies, &stand_ins, owner).into_bytes(),
    );

    let size: usize = entries.values().map(Vec::len).sum();
    if size > MAX_CONTEXT_BYTES {
        bail!("the files for this sandbox are {size} bytes, over the {MAX_CONTEXT_BYTES} limit");
    }

    // Fixed metadata, so equal content gives an equal archive and a reused image.
    let mut tar = tar::Builder::new(Vec::new());
    for (path, data) in &entries {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        tar.append_data(&mut header, path, data.as_slice())?;
    }
    let tar = tar.into_inner()?;
    let hash: String = Sha256::digest(&tar)
        .iter()
        .take(10)
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(Context_ {
        tar,
        tag: format!("proofcell-app:{hash}"),
        typescript,
        stand_ins,
        scripted,
        placeholders,
    })
}

/// How soon a build notices the kill switch.
const KILL_POLL: Duration = Duration::from_millis(200);

/// Builds the image unless one with the same content already exists. Dropping this future,
/// or the kill switch, closes the connection, on which Docker stops the step that is
/// running and removes its container.
pub(crate) async fn build(
    docker: &Docker,
    context: Context_,
    owner: ImageOwner<'_>,
    guard: &Guard,
    sink: &dyn EventSink,
) -> Result<()> {
    let tag = context.tag.clone();
    if build_within(docker, context, guard, sink, BUILD_LIMITS).await? {
        // An image in use cannot be removed; it goes with a later build.
        if let Err(error) = remove(docker, owner, KEEP_IMAGES, Some(&tag)).await {
            sink.log("build", &format!("old images were kept: {error:#}"));
        }
    }
    Ok(())
}

/// Removes a project's images, newest last, leaving `keep` of them including `current`.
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
    let force = RemoveImageOptionsBuilder::default().force(true).build();
    let (mut removed, mut failed) = (0, None);
    for image in images.into_iter().skip(keep) {
        match docker
            .remove_image(&image.id, Some(force.clone()), None)
            .await
        {
            Ok(_) => removed += 1,
            // Gone along with an image that was built on it.
            Err(bollard::errors::Error::DockerResponseServerError {
                status_code: 404, ..
            }) => {}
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
        let force = RemoveImageOptionsBuilder::default().force(true).build();
        docker
            .remove_image(tag, Some(force), None)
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

/// Whether a new image was built.
async fn build_within(
    docker: &Docker,
    context: Context_,
    guard: &Guard,
    sink: &dyn EventSink,
    limits: BuildLimits,
) -> Result<bool> {
    if docker
        .inspect_image(&context.tag, None::<InspectImageOptions>)
        .await
        .is_ok()
    {
        // Measured again: a build that was stopped may have left it unmeasured.
        check_size(docker, &context.tag, limits.image).await?;
        sink.log(
            "build",
            "nothing changed: reusing the image from an earlier run",
        );
        return Ok(false);
    }
    // The label is in the Dockerfile; asking the builder for it too adds a step.
    let options = BuildImageOptionsBuilder::default()
        .dockerfile("Dockerfile")
        .t(&context.tag)
        .rm(true)
        .forcerm(true)
        .memory(limits.memory)
        // Equal to the memory limit: no swap on top.
        .memswap(limits.memory)
        .build();
    let body = bollard::body_full(Bytes::from(context.tar));
    let mut stream = docker.build_image(options, None, Some(body));
    let mut recent: Vec<String> = Vec::new();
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
            break;
        };
        let step =
            step.map_err(|e| anyhow::anyhow!("image build failed: {e}\n{}", recent.join("\n")))?;
        if let Some(error) = step.error_detail.and_then(|e| e.message) {
            bail!("image build failed: {error}\n{}", recent.join("\n"));
        }
        for line in step.stream.iter().flat_map(|s| s.lines()) {
            if !line.trim().is_empty() {
                sink.log("build", line);
                recent.push(line.to_owned());
                if recent.len() > 20 {
                    recent.remove(0);
                }
            }
        }
    }
    check_size(docker, &context.tag, limits.image).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pc_core::MemorySink;

    const OWNER: ImageOwner<'static> = ImageOwner {
        instance: "i-1",
        project: "p-1",
    };

    fn plan(files: &[&str]) -> BuildPlan {
        BuildPlan {
            entry: "server.js".into(),
            files: files.iter().map(|f| (*f).to_owned()).collect(),
            packages: vec!["express".into(), "ghost".into()],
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
        let built = context(dir.path(), &wanted, "// preload", OWNER, &sink).unwrap();
        let files = entries(&built.tar);
        assert_eq!(
            files.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "Dockerfile",
                "app/cjs.js",
                "app/esm.ts",
                "app/server.js",
                "deps/package.json",
                "pc/preload.cjs",
            ]
        );
        assert!(files["app/cjs.js"].starts_with("module.exports"));
        assert!(files["app/esm.ts"].starts_with("import express"));
        let manifest = &files["deps/package.json"];
        assert!(manifest.contains("express") && !manifest.contains("other"));
        assert!(!manifest.contains("postinstall"));
        assert!(files["Dockerfile"].contains("--ignore-scripts"));
        assert!(
            files["Dockerfile"].ends_with("LABEL proofcell.instance=i-1 proofcell.project=p-1\n")
        );
        assert!(!files["Dockerfile"].contains("\nENV "));
        assert!(
            sink.events()
                .iter()
                .any(|(_, data)| data.to_string().contains("ghost is not declared"))
        );
        // Same input, same image.
        let again = context(dir.path(), &wanted, "// preload", OWNER, &sink).unwrap();
        assert_eq!(built.tag, again.tag);
    }

    #[test]
    fn sqlite3_is_replaced_by_a_stand_in_and_other_install_scripts_are_noted() {
        let dir = project();
        let manifest = r#"{"dependencies":{"sqlite3":"^5","bcrypt":"^5","express":"^5"}}"#;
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
        let built = context(dir.path(), &wanted, "", OWNER, &sink).unwrap();
        assert_eq!(built.stand_ins, ["sqlite3"]);
        assert_eq!(built.scripted, ["bcrypt"]);
        let files = entries(&built.tar);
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
    fn placeholders_are_created_empty_and_never_replace_a_file() {
        let dir = project();
        let mut wanted = plan(&["server.js"]);
        wanted.placeholders = vec![
            "dist/index.html".into(),
            "server.js".into(),
            // In the project, but not in the plan: still not made up.
            "cjs.js".into(),
        ];
        let sink = MemorySink::default();
        let built = context(dir.path(), &wanted, "", OWNER, &sink).unwrap();
        assert_eq!(built.placeholders, ["dist/index.html"]);
        let files = entries(&built.tar);
        assert_eq!(files["app/dist/index.html"], "");
        assert_eq!(files["app/server.js"], "require('express')");
        assert!(!files.contains_key("app/cjs.js"));
        let log = format!("{:?}", sink.events());
        assert!(log.contains("dist/index.html is an empty file"), "{log}");
        for bad in ["../x.js", ".env", "node_modules/x/index.js", "/etc/x"] {
            wanted.placeholders = vec![bad.into()];
            let result = context(dir.path(), &wanted, "", OWNER, &sink);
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
    fn one_step(mark: &str, run: &str) -> Context_ {
        let dockerfile =
            format!("FROM {NODE_IMAGE}\nLABEL {LABEL}=1\nLABEL proofcell-test={mark}\nRUN {run}\n");
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(dockerfile.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, "Dockerfile", dockerfile.as_bytes())
            .unwrap();
        Context_ {
            tar: tar.into_inner().unwrap(),
            tag: format!("proofcell-test-step:{mark}"),
            typescript: false,
            stand_ins: Vec::new(),
            scripted: Vec::new(),
            placeholders: Vec::new(),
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
            let context = one_step(mark, "sleep 90");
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
            // A parent cannot go before its child, which takes it along.
            let options = None::<bollard::query_parameters::RemoveImageOptions>;
            let _ = docker.remove_image(&image.id, options, None).await;
        }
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
        let context = one_step(mark, run);
        build_within(&docker, context, &guard(), &pc_core::NullSink, limits).await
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
        let context = context(dir.path(), &wanted, "// preload", owner, &sink).unwrap();
        let tag = context.tag.clone();
        build(docker, context, owner, &guard(), &sink)
            .await
            .unwrap();
        tag
    }

    async fn exists(docker: &Docker, tag: &str) -> bool {
        docker
            .inspect_image(tag, None::<InspectImageOptions>)
            .await
            .is_ok()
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

        assert_eq!(kept, [false, false, true, true, true, true, true]);
        assert_eq!((removed, left), (KEEP_IMAGES, 0));
        assert!(other_survived, "another project's image was removed");
        assert!(!exists(&docker, &other).await);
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
                r#"{"lockfileVersion":3,"packages":{"node_modules/qs":{"version":"6.0.0","resolved":"http://10.0.0.1/qs.tgz"}}}"#,
            ),
        ] {
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        let sink = MemorySink::default();
        let built = context(dir.path(), &plan(&["server.js"]), "", OWNER, &sink).unwrap();
        let files = entries(&built.tar);
        for (path, text) in &files {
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
            "node_modules/a":{"version":"1.0.0","dependencies":{"private":"^1"}},
            "node_modules/private":{"version":"1.0.0","resolved":"https://npm.corp.invalid/p.tgz"}}}"#;
        std::fs::write(dir.path().join("package-lock.json"), lock).unwrap();
        let wanted = plan(&["server.js"]);
        let error = context(dir.path(), &wanted, "", OWNER, &pc_core::NullSink)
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
            let result = context(dir.path(), &wanted, "", OWNER, &pc_core::NullSink);
            assert!(result.is_err(), "{bad} was accepted");
        }
    }
}
