//! Copies a repository into our workspace. The original is only ever read.

use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};

const SKIP_DIRS: [&str; 4] = ["node_modules", ".git", ".next", "coverage"];
const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 500 * 1024 * 1024;

/// Files that usually hold real credentials. They never enter the workspace.
fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let example = ["example", "sample", "template"]
        .iter()
        .any(|s| name.ends_with(s));
    (name == ".env" || name.starts_with(".env.")) && !example
        || [".pem", ".key", ".p12", ".pfx"]
            .iter()
            .any(|ext| name.ends_with(ext))
        || [
            "id_rsa",
            "id_ed25519",
            ".npmrc",
            ".netrc",
            "credentials.json",
        ]
        .contains(&name.as_str())
}

/// Checks the folder the user picked and returns its absolute path.
pub fn check_source(path: &str, data_dir: &Path) -> Result<PathBuf> {
    let source = std::path::absolute(path.trim()).context("that is not a valid path")?;
    ensure!(source.is_dir(), "{} is not a folder", source.display());
    ensure!(
        source.join("package.json").is_file(),
        "No package.json in {}. Pick the folder that contains it.",
        source.display()
    );
    let data = std::path::absolute(data_dir)?;
    ensure!(
        !source.starts_with(&data),
        "That folder belongs to Proofcell itself"
    );
    Ok(source)
}

/// Copies `source` to `dest`. Returns notes for the user about what was left out.
pub fn copy(source: &Path, dest: &Path, data_dir: &Path) -> Result<Vec<String>> {
    let data = std::path::absolute(data_dir)?;
    let mut secrets = Vec::new();
    let (mut links, mut files, mut bytes) = (0u32, 0usize, 0u64);
    let walk = ignore::WalkBuilder::new(source)
        .standard_filters(false)
        .follow_links(false)
        .filter_entry(move |e| {
            let skipped = e.file_type().is_some_and(|t| t.is_dir())
                && e.file_name()
                    .to_str()
                    .is_some_and(|n| SKIP_DIRS.contains(&n));
            !skipped && e.path() != data
        })
        .build();
    std::fs::create_dir_all(dest)?;
    for entry in walk {
        let entry = entry?;
        let rel = entry.path().strip_prefix(source)?;
        let Some(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            std::fs::create_dir_all(dest.join(rel))?;
        } else if !kind.is_file() {
            links += 1; // A link could lead outside the project.
        } else if entry.file_name().to_str().is_some_and(is_secret) {
            secrets.push(rel.to_string_lossy().replace('\\', "/"));
        } else {
            files += 1;
            bytes += std::fs::copy(entry.path(), dest.join(rel))
                .with_context(|| format!("copy {}", rel.display()))?;
            if files > MAX_FILES || bytes > MAX_BYTES {
                bail!(
                    "This folder is too large (limit: {MAX_FILES} files, 500 MB without node_modules)"
                );
            }
        }
    }
    let mut notes = Vec::new();
    if !secrets.is_empty() {
        secrets.sort();
        notes.push(format!(
            "Not copied, because they may hold real secrets: {}",
            secrets.join(", ")
        ));
    }
    if links > 0 {
        notes.push(format!("Not copied: {links} symbolic links"));
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn copies_sources_but_no_secrets_or_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dest) = (dir.path().join("src"), dir.path().join("dest"));
        for d in ["routes", "node_modules/x", ".git"] {
            fs::create_dir_all(src.join(d)).unwrap();
        }
        for f in [
            "package.json",
            "routes/a.js",
            ".env",
            ".env.local",
            ".env.example",
            "server.key",
            "node_modules/x/i.js",
            ".git/config",
        ] {
            fs::write(src.join(f), "x").unwrap();
        }
        let notes = copy(&src, &dest, &dir.path().join("data")).unwrap();
        for kept in ["package.json", "routes/a.js", ".env.example"] {
            assert!(dest.join(kept).is_file(), "{kept} should be copied");
        }
        for left in [".env", ".env.local", "server.key", "node_modules", ".git"] {
            assert!(!dest.join(left).exists(), "{left} must not be copied");
        }
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains(".env, .env.local, server.key"));
        assert!(src.join(".env").is_file(), "the original stays as it was");
    }

    #[test]
    fn refuses_folders_that_cannot_work() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        let data = dir.path().join("data");
        assert!(check_source(path, &data).is_err(), "no package.json");
        fs::write(dir.path().join("package.json"), "{}").unwrap();
        assert!(check_source(path, &data).is_ok());
        assert!(
            check_source(path, dir.path()).is_err(),
            "inside our own data"
        );
        assert!(check_source(&format!("{path}/nope"), &data).is_err());
    }
}
