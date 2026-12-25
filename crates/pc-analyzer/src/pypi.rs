//! The packages of a Python project, from its lockfile or pinned list. Only an exact
//! version is listed, and only packages from pypi.org are ever looked up or installed.
//! An address is never repeated in a message: it may hold a password.

mod locks;
mod requirements;

use crate::npm::{self, Installed, Inventory};
use pc_core::Dependency;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(crate) use requirements::{Requirement, Source};

pub(crate) const LOCKFILES: [&str; 3] = ["uv.lock", "poetry.lock", "Pipfile.lock"];
/// Files that describe the project: never copied into a sandbox as data, never made up.
pub(crate) const MANIFESTS: [&str; 5] = [
    "pyproject.toml",
    "Pipfile",
    "setup.py",
    "setup.cfg",
    "uv.toml",
];

pub(crate) const PRIVATE: &str = "the project also takes packages from another index";
pub(crate) const NOT_PYPI: &str = "the lockfile takes it from somewhere other than pypi.org";
pub(crate) const BY_ADDRESS: &str =
    "it is installed from a path, URL or Git repository, not from pypi.org";

/// `Django`, `django` and `typing_extensions`, `typing-extensions` are the same package.
pub(crate) fn normalized(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '-' | '_' | '.') {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

pub(crate) fn valid_name(name: &str) -> bool {
    let inside = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    !name.is_empty()
        && name.len() <= 100
        && name.chars().all(inside)
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.ends_with(|c: char| c.is_ascii_alphanumeric())
}

/// What a project says it needs, by normalized name.
#[derive(Default)]
pub(crate) struct Declared {
    pub packages: BTreeMap<String, Requirement>,
    /// Whether another index than pypi.org is set up, or may be.
    pub other_index: bool,
    /// What a lockfile says of each package: why it is not from pypi.org, or `None`.
    pub locked: BTreeMap<String, Option<&'static str>>,
    /// Whether the project has any list of packages at all.
    pub listed: bool,
}

impl Declared {
    /// Whether it is written down that this package is from pypi.org.
    pub fn proven(&self, name: &str) -> bool {
        self.packages.get(name).is_some_and(|r| r.from_pypi) || self.locked.get(name) == Some(&None)
    }

    fn add(&mut self, requirement: Requirement) {
        let key = normalized(&requirement.name);
        match self.packages.get_mut(&key) {
            Some(known) => {
                known.dev &= requirement.dev;
                known.extras.extend(requirement.extras);
                if known.version.is_none() {
                    known.version = requirement.version;
                }
                known.from_pypi |= requirement.from_pypi;
                if requirement.source != Source::PyPi {
                    known.source = requirement.source;
                }
            }
            None => {
                self.packages.insert(key, requirement);
            }
        }
    }
}

fn text(root: &Path, name: &str) -> Result<Option<String>, String> {
    // The same limits as for npm's files.
    let bytes = npm::read(&root.join(name), name)?;
    Ok(bytes.map(|b| {
        let text = String::from_utf8_lossy(&b);
        text.trim_start_matches('\u{feff}').to_owned()
    }))
}

/// The folders above `file` in the project, the nearest first, the root last.
pub(crate) fn folders_above(file: &str) -> Vec<String> {
    let mut folders = Vec::new();
    let mut at = file;
    while let Some((folder, _)) = at.rsplit_once('/') {
        folders.push(folder.to_owned());
        at = folder;
    }
    folders.push(String::new());
    folders
}

fn within(folder: &str, name: &str) -> String {
    match folder {
        "" => name.to_owned(),
        _ => format!("{folder}/{name}"),
    }
}

/// Every list of packages kept in these folders of the project: what it asks for, not what
/// gets installed.
pub(crate) fn declared(root: &Path, folders: &[String]) -> Declared {
    let mut declared = Declared::default();
    for folder in folders {
        add_folder(&root.join(folder), &mut declared);
    }
    // After all lists, so that what a lockfile reaches is known.
    for folder in folders {
        let root = root.join(folder);
        for name in LOCKFILES {
            let Ok(Some(text)) = text(&root, name) else {
                continue;
            };
            if let Ok(packages) = locks::read(name, &text, &declared) {
                for package in packages {
                    let known = declared.locked.entry(package.dependency.name).or_default();
                    *known = known.or(package.unknown_source);
                }
                break;
            }
        }
    }
    declared
}

fn add_folder(root: &Path, declared: &mut Declared) {
    let listed = requirements::read(root);
    declared.other_index |= listed.other_index;
    declared.listed |= listed.files > 0;
    for requirement in listed.requirements {
        declared.add(requirement);
    }
    for name in ["pyproject.toml", "Pipfile"] {
        // What cannot be read may set up another index.
        let table = match text(root, name) {
            Ok(None) => continue,
            Ok(Some(text)) => text.parse::<toml::Table>().ok(),
            Err(_) => None,
        };
        let Some(table) = table else {
            declared.other_index = true;
            continue;
        };
        declared.listed = true;
        let found = match name {
            "Pipfile" => locks::pipfile(&table),
            _ => locks::pyproject(&table),
        };
        declared.other_index |= found.other_index;
        for requirement in found.requirements {
            declared.add(requirement);
        }
    }
    declared.other_index |= index_settings(root);
}

/// Whether `uv` or `pip` are told of another place to take packages from.
fn index_settings(root: &Path) -> bool {
    const KEYS: [&str; 4] = ["index", "index-url", "extra-index-url", "find-links"];
    let uv = match text(root, "uv.toml") {
        Ok(None) => false,
        Ok(Some(text)) => text.parse::<toml::Table>().map_or(true, |table| {
            let pip = table.get("pip").and_then(toml::Value::as_table);
            KEYS.iter()
                .any(|k| table.contains_key(*k) || pip.is_some_and(|p| p.contains_key(*k)))
        }),
        Err(_) => true,
    };
    uv || ["pip.conf", "pip.ini"]
        .iter()
        .any(|name| match text(root, name) {
            Ok(None) => false,
            Ok(Some(text)) => pip_uses_another_index(&text),
            Err(_) => true,
        })
}

/// Whether this `pip.conf` or `pip.ini` names any place but pypi.org to take packages from.
/// An import asks this before it leaves the file out for the passwords it may hold.
pub fn pip_uses_another_index(settings: &str) -> bool {
    const KEYS: [&str; 4] = ["index-url", "pypi-url", "extra-index-url", "find-links"];
    let mut of_index = false;
    settings.lines().any(|line| {
        let text = line.trim();
        if text.is_empty() || text.starts_with(['#', ';']) {
            return false;
        }
        let setting = text.split_once(['=', ':']).map(|(key, value)| {
            // The spellings pip takes.
            let key = key.trim().to_ascii_lowercase().replace('_', "-");
            (key.trim_start_matches("--").to_owned(), value)
        });
        let indented = line.starts_with([' ', '\t']);
        let value = match &setting {
            // Also when it is indented: whether that is a setting or part of the value above
            // it depends on more than this line.
            Some((key, value)) if KEYS.contains(&key.as_str()) => {
                of_index = true;
                value
            }
            _ if !indented && (setting.is_some() || text.starts_with('[')) => {
                of_index = false;
                return false;
            }
            // A value can go on in indented lines below its key.
            _ => text,
        };
        let public = |place: &str| {
            let place = place.trim_end_matches('/');
            place == "https://pypi.org/simple" || place == "https://pypi.python.org/simple"
        };
        of_index && value.split_whitespace().any(|place| !public(place))
    })
}

fn installed(
    requirement: &Requirement,
    version: String,
    unknown: Option<&'static str>,
) -> Installed {
    Installed {
        dependency: Dependency {
            name: normalized(&requirement.name),
            version,
            direct: true,
            dev: requirement.dev,
            license: None,
        },
        unknown_source: unknown,
    }
}

fn unknown_source(requirement: &Requirement, other_index: bool) -> Option<&'static str> {
    match requirement.source {
        Source::Address => Some(BY_ADDRESS),
        Source::OtherIndex => Some(NOT_PYPI),
        Source::PyPi => (other_index && !requirement.from_pypi).then_some(PRIVATE),
    }
}

fn sorted(mut packages: Vec<Installed>) -> Vec<Installed> {
    packages.sort_by(|a, b| {
        let key = |i: &Installed| (i.dependency.name.clone(), i.dependency.version.clone());
        key(a)
            .cmp(&key(b))
            .then(a.dependency.dev.cmp(&b.dependency.dev))
    });
    packages.dedup_by(|b, a| {
        a.dependency.name == b.dependency.name && a.dependency.version == b.dependency.version
    });
    packages
}

/// The installed packages, like [`npm::inventory`]: from `uv.lock`, `poetry.lock` or
/// `Pipfile.lock`, otherwise from the pinned lines of `requirements*.txt`.
/// Lists are read at the root and in the folders above the app, such as `backend/`.
pub fn inventory(root: &Path) -> Result<Inventory, String> {
    let folders = crate::python::app_folders(root);
    let declared = declared(root, &folders);
    let mut unreadable = None;
    let mut lockfile = None;
    let mut locked = Vec::new();
    for folder in &folders {
        for name in LOCKFILES {
            let Some(text) = text(&root.join(folder), name)? else {
                continue;
            };
            match locks::read(name, &text, &declared) {
                Ok(packages) => {
                    lockfile.get_or_insert_with(|| within(folder, name));
                    locked.extend(packages);
                }
                Err(why) => {
                    unreadable.get_or_insert((within(folder, name), why.to_owned()));
                }
            }
            break;
        }
    }
    if lockfile.is_some() {
        return Ok(Inventory {
            lockfile,
            packages: sorted(locked),
            unreadable,
            unlisted: Vec::new(),
        });
    }

    let mut listed = requirements::Listed::default();
    for folder in &folders {
        let found = requirements::read(&root.join(folder));
        listed.files += found.files;
        listed.requirements.extend(found.requirements);
        listed.unlisted.extend(found.unlisted);
    }
    let mut packages = Vec::new();
    let mut unlisted: Vec<(String, String)> = listed.unlisted.clone();
    let mut pinned = BTreeSet::new();
    for requirement in &listed.requirements {
        let unknown = unknown_source(requirement, declared.other_index);
        match &requirement.version {
            Some(version) => {
                pinned.insert(normalized(&requirement.name));
                packages.push(installed(requirement, version.clone(), unknown));
            }
            None if requirement.source != Source::PyPi => {
                unlisted.push((requirement.name.clone(), BY_ADDRESS.to_owned()));
            }
            None => {}
        }
    }
    for (key, requirement) in &declared.packages {
        if !pinned.contains(key) && requirement.source == Source::PyPi {
            let why = "no exact version is written down, so it cannot be told which is installed";
            unlisted.push((requirement.name.clone(), why.to_owned()));
        }
    }
    if listed.files > 0 && !packages.is_empty() {
        // A pinned list names what the project asks for; what those bring along is in it
        // only if the list was made from an installation.
        let why = "packages that these bring along are listed only if the file names them";
        if !packages.iter().any(|p| p.dependency.name == "starlette") {
            unlisted.push(("indirect packages".to_owned(), why.to_owned()));
        }
    } else if !declared.listed {
        let why = "no lockfile or requirements file was found";
        unlisted.push(("all packages".to_owned(), why.to_owned()));
    }
    unlisted.sort();
    unlisted.dedup();
    Ok(Inventory {
        lockfile: (!packages.is_empty()).then(|| "requirements.txt".to_owned()),
        packages: sorted(packages),
        unreadable,
        unlisted,
    })
}

#[cfg(test)]
mod tests;
