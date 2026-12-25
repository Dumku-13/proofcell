//! Copies a repository into our workspace. The original is only ever read.

use anyhow::{Context, Result, ensure};
use pc_analyzer::{is_plain_file, is_python_leftover};
use std::io::Read;
use std::path::{Path, PathBuf};

const SKIP_DIRS: [&str; 4] = ["node_modules", ".git", ".next", "coverage"];

/// Shown in the folder picker, so it only looks at what is in the folder itself.
pub fn looks_like_a_project(dir: &Path) -> bool {
    [
        "package.json",
        "requirements.txt",
        "pyproject.toml",
        "Pipfile",
    ]
    .iter()
    .any(|f| is_plain_file(&dir.join(f)))
}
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
    const EXACT: [&str; 15] = [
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
        ".pypirc",
        "pip.conf",
        "pip.ini",
        "secrets.toml",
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
        pc_analyzer::stack(&source).is_some(),
        "No Express or FastAPI project in {}. Pick the folder with its package.json, \
         requirements.txt or pyproject.toml.",
        source.display()
    );
    let data = std::path::absolute(data_dir)?;
    ensure!(
        !source.starts_with(&data),
        "That folder belongs to Proofcell itself"
    );
    Ok(source)
}

/// Puts the registry addresses of the project's `.npmrc` into the copy, without tokens:
/// without them, packages of a private registry would pass for public ones. A file that
/// cannot be read leaves settings under which nothing counts as public. The copy always
/// has the file: one without it was made before we kept these, and says nothing.
fn copy_registries(source: &Path, dest: &Path) -> Result<bool> {
    let path = source.join(".npmrc");
    let read = |kind: std::fs::Metadata| -> Result<String> {
        ensure!(kind.is_file() && kind.len() <= 1024 * 1024, "not a file");
        let mut bytes = Vec::new();
        std::fs::File::open(&path)?
            .take(1024 * 1024)
            .read_to_end(&mut bytes)?;
        Ok(pc_analyzer::npm::registry_settings(
            &String::from_utf8_lossy(&bytes),
        ))
    };
    let settings = match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        found => Some(found.map_err(Into::into).and_then(read)),
    };
    let present = settings.is_some();
    let settings = settings
        .unwrap_or_else(|| Ok(String::new()))
        .unwrap_or_else(|_| "registry=https://unreadable.invalid/\n".into());
    let kept = format!("# Written by Proofcell: registry addresses only.\n{settings}");
    std::fs::write(dest.join(".npmrc"), kept)?;
    Ok(present)
}

fn is_pip_settings(name: &str) -> bool {
    ["pip.conf", "pip.ini"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// Keeps in the copy that a `pip.conf` or `pip.ini` names another index than pypi.org, and
/// nothing else of it: without that, private packages would pass for public ones, and their
/// names would go to pypi.org. A file that cannot be read counts as one that does.
fn copy_pip_index(from: &Path, to: &Path) -> Result<()> {
    let read = || -> Result<bool> {
        let kind = from.symlink_metadata()?;
        ensure!(kind.is_file() && kind.len() <= 1024 * 1024, "not a file");
        let mut bytes = Vec::new();
        std::fs::File::open(from)?
            .take(1024 * 1024)
            .read_to_end(&mut bytes)?;
        let text = String::from_utf8(bytes)?;
        Ok(pc_analyzer::pypi::pip_uses_another_index(&text))
    };
    if read().unwrap_or(true) {
        let kept = "# Written by Proofcell: this project uses another index than pypi.org.\n\
                    [global]\nindex-url = https://another-index.invalid/simple\n";
        std::fs::write(to, kept)?;
    }
    Ok(())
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
                && e.file_name().to_str().is_some_and(|n| {
                    SKIP_DIRS.contains(&n)
                        || SECRET_DIRS.contains(&n)
                        || is_python_leftover(e.path(), n)
                });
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
        // Also for a link, which is not followed.
        if !kind.is_dir() && entry.file_name().to_str().is_some_and(is_pip_settings) {
            let name = entry.file_name().to_ascii_lowercase();
            copy_pip_index(entry.path(), &dest.join(rel).with_file_name(name))?;
        }
        if kind.is_dir() {
            std::fs::create_dir_all(dest.join(rel))?;
        } else if !kind.is_file() {
            links += 1; // A link could lead outside the project.
        } else if rel == Path::new(".npmrc") {
            // `copy_registries` takes what is needed.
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
    if copy_registries(source, dest)? {
        notes.push("Of .npmrc, only the registry addresses were copied, no sign-in data".into());
    }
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

/// Copies one of our own workspaces, which holds only plain files and folders, as it is.
pub fn copy_workspace(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_workspace(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_private_python_index_is_still_known_in_the_copy_and_its_password_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(
            src.join("requirements.txt"),
            "fastapi==0.115.0\nacme==1.0\n",
        )
        .unwrap();
        let private =
            "[global]\nextra-index-url =\n    https://u:hunter2@pkgs.example.com/simple\n";
        let public = "[global]\nindex-url = https://pypi.org/simple/\ntimeout = 60\n";
        // Not text: what it says is not known, so it counts as another index.
        let unreadable: &[u8] = &[0xff, 0xfe, b'[', 0];
        for (name, settings, known_public) in [
            ("pip.conf", private.as_bytes(), false),
            ("PIP.INI", private.as_bytes(), false),
            ("pip.conf", unreadable, false),
            ("pip.conf", public.as_bytes(), true),
        ] {
            fs::write(src.join(name), settings).unwrap();
            let dest = tempfile::tempdir_in(dir.path()).unwrap();
            copy(&src, dest.path(), &dir.path().join("data")).unwrap();
            fs::remove_file(src.join(name)).unwrap();
            let kept = dest.path().join(name.to_lowercase());
            assert_eq!(kept.exists(), !known_public);
            if kept.exists() {
                assert!(!fs::read_to_string(kept).unwrap().contains("hunter2"));
            }
            let found = pc_analyzer::pypi::inventory(dest.path()).unwrap();
            assert_eq!(found.packages.len(), 2);
            for package in found.packages {
                assert_eq!(package.unknown_source.is_none(), known_public, "{name}");
            }
        }
    }

    #[test]
    fn a_python_project_comes_without_its_environment_and_sign_in_data() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dest) = (dir.path().join("src"), dir.path().join("dest"));
        for f in [
            "requirements.txt",
            "app/main.py",
            // Only a file in it tells an environment from a folder of the project.
            "env/settings.py",
            ".venv/lib/x.py",
            "myenv/pyvenv.cfg",
            "myenv/lib/x.py",
            "app/__pycache__/main.pyc",
            ".pypirc",
            "pip.conf",
        ] {
            let path = src.join(f);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "fastapi").unwrap();
        }
        let data = dir.path().join("data");
        assert!(check_source(src.to_str().unwrap(), &data).is_ok());
        let notes = copy(&src, &dest, &data).unwrap();
        for kept in ["requirements.txt", "app/main.py", "env/settings.py"] {
            assert!(dest.join(kept).is_file(), "{kept} should be copied");
        }
        for left in [".venv", "myenv", "app/__pycache__", ".pypirc", "pip.conf"] {
            assert!(!dest.join(left).exists(), "{left} should be left out");
        }
        assert!(notes[0].contains(".pypirc, pip.conf"), "{notes:?}");
    }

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
    fn a_private_registry_stays_known_without_its_token() {
        let dir = tempfile::tempdir().unwrap();
        let (src, data) = (dir.path().join("src"), dir.path().join("data"));
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(
            src.join("package.json"),
            r#"{"dependencies":{"@corp/ui":"1.0.0","ms":"2.1.3"}}"#,
        )
        .unwrap();
        // As npm writes it with `omit-lockfile-registry-resolved`.
        fs::write(
            src.join("package-lock.json"),
            r#"{"lockfileVersion":3,"packages":{
                "node_modules/@corp/ui":{"version":"1.0.0","integrity":"sha512-YQ=="},
                "node_modules/ms":{"version":"2.1.3","integrity":"sha512-YQ=="}}}"#,
        )
        .unwrap();
        let private = |npmrc: &str, dest: &str| {
            fs::write(src.join(".npmrc"), npmrc).unwrap();
            fs::write(src.join("sub/.npmrc"), npmrc).unwrap();
            let dest = dir.path().join(dest);
            let notes = copy(&src, &dest, &data).unwrap();
            assert!(notes[0].contains(".npmrc"), "{notes:?}");
            assert!(!dest.join("sub/.npmrc").exists());
            let kept = fs::read_to_string(dest.join(".npmrc")).unwrap();
            assert!(!kept.contains("s3cret"), "{kept}");
            let listed = pc_analyzer::npm::inventory_from(&dest, &dest).unwrap();
            let names = listed.packages.into_iter();
            names
                .filter(|p| p.unknown_source.is_some())
                .map(|p| p.dependency.name)
                .collect::<Vec<_>>()
        };
        let token = "//npm.corp.test/:_authToken=s3cret\n";
        let scoped = format!("{token}@corp:registry=https://me:s3cret@npm.corp.test/\n");
        assert_eq!(private(&scoped, "scoped"), ["@corp/ui"]);
        let all = format!("{token}registry=https://npm.corp.test/\n");
        assert_eq!(private(&all, "all"), ["@corp/ui", "ms"]);
        assert!(private(token, "public").is_empty());
        // Too large to be a real one, so it is not read, and nothing counts as public.
        let huge = " ".repeat(1024 * 1024 + 1);
        assert_eq!(private(&huge, "huge"), ["@corp/ui", "ms"]);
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
