//! `requirements*.txt`, and the lines of the same form in `pyproject.toml`.

use super::{text, valid_name};
use std::collections::{BTreeSet, HashSet};
use std::path::Path;

const MAX_FILES: usize = 30;
const MAX_LINES: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    PyPi,
    OtherIndex,
    /// A path, URL or Git repository.
    Address,
}

#[derive(Debug, Clone)]
pub(crate) struct Requirement {
    pub name: String,
    pub extras: BTreeSet<String>,
    /// Only an exact one.
    pub version: Option<String>,
    pub dev: bool,
    pub source: Source,
    /// The project says in so many words that this one is from pypi.org.
    pub from_pypi: bool,
}

#[derive(Default)]
pub(crate) struct Listed {
    pub requirements: Vec<Requirement>,
    pub other_index: bool,
    pub unlisted: Vec<(String, String)>,
    /// How many files were read.
    pub files: usize,
}

/// `name[extra] == 1.2 ; python_version > "3"` or `name @ https://...`.
pub(crate) fn requirement(line: &str, dev: bool) -> Option<Requirement> {
    let line = line.split(';').next().unwrap_or_default().trim();
    let end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(line.len());
    let name = &line[..end];
    if !valid_name(name) {
        return None;
    }
    let mut rest = line[end..].trim();
    let mut extras = BTreeSet::new();
    if let Some(inside) = rest.strip_prefix('[') {
        let (listed, after) = inside.split_once(']')?;
        extras = listed
            .split(',')
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| valid_name(e))
            .collect();
        rest = after.trim();
    }
    let by_address = rest.starts_with('@');
    let version = rest
        .strip_prefix("===")
        .or_else(|| rest.strip_prefix("=="))
        .map(str::trim)
        .map(|v| v.trim_end_matches(')').trim())
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 60
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '!' | '_'))
        })
        .map(str::to_owned);
    // Anything else that follows must be a version range.
    if !by_address && !rest.is_empty() && !rest.starts_with(['=', '<', '>', '!', '~', '(', ',']) {
        return None;
    }
    Some(Requirement {
        name: name.to_owned(),
        extras,
        version,
        dev,
        from_pypi: false,
        source: if by_address {
            Source::Address
        } else {
            Source::PyPi
        },
    })
}

fn is_dev_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["dev", "test", "lint", "docs", "ci"]
        .iter()
        .any(|w| name.contains(w))
}

/// The files at the usual places, and what they include.
pub(crate) fn read(root: &Path, folder: &str) -> Listed {
    let mut names = Vec::new();
    for (dir, all) in [("", false), ("requirements", true)] {
        let dir = super::within(folder, dir);
        let dir = dir.trim_end_matches('/');
        let entries = std::fs::read_dir(root.join(dir)).into_iter().flatten();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".txt") && (all || lower.starts_with("requirements")) {
                names.push(match dir {
                    "" => name,
                    _ => format!("{dir}/{name}"),
                });
            }
        }
    }
    names.sort();
    // The main file first, so that what it names is not counted as for development.
    names.sort_by_key(|n| is_dev_file(n));
    let mut listed = Listed::default();
    let mut seen = HashSet::new();
    for name in names {
        let dev = is_dev_file(&name);
        read_file(
            root,
            &name,
            Kind { dev, limits: false },
            &mut seen,
            &mut listed,
            0,
        );
    }
    listed
}

/// The options of a line, each with what is given to it: `-r x`, `--name=x`, `-ihttps://x`.
/// Empty if the line does not start with one. pip takes quotes away.
fn options(line: &str) -> Vec<(String, String)> {
    if !line.trim_start().starts_with('-') {
        return Vec::new();
    }
    let line = line.replace(['"', '\''], "");
    let mut words = line.split_whitespace().peekable();
    let mut found = Vec::new();
    while let Some(word) = words.next() {
        if !word.starts_with('-') {
            continue;
        }
        let end = match word.starts_with("--") {
            true => word.find('='),
            false => word.char_indices().nth(2).map(|(at, _)| at),
        };
        let (flag, given) = word.split_at(end.unwrap_or(word.len()));
        let given = match given.trim_start_matches('=') {
            "" => words.peek().copied().unwrap_or_default(),
            given => given,
        };
        found.push((flag.to_owned(), given.to_owned()));
    }
    found
}

/// Whether this line of a requirements file is an option that sends pip elsewhere than to
/// pypi.org. pip knows several names for that and also takes shortened ones, so every
/// option counts that is not known to be about something else.
pub fn names_another_index(line: &str) -> bool {
    const HARMLESS: [&str; 15] = [
        "-r",
        "--requirement",
        "-c",
        "--constraint",
        "-e",
        "--editable",
        "--hash",
        "--no-binary",
        "--only-binary",
        "--prefer-binary",
        "--pre",
        "--require-hashes",
        "--trusted-host",
        "--use-feature",
        "--no-index",
    ];
    options(line).iter().any(|(flag, value)| {
        !HARMLESS.contains(&flag.as_str())
            && value.trim_end_matches('/') != "https://pypi.org/simple"
    })
}

/// What a list is read for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Kind {
    dev: bool,
    /// A constraints file: it asks for no package, but pip takes the options in it as well.
    limits: bool,
}

fn read_file(
    root: &Path,
    name: &str,
    kind: Kind,
    seen: &mut HashSet<(String, bool)>,
    listed: &mut Listed,
    depth: usize,
) {
    if seen.contains(&(name.to_owned(), kind.limits)) {
        return;
    }
    // What is not read could name another index.
    if depth > 5 || seen.len() >= MAX_FILES {
        listed.other_index = true;
        return;
    }
    seen.insert((name.to_owned(), kind.limits));
    let Ok(Some(content)) = text(root, name) else {
        listed.other_index = true;
        return;
    };
    listed.files += usize::from(!kind.limits);
    let folder = name.rsplit_once('/').map_or("", |(dir, _)| dir);
    let joined = content.replace("\\\r\n", " ").replace("\\\n", " ");
    listed.other_index |= joined.lines().nth(MAX_LINES).is_some();
    for line in joined.lines().take(MAX_LINES) {
        let line = match line.find(" #") {
            Some(at) => &line[..at],
            None => line,
        }
        .trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('-') {
            listed.other_index |= names_another_index(line);
            for (flag, value) in options(line) {
                let limits = match flag.as_str() {
                    "-r" | "--requirement" => kind.limits,
                    "-c" | "--constraint" => true,
                    "-e" | "--editable" if !kind.limits => {
                        let why = "an editable install from a folder or repository";
                        let entry = ("an editable package".to_owned(), why.to_owned());
                        listed.unlisted.push(entry);
                        continue;
                    }
                    _ => continue,
                };
                // Nothing outside the project is read, and what that says is not known.
                let path = Some(super::within(folder, &value))
                    .filter(|path| !path.contains("://"))
                    .and_then(|path| crate::config::clean_relative(&path))
                    .filter(|path| crate::config::resolved(root, path).is_some());
                match path {
                    Some(path) => {
                        let kind = Kind { limits, ..kind };
                        read_file(root, &path, kind, seen, listed, depth + 1);
                    }
                    None => listed.other_index = true,
                }
            }
            continue;
        }
        if kind.limits {
            continue;
        }
        // Options that follow a requirement, such as `--hash`.
        let line = line.split(" --").next().unwrap_or(line);
        match requirement(line, kind.dev) {
            Some(found) => listed.requirements.push(found),
            None => {
                let why = "it is a path, URL or line that is not a package from pypi.org";
                listed
                    .unlisted
                    .push(("an entry that names no package".to_owned(), why.to_owned()));
            }
        }
    }
}
