//! The app image. Dependencies are installed here, with network access, from an
//! in-memory build context: no folder of the host is ever mounted.

use crate::docker::{LABEL, NODE_IMAGE};
use anyhow::{Context, Result, bail, ensure};
use bollard::Docker;
use bollard::query_parameters::{BuildImageOptionsBuilder, InspectImageOptions};
use bytes::Bytes;
use futures_util::StreamExt;
use pc_analyzer::npm;
use pc_core::{BuildPlan, EventSink, Guard, GuardError};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const TSX_VERSION: &str = "4.23.16";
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
/// Parts of `package.json` that change how modules load.
const KEPT_KEYS: [&str; 4] = ["name", "version", "type", "imports"];

pub(crate) struct Context_ {
    pub tar: Vec<u8>,
    pub tag: String,
    /// Needs the TypeScript loader.
    pub typescript: bool,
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

fn dockerfile(typescript: bool, has_dependencies: bool) -> String {
    let mut lines = vec![format!("FROM {NODE_IMAGE}"), format!("LABEL {LABEL}=1")];
    if typescript || has_dependencies {
        lines.push(NPM_CAN_REFUSE.to_owned());
    }
    if typescript {
        lines.push("WORKDIR /pc-tools".to_owned());
        lines.push(format!("RUN {NPM_INSTALL} tsx@{TSX_VERSION}"));
    }
    lines.push("WORKDIR /app".to_owned());
    lines.push("COPY deps/ ./".to_owned());
    if has_dependencies {
        lines.push(format!("RUN {NPM_INSTALL} --omit=dev"));
    }
    lines.push("COPY app/ ./".to_owned());
    lines.push("COPY pc/ /pc/".to_owned());
    lines.push("USER node".to_owned());
    lines.join("\n") + "\n"
}

pub(crate) fn context(
    root: &Path,
    plan: &BuildPlan,
    preload: &str,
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
    let wanted: Vec<String> = plan
        .packages
        .iter()
        .filter(|p| !refused.contains_key(*p))
        .cloned()
        .collect();
    let manifest = reduced_manifest(&original, &wanted, sink);
    let has_dependencies = manifest["dependencies"]
        .as_object()
        .is_some_and(|d| !d.is_empty());
    let text = serde_json::to_vec_pretty(&manifest)?;
    entries.insert("deps/package.json".to_owned(), text);

    let mut locked = false;
    // Only the one npm would go by.
    if let Some(name) = npm::LOCKFILES.iter().find(|n| root.join(n).is_file()) {
        // Refuses a lockfile that is a link to somewhere else.
        let lock = read_inside(root, &canonical_root, name)?;
        let cleaned = npm::clean_lockfile(name, &lock);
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
        dockerfile(typescript, has_dependencies).into_bytes(),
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
    guard: &Guard,
    sink: &dyn EventSink,
) -> Result<()> {
    if docker
        .inspect_image(&context.tag, None::<InspectImageOptions>)
        .await
        .is_ok()
    {
        sink.log(
            "build",
            "nothing changed: reusing the image from an earlier run",
        );
        return Ok(());
    }
    // The label is in the Dockerfile; asking the builder for it too adds a step.
    let options = BuildImageOptionsBuilder::default()
        .dockerfile("Dockerfile")
        .t(&context.tag)
        .rm(true)
        .forcerm(true)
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
    docker
        .inspect_image(&context.tag, None::<InspectImageOptions>)
        .await
        .context("the build finished without producing the image")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pc_core::MemorySink;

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
    fn context_holds_only_the_plan_with_a_reduced_manifest_and_stubs() {
        let dir = project();
        let mut wanted = plan(&["server.js"]);
        wanted.stub_modules = vec!["cjs.js".into(), "esm.ts".into()];
        let sink = MemorySink::default();
        let built = context(dir.path(), &wanted, "// preload", &sink).unwrap();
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
        assert!(!files["Dockerfile"].contains("\nENV "));
        assert!(
            sink.events()
                .iter()
                .any(|(_, data)| data.to_string().contains("ghost is not declared"))
        );
        // Same input, same image.
        let again = context(dir.path(), &wanted, "// preload", &sink).unwrap();
        assert_eq!(built.tag, again.tag);
    }

    /// A build whose one step takes long, standing in for a slow `npm install`.
    fn slow_build(mark: &str) -> Context_ {
        let dockerfile = format!(
            "FROM {NODE_IMAGE}\nLABEL {LABEL}=1\nLABEL proofcell-test={mark}\nRUN sleep 90\n"
        );
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(dockerfile.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, "Dockerfile", dockerfile.as_bytes())
            .unwrap();
        Context_ {
            tar: tar.into_inner().unwrap(),
            tag: format!("proofcell-test-slow:{mark}"),
            typescript: false,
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
            let (docker, context, guard) = (docker.clone(), slow_build(mark), guard.clone());
            async move { build(&docker, context, &guard, &pc_core::NullSink).await }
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
        // The steps before the slow one stay as cached layers.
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
        let built = context(dir.path(), &plan(&["server.js"]), "", &sink).unwrap();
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
            let result = context(dir.path(), &wanted, "", &pc_core::NullSink);
            assert!(result.is_err(), "{bad} was accepted");
        }
    }
}
