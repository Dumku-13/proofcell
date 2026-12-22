//! Copies a repository into our workspace. The original is only ever read.

use anyhow::{Context, Result, ensure};
use std::io::Read;
use std::path::{Path, PathBuf};

const SKIP_DIRS: [&str; 4] = ["node_modules", ".git", ".next", "coverage"];
const MAX_ENTRIES: usize = 20_000;
const MAX_BYTES: u64 = 500 * 1024 * 1024;
const TOO_LARGE: &str =
    "This folder is too large (limit: 20,000 files, 500 MB without node_modules)";

const SECRET_DIRS: [&str; 6] = [".aws", ".ssh", ".docker", ".gnupg", ".azure", ".kube"];

/// Files that usually hold real credentials. They never enter the workspace.
fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if [".example", ".sample", ".template"]
        .iter()
        .any(|s| name.ends_with(s))
    {
        return false;
    }
    const EXACT: [&str; 11] = [
        ".npmrc",
        ".yarnrc",
        ".yarnrc.yml",
        ".netrc",
        "_netrc",
        ".git-credentials",
        ".pgpass",
        ".htpasswd",
        "credentials",
        "credentials.json",
        "secrets.json",
    ];
    name.starts_with(".env")
        || [
            ".env",
            ".pem",
            ".key",
            ".p12",
            ".pfx",
            ".jks",
            ".keystore",
            ".ppk",
            ".kdbx",
        ]
        .iter()
        .any(|ext| name.ends_with(ext))
        || ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"]
            .iter()
            .any(|k| name.starts_with(k))
        || EXACT.contains(&name.as_str())
        || (name.ends_with(".json")
            && ["service-account", "service_account", "serviceaccount"]
                .iter()
                .any(|k| name.contains(k)))
}

/// Turns user input into an absolute path on a local drive. Network and device paths are
/// refused before Windows sees them: merely opening `\\host\share` sends credentials there.
pub fn local_path(path: &str) -> Result<PathBuf> {
    let path = path.trim();
    let slashes = path.replace('/', "\\");
    ensure!(
        !slashes.starts_with("\\\\"),
        "Network and device paths are not supported"
    );
    let full = std::path::absolute(path).context("that is not a valid path")?;
    #[cfg(windows)]
    ensure!(
        matches!(
            full.components().next(),
            Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_))
        ),
        "Network and device paths are not supported"
    );
    Ok(full)
}

/// Checks the folder the user picked and returns its absolute path.
pub fn check_source(path: &str, data_dir: &Path) -> Result<PathBuf> {
    let source = local_path(path)?;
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
    let (mut links, mut entries, mut bytes) = (0u32, 0usize, 0u64);
    let walk = ignore::WalkBuilder::new(source)
        .standard_filters(false)
        .follow_links(false)
        .filter_entry(move |e| {
            let skipped = e.file_type().is_some_and(|t| t.is_dir())
                && e.file_name()
                    .to_str()
                    .is_some_and(|n| SKIP_DIRS.contains(&n) || SECRET_DIRS.contains(&n));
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
        entries += 1;
        ensure!(entries <= MAX_ENTRIES, "{TOO_LARGE}");
        if kind.is_dir() {
            std::fs::create_dir_all(dest.join(rel))?;
        } else if !kind.is_file() {
            links += 1; // A link could lead outside the project.
        } else if entry.file_name().to_str().is_some_and(is_secret) {
            secrets.push(rel.to_string_lossy().replace('\\', "/"));
        } else {
            let left = MAX_BYTES - bytes;
            // Checked before and enforced while copying: the size can change in between.
            ensure!(entry.metadata()?.len() <= left, "{TOO_LARGE}");
            let copied = (|| {
                let mut from = std::fs::File::open(entry.path())?.take(left + 1);
                std::io::copy(&mut from, &mut std::fs::File::create(dest.join(rel))?)
            })()
            .with_context(|| format!("copy {}", rel.display()))?;
            ensure!(copied <= left, "{TOO_LARGE}");
            bytes += copied;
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
        for d in ["routes", "node_modules/x", ".git", ".ssh"] {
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
            ".ssh/config",
        ] {
            fs::write(src.join(f), "x").unwrap();
        }
        let notes = copy(&src, &dest, &dir.path().join("data")).unwrap();
        for kept in ["package.json", "routes/a.js", ".env.example"] {
            assert!(dest.join(kept).is_file(), "{kept} should be copied");
        }
        for left in [
            ".env",
            ".env.local",
            "server.key",
            "node_modules",
            ".git",
            ".ssh",
        ] {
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

    #[test]
    fn knows_secret_files_by_name() {
        for name in [
            ".env",
            ".ENV.production",
            "prod.env",
            ".envrc",
            "id_ed25519",
            ".pgpass",
            "my-service-account.json",
        ] {
            assert!(is_secret(name), "{name}");
        }
        for name in [
            ".env.example",
            "environment.js",
            "keys.js",
            "credentials.js",
            "monkey.ts",
        ] {
            assert!(!is_secret(name), "{name}");
        }
    }

    #[test]
    fn refuses_network_and_device_paths() {
        for path in [
            r"\\evil\share",
            "//evil/share",
            r"\\?\UNC\evil\share",
            r"\\.\pipe\x",
            r" \\evil\x",
        ] {
            assert!(local_path(path).is_err(), "{path}");
        }
        assert!(local_path(std::env::temp_dir().to_str().unwrap()).is_ok());
    }
}
