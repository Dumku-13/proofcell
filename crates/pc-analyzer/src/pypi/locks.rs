//! Lockfiles, and the lists of packages in `pyproject.toml` and `Pipfile`.

use super::requirements::{Requirement, Source, requirement};
use super::{BY_ADDRESS, Declared, NOT_PYPI, PRIVATE, normalized, valid_name};
use crate::npm::Installed;
use pc_core::Dependency;
use std::collections::{BTreeMap, BTreeSet};
use toml::{Table, Value};

const MAX_PACKAGES: usize = 20_000;
const BAD: &str = "it is not in a form that can be read";

#[derive(Default)]
pub(crate) struct Found {
    pub requirements: Vec<Requirement>,
    pub other_index: bool,
}

fn table<'a>(of: &'a Table, path: &[&str]) -> Option<&'a Table> {
    let mut at = of;
    for name in path {
        at = at.get(*name)?.as_table()?;
    }
    Some(at)
}

fn lines(list: Option<&Value>, dev: bool, into: &mut Vec<Requirement>) {
    for line in list.and_then(Value::as_array).into_iter().flatten() {
        if let Some(found) = line.as_str().and_then(|l| requirement(l, dev)) {
            into.push(found);
        }
    }
}

/// `name = "^1"` and `name = { git = .. }`, as Poetry and Pipenv write them.
fn keyed(list: Option<&Table>, dev: bool, into: &mut Vec<Requirement>) {
    for (name, spec) in list.into_iter().flatten() {
        if name == "python" || !valid_name(name) {
            continue;
        }
        // Poetry also takes a list, one entry per platform: the strictest one counts.
        let (tables, readable): (Vec<&Table>, bool) = match spec {
            Value::String(_) => (Vec::new(), true),
            Value::Table(table) => (vec![table], true),
            Value::Array(list) => (
                list.iter().filter_map(Value::as_table).collect(),
                list.iter().all(Value::is_table),
            ),
            _ => (Vec::new(), false),
        };
        let fields = tables.first().copied();
        let has = |key: &str| tables.iter().any(|t| t.contains_key(key));
        let source = if !readable || ["git", "path", "url", "file"].iter().any(|k| has(k)) {
            Source::Address
        } else if has("source") || has("index") {
            Source::OtherIndex
        } else {
            Source::PyPi
        };
        let written = spec.as_str().or_else(|| fields?.get("version")?.as_str());
        let extras = fields
            .and_then(|t| t.get("extras"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|e| e.as_str().map(str::to_ascii_lowercase))
            .collect();
        into.push(Requirement {
            name: name.clone(),
            extras,
            // `==1.2`, or for Poetry a bare version, which means exactly that one.
            version: written.and_then(|v| {
                let exact = v.strip_prefix("==").unwrap_or(v);
                let plain = exact.starts_with(|c: char| c.is_ascii_digit())
                    && !exact.contains(['*', ',', ' ']);
                plain.then(|| exact.to_owned())
            }),
            dev,
            source,
        });
    }
}

pub(crate) fn pyproject(file: &Table) -> Found {
    let mut found = Found::default();
    let into = &mut found.requirements;
    if let Some(project) = table(file, &["project"]) {
        lines(project.get("dependencies"), false, into);
        for list in table(project, &["optional-dependencies"])
            .into_iter()
            .flatten()
        {
            lines(Some(list.1), true, into);
        }
    }
    for (_, list) in table(file, &["dependency-groups"]).into_iter().flatten() {
        lines(Some(list), true, into);
    }
    if let Some(poetry) = table(file, &["tool", "poetry"]) {
        keyed(table(poetry, &["dependencies"]), false, into);
        keyed(table(poetry, &["dev-dependencies"]), true, into);
        for (_, group) in table(poetry, &["group"]).into_iter().flatten() {
            let dependencies = group.as_table().and_then(|g| table(g, &["dependencies"]));
            keyed(dependencies, true, into);
        }
        found.other_index |= poetry.contains_key("source");
    }
    found.other_index |= table(file, &["tool", "pdm"]).is_some_and(|p| p.contains_key("source"));
    // Where `uv` is told to take packages from.
    if let Some(uv) = table(file, &["tool", "uv"]) {
        found.other_index |= ["index", "index-url", "extra-index-url", "find-links"]
            .iter()
            .any(|k| uv.contains_key(*k));
        for (name, _) in table(uv, &["sources"]).into_iter().flatten() {
            for requirement in &mut found.requirements {
                if normalized(&requirement.name) == normalized(name) {
                    requirement.source = Source::Address;
                }
            }
        }
    }
    found
}

pub(crate) fn pipfile(file: &Table) -> Found {
    let mut found = Found::default();
    keyed(table(file, &["packages"]), false, &mut found.requirements);
    keyed(
        table(file, &["dev-packages"]),
        true,
        &mut found.requirements,
    );
    let sources = file.get("source").and_then(Value::as_array);
    found.other_index = sources.into_iter().flatten().any(|s| {
        let url = s.as_table().and_then(|t| t.get("url"));
        url.and_then(Value::as_str)
            .is_some_and(|u| !u.starts_with("https://pypi.org/"))
    });
    found
}

struct Locked {
    name: String,
    version: String,
    unknown: Option<&'static str>,
    dev: Option<bool>,
    needs: Vec<String>,
}

fn is_pypi(url: &str) -> bool {
    url.starts_with("https://pypi.org/") || url.starts_with("https://files.pythonhosted.org/")
}

pub(crate) fn read(
    name: &str,
    text: &str,
    declared: &Declared,
) -> Result<Vec<Installed>, &'static str> {
    let packages = match name {
        "Pipfile.lock" => pipfile_lock(text)?,
        "uv.lock" => uv_lock(text)?,
        _ => poetry_lock(text)?,
    };
    if packages.len() > MAX_PACKAGES {
        return Err("it lists more packages than can be checked");
    }
    // What is needed to run, by following what the project asks for.
    let by_name: BTreeMap<&str, &Locked> = packages.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut needed: BTreeSet<&str> = BTreeSet::new();
    let mut todo: Vec<&str> = declared
        .packages
        .iter()
        .filter(|(_, r)| !r.dev)
        .map(|(name, _)| name.as_str())
        .collect();
    while let Some(name) = todo.pop() {
        if let Some(package) = by_name.get(name)
            && needed.insert(&package.name)
        {
            todo.extend(package.needs.iter().map(String::as_str));
        }
    }
    Ok(packages
        .iter()
        .map(|p| Installed {
            dependency: Dependency {
                name: p.name.clone(),
                version: p.version.clone(),
                direct: declared.packages.contains_key(&p.name),
                dev: p
                    .dev
                    .unwrap_or(!needed.is_empty() && !needed.contains(p.name.as_str())),
                license: None,
            },
            unknown_source: p.unknown,
        })
        .collect())
}

fn entries(file: &Table) -> impl Iterator<Item = &Table> {
    let list = file.get("package").and_then(Value::as_array);
    list.into_iter().flatten().filter_map(Value::as_table)
}

fn named(entry: &Table) -> Option<(String, String)> {
    let name = entry.get("name")?.as_str()?;
    let version = entry.get("version")?.as_str()?;
    let usable = valid_name(name) && version.len() <= 60 && !version.contains([' ', '/', ':']);
    usable.then(|| (normalized(name), version.to_owned()))
}

fn uv_lock(text: &str) -> Result<Vec<Locked>, &'static str> {
    let file: Table = text.parse().map_err(|_| BAD)?;
    let mut found = Vec::new();
    for entry in entries(&file) {
        let source = table(entry, &["source"]);
        let has = |key: &str| source.is_some_and(|s| s.contains_key(key));
        // The project itself.
        if has("virtual") || has("editable") {
            continue;
        }
        let Some((name, version)) = named(entry) else {
            continue;
        };
        let registry = source.and_then(|s| s.get("registry")?.as_str());
        let unknown = match registry {
            Some(url) if is_pypi(url) => None,
            Some(_) => Some(NOT_PYPI),
            None => Some(BY_ADDRESS),
        };
        let needs = entry
            .get("dependencies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_table()?.get("name")?.as_str().map(normalized))
            .collect();
        found.push(Locked {
            name,
            version,
            unknown,
            dev: None,
            needs,
        });
    }
    Ok(found)
}

fn poetry_lock(text: &str) -> Result<Vec<Locked>, &'static str> {
    let file: Table = text.parse().map_err(|_| BAD)?;
    let mut found = Vec::new();
    for entry in entries(&file) {
        let Some((name, version)) = named(entry) else {
            continue;
        };
        let source = table(entry, &["source"]);
        let kind = source.and_then(|s| s.get("type")?.as_str());
        let unknown = match kind {
            None => None,
            Some("legacy") => {
                let url = source.and_then(|s| s.get("url")?.as_str());
                (!url.is_some_and(is_pypi)).then_some(NOT_PYPI)
            }
            Some(_) => Some(BY_ADDRESS),
        };
        let needs = table(entry, &["dependencies"])
            .into_iter()
            .flatten()
            .map(|(name, _)| normalized(name))
            .collect();
        let dev = match (entry.get("category"), entry.get("groups")) {
            (Some(category), _) => category.as_str().map(|c| c == "dev"),
            (None, Some(groups)) => groups
                .as_array()
                .map(|g| !g.iter().any(|g| g.as_str() == Some("main"))),
            _ => None,
        };
        found.push(Locked {
            name,
            version,
            unknown,
            dev,
            needs,
        });
    }
    Ok(found)
}

fn pipfile_lock(text: &str) -> Result<Vec<Locked>, &'static str> {
    let file: serde_json::Value = serde_json::from_str(text).map_err(|_| BAD)?;
    let other_index = file["_meta"]["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|s| !s["url"].as_str().is_some_and(is_pypi));
    let mut found = Vec::new();
    for (section, dev) in [("default", false), ("develop", true)] {
        for (name, entry) in file[section].as_object().into_iter().flatten() {
            if !valid_name(name) {
                continue;
            }
            let by_address = ["git", "path", "file", "editable"]
                .iter()
                .any(|k| !entry[*k].is_null());
            let version = entry["version"]
                .as_str()
                .and_then(|v| v.strip_prefix("=="))
                .filter(|v| v.len() <= 60);
            if version.is_none() && !by_address {
                continue;
            }
            found.push(Locked {
                name: normalized(name),
                version: version.unwrap_or("unknown").to_owned(),
                unknown: match (by_address, other_index) {
                    (true, _) => Some(BY_ADDRESS),
                    (false, true) => Some(PRIVATE),
                    _ => None,
                },
                dev: Some(dev),
                needs: Vec::new(),
            });
        }
    }
    Ok(found)
}
