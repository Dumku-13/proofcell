//! Semgrep with Proofcell's own rules (`crates/pc-scanners/rules`), offline.
//!
//! [`job`] says what to run over which files, the server runs it in a container without a
//! network, and [`read`] turns the answer into findings. A file Semgrep did not fully check
//! is named in `skipped`; it never reads as checked and clean.

mod python;
mod read;
#[cfg(test)]
mod tests;

pub use read::{last_words, read};

use crate::statics::{looks_like_utf16, relative_lossy};
use pc_core::Stack;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// Name, version and digest.
pub const IMAGE: &str = "semgrep/semgrep:1.190.0-nonroot@sha256:450e7629f8bf35e13a25f1a0824c8cfebdebd08e7325823d8ac2cc8be189de45";
pub const DOWNLOAD_MB: u32 = 449;

const JAVASCRIPT_RULES: &str = include_str!("../../rules/javascript.yaml");
const PYTHON_RULES: &str = include_str!("../../rules/python.yaml");
/// Where the project's files are, inside the job.
const CODE: &str = "code/";
/// Semgrep knows TypeScript by `.ts`, not by these; they are given one more ending.
const RENAMED: [&str; 2] = [".cts", ".mts"];
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MEMORY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(600);

/// One run of Semgrep over a copy of a project.
#[derive(Debug, Clone)]
pub struct Job {
    pub command: Vec<String>,
    /// The rules and the project's source files, by their path in the working folder.
    pub files: Vec<(String, Vec<u8>)>,
    pub env: BTreeMap<String, String>,
    pub memory_bytes: u64,
    pub timeout: Duration,
    stack: Stack,
    /// Source files that are not in the job, and why.
    skipped: Vec<(String, String)>,
}

impl Job {
    /// The project's files in the job, by their path in the project.
    fn sources(&self) -> impl Iterator<Item = (String, &[u8])> {
        self.files.iter().filter_map(|(path, bytes)| {
            let path = path.strip_prefix(CODE)?;
            (path != ".semgrepignore").then(|| (project_path(path), bytes.as_slice()))
        })
    }
}

/// The path in the project of a path in the job's code folder.
fn project_path(path: &str) -> String {
    let original = path
        .strip_suffix(".ts")
        .filter(|rest| RENAMED.iter().any(|e| rest.ends_with(e)));
    original.unwrap_or(path).to_owned()
}

/// What to run for the project at `root`. Reads files only.
pub fn job(root: &Path, stack: Stack) -> anyhow::Result<Job> {
    anyhow::ensure!(root.is_dir(), "{} is not a folder", root.display());
    let mut skipped = Vec::new();
    let paths = match stack {
        Stack::Express => {
            for path in pc_js::oversized_files(root) {
                skipped.push((path, "it is over 1 MiB".into()));
            }
            pc_js::source_files(root)
        }
        Stack::Fastapi => python_files(root, &mut skipped),
    };
    let mut sources = Vec::new();
    for path in paths {
        // The sandbox refuses to copy such a file, and would refuse the whole job with it.
        if pc_analyzer::is_secret(&path) {
            skipped.push((
                path,
                "it looks like a file of secrets and is not copied".into(),
            ));
            continue;
        }
        match std::fs::read(root.join(&path)) {
            Ok(bytes) if looks_like_utf16(&bytes) => {
                skipped.push((path, "it looks like UTF-16, not UTF-8".into()));
            }
            Ok(bytes) => sources.push((path, bytes)),
            Err(e) => skipped.push((path, format!("could not read it: {e}"))),
        }
    }
    anyhow::ensure!(!sources.is_empty(), "there is no source file to check");

    let (name, rules) = match stack {
        Stack::Express => ("rules/javascript.yaml", JAVASCRIPT_RULES.to_owned()),
        Stack::Fastapi => {
            let texts: Vec<_> = sources
                .iter()
                .map(|(_, bytes)| String::from_utf8_lossy(bytes))
                .collect();
            let mut aliases = python::dependency_aliases(texts.iter().map(AsRef::as_ref));
            // The rules need one name to leave out, also when the project has none.
            aliases.push("__no_alias__".into());
            (
                "rules/python.yaml",
                PYTHON_RULES.replace("__ALIASES__", &aliases.join("|")),
            )
        }
    };
    let mut files = vec![
        (name.to_owned(), rules.into_bytes()),
        // Replaces Semgrep's own list of what to leave out, which has `tests/` and `vendor/`.
        (
            format!("{CODE}.semgrepignore"),
            b"# Proofcell leaves nothing out.\n".to_vec(),
        ),
    ];
    for (path, bytes) in sources {
        let ending = if RENAMED.iter().any(|e| path.ends_with(e)) {
            ".ts"
        } else {
            ""
        };
        files.push((format!("{CODE}{path}{ending}"), bytes));
    }
    let command = [
        "semgrep",
        "scan",
        "--config",
        "rules",
        "--json",
        "--metrics=off",
        "--disable-version-check",
        "--no-git-ignore",
        // A comment in the project must not silence a rule.
        "--disable-nosem",
        "--jobs",
        "2",
        "--timeout",
        "30",
        "--timeout-threshold",
        "3",
        "--max-memory",
        "1500",
        "--max-target-bytes",
        "2000000",
        "code",
    ];
    let env = [
        ("SEMGREP_SEND_METRICS", "off"),
        ("SEMGREP_ENABLE_VERSION_CHECK", "0"),
    ];
    Ok(Job {
        command: command.map(str::to_owned).to_vec(),
        files,
        env: env.map(|(k, v)| (k.to_owned(), v.to_owned())).into(),
        memory_bytes: MEMORY_BYTES,
        timeout: TIMEOUT,
        stack,
        skipped,
    })
}

/// The project's own Python files, sorted. What cannot be taken is added to `skipped`.
fn python_files(root: &Path, skipped: &mut Vec<(String, String)>) -> Vec<String> {
    let mut out = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) => {
                let reason = format!("could not list this folder: {e}");
                skipped.push((relative_lossy(root, &folder), reason));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    let reason = format!("could not read an entry in this folder: {e}");
                    skipped.push((relative_lossy(root, &folder), reason));
                    continue;
                }
            };
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            // Links are not followed: what they point at may be outside the project.
            let Ok(kind) = entry.file_type() else {
                let reason = "could not tell what kind of entry this is".into();
                skipped.push((relative_lossy(root, &path), reason));
                continue;
            };
            if kind.is_dir() {
                let left_out = pc_analyzer::PYTHON_SKIP_DIRS.contains(&name.as_str())
                    || matches!(name.as_str(), "node_modules" | ".git");
                if !left_out {
                    folders.push(path);
                }
                continue;
            }
            if !kind.is_file() || !name.ends_with(".py") {
                continue;
            }
            match (pc_js::relative(root, &path), entry.metadata()) {
                (Some(path), Ok(meta)) if meta.len() <= MAX_FILE_BYTES => out.push(path),
                (Some(path), Ok(_)) => skipped.push((path, "it is over 1 MiB".into())),
                _ => skipped.push((
                    relative_lossy(root, &path),
                    "its path or size could not be read".into(),
                )),
            }
        }
    }
    out.sort();
    out
}
