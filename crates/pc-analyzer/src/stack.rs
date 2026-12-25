//! Which stack a project folder holds.

use pc_core::Stack;
use std::path::Path;

/// Folders of a virtual environment, a build or a tool. `env` among them is only one if it
/// says so itself: ask [`is_python_leftover`].
pub const PYTHON_SKIP_DIRS: [&str; 10] = [
    ".venv",
    "venv",
    "env",
    "__pycache__",
    "site-packages",
    ".tox",
    ".nox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
];

/// Installed packages and caches of Python. A folder that is only called `env` can be the
/// project's own, so what tells a virtual environment is the file that every one has,
/// whatever its folder is called.
pub fn is_python_leftover(dir: &Path, name: &str) -> bool {
    (name != "env" && PYTHON_SKIP_DIRS.contains(&name)) || is_plain_file(&dir.join("pyvenv.cfg"))
}
/// Python code is looked for this deep when no list of packages names the framework.
const DEPTH: usize = 4;
const MAX_FILES: usize = 2_000;
const MAX_BYTES: u64 = 1024 * 1024;

/// What this folder is written with. A folder can hold both, such as an API with its web
/// pages next to it: then the one with the server framework counts. `None` if it is neither.
pub fn stack(root: &Path) -> Option<Stack> {
    let manifest = text(&root.join("package.json"));
    if manifest
        .as_deref()
        .is_some_and(|m| m.contains("\"express\""))
    {
        return Some(Stack::Express);
    }
    if lists_fastapi(root) || imports_fastapi(root) {
        return Some(Stack::Fastapi);
    }
    // Express can come in through another package, so a manifest is enough.
    is_plain_file(&root.join("package.json")).then_some(Stack::Express)
}

/// Whether it is a file and not a link. A link in a folder that is only being looked at must
/// not be followed: it can lead to another machine, and asking for that sends credentials there.
pub fn is_plain_file(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
}

fn is_plain_folder(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn text(path: &Path) -> Option<String> {
    let meta = path.symlink_metadata().ok()?;
    let readable = meta.is_file() && meta.len() <= MAX_BYTES;
    readable.then(|| std::fs::read(path).ok())?.map(|bytes| {
        let text = String::from_utf8_lossy(&bytes);
        text.trim_start_matches('\u{feff}').to_owned()
    })
}

/// Any list of packages the project keeps, by its name.
fn lists_fastapi(root: &Path) -> bool {
    let requirements = |dir: &Path| {
        if !is_plain_folder(dir) {
            return Vec::new();
        }
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        entries
            .filter(|e| {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                name.ends_with(".txt") || name.ends_with(".in")
            })
            .take(50)
            .map(|e| e.path())
            .collect::<Vec<_>>()
    };
    let mut lists = vec![root.join("pyproject.toml"), root.join("Pipfile")];
    lists.extend(requirements(root).into_iter().filter(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.to_ascii_lowercase().starts_with("requirements")
    }));
    lists.extend(requirements(&root.join("requirements")));
    lists.iter().filter_map(|p| text(p)).any(|t| {
        t.lines()
            .map(|l| l.split('#').next().unwrap_or_default())
            .any(names_fastapi)
    })
}

/// The package itself, not one whose name only begins or ends like it.
fn names_fastapi(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    line.match_indices("fastapi")
        .any(|(at, word)| !line[..at].ends_with(part) && !line[at + word.len()..].starts_with(part))
}

fn imports_fastapi(root: &Path) -> bool {
    ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .follow_links(false)
        .max_depth(Some(DEPTH))
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            let folder = e.file_type().is_some_and(|t| t.is_dir());
            !(e.depth() > 0
                && folder
                && (is_python_leftover(e.path(), &name)
                    || matches!(name.as_ref(), "node_modules" | ".git")))
        })
        .build()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "py"))
        .take(MAX_FILES)
        .filter_map(|e| text(e.path()))
        .any(|t| {
            t.lines().map(str::trim_start).any(|l| {
                ["import fastapi", "from fastapi"].iter().any(|i| {
                    l.strip_prefix(i).is_some_and(|rest| {
                        !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
                    })
                })
            })
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    type Files<'a> = &'a [(&'a str, &'a str)];

    fn found(files: Files<'_>) -> Option<Stack> {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        stack(dir.path())
    }

    #[test]
    fn tells_the_stacks_apart() {
        let express = r#"{"dependencies":{"express":"5"}}"#;
        let pages = r#"{"dependencies":{"react":"19"}}"#;
        let cases: [(Files<'_>, Option<Stack>); 11] = [
            (&[], None),
            (&[("package.json", express)], Some(Stack::Express)),
            (&[("package.json", pages)], Some(Stack::Express)),
            (
                &[("requirements.txt", "uvicorn\nfastapi[standard]>=0.100\n")],
                Some(Stack::Fastapi),
            ),
            (
                &[("pyproject.toml", "dependencies = [\"fastapi==0.1\"]")],
                Some(Stack::Fastapi),
            ),
            (
                &[("requirements/base.txt", "FastAPI==0.115.0")],
                Some(Stack::Fastapi),
            ),
            // Web pages next to the API, and the other way round.
            (
                &[("package.json", pages), ("requirements.txt", "fastapi")],
                Some(Stack::Fastapi),
            ),
            (
                &[
                    ("package.json", express),
                    ("tools/requirements.txt", "fastapi"),
                ],
                Some(Stack::Express),
            ),
            (
                &[("src/app/main.py", "from fastapi import FastAPI\n")],
                Some(Stack::Fastapi),
            ),
            // Not the package itself.
            (
                &[
                    ("requirements.txt", "fastapi-users\n# fastapi\n"),
                    ("main.py", "import flask\nfrom fastapi_users import x\n"),
                ],
                None,
            ),
            // Installed packages are not the project.
            (
                &[(".venv/lib/x.py", "import fastapi"), ("a.py", "import os")],
                None,
            ),
        ];
        for (files, expected) in cases {
            assert_eq!(found(files), expected, "{files:?}");
        }
    }
}
