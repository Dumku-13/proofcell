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

/// The settings of `uv`, in `uv.toml` or under `tool.uv`; `pip` in them is for `uv pip`.
pub(crate) fn uv_uses_another_index(uv: &Table) -> bool {
    [Some(uv), table(uv, &["pip"])]
        .into_iter()
        .flatten()
        .any(|settings| {
            ["index", "index-url", "extra-index-url", "find-links"]
                .iter()
                .any(|key| settings.contains_key(*key))
        })
}

fn lines(list: Option<&Value>, dev: bool, into: &mut Vec<Requirement>) {
    for line in list.and_then(Value::as_array).into_iter().flatten() {
        if let Some(found) = line.as_str().and_then(|l| requirement(l, dev)) {
            into.push(found);
        }
    }
}

/// The indexes a file defines, by name, and whether each is pypi.org.
type Indexes = BTreeMap<String, bool>;

fn indexes(list: Option<&Value>) -> Indexes {
    let tables = list.and_then(Value::as_array).into_iter().flatten();
    tables
        .filter_map(Value::as_table)
        .filter_map(|source| {
            let name = source.get("name")?.as_str()?.to_ascii_lowercase();
            let url = source.get("url").and_then(Value::as_str);
            // Without an address, only the name `pypi` can mean pypi.org.
            let pypi = url.map_or(name == "pypi", is_pypi);
            Some((name, pypi))
        })
        .collect()
}

/// Whether the index of this name is pypi.org, which is also what `pypi` means when the
/// file does not say otherwise.
fn is_pypi_index(indexes: &Indexes, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    indexes.get(&name).copied().unwrap_or(name == "pypi")
}

/// `name = "^1"` and `name = { git = .. }`, as Poetry and Pipenv write them.
fn keyed(list: Option<&Table>, dev: bool, indexes: &Indexes, into: &mut Vec<Requirement>) {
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
        let named: Vec<&Value> = tables
            .iter()
            .flat_map(|t| [t.get("source"), t.get("index")])
            .flatten()
            .collect();
        let from_pypi = !named.is_empty()
            && named
                .iter()
                .all(|n| n.as_str().is_some_and(|n| is_pypi_index(indexes, n)));
        let source = if !readable || ["git", "path", "url", "file"].iter().any(|k| has(k)) {
            Source::Address
        } else if !named.is_empty() && !from_pypi {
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
            from_pypi: from_pypi && source == Source::PyPi,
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
        let sources = indexes(poetry.get("source"));
        keyed(table(poetry, &["dependencies"]), false, &sources, into);
        keyed(table(poetry, &["dev-dependencies"]), true, &sources, into);
        for (_, group) in table(poetry, &["group"]).into_iter().flatten() {
            let dependencies = group.as_table().and_then(|g| table(g, &["dependencies"]));
            keyed(dependencies, true, &sources, into);
        }
        // Naming pypi.org itself adds no other index.
        found.other_index |= poetry.contains_key("source")
            && (sources.is_empty() || sources.values().any(|pypi| !pypi));
    }
    found.other_index |= table(file, &["tool", "pdm"]).is_some_and(|p| p.contains_key("source"));
    // Where `uv` is told to take packages from.
    if let Some(uv) = table(file, &["tool", "uv"]) {
        found.other_index |= uv_uses_another_index(uv);
        let defined = indexes(uv.get("index"));
        for (name, spec) in table(uv, &["sources"]).into_iter().flatten() {
            let index = spec.as_table().filter(|t| t.len() == 1);
            let index = index.and_then(|t| t.get("index")?.as_str());
            let pypi = index.is_some_and(|i| is_pypi_index(&defined, i));
            for requirement in &mut found.requirements {
                if normalized(&requirement.name) == normalized(name) {
                    if pypi {
                        requirement.from_pypi = true;
                    } else {
                        requirement.source = Source::Address;
                    }
                }
            }
        }
    }
    found
}

pub(crate) fn pipfile(file: &Table) -> Found {
    let mut found = Found::default();
    let defined = indexes(file.get("source"));
    let into = &mut found.requirements;
    keyed(table(file, &["packages"]), false, &defined, into);
    keyed(table(file, &["dev-packages"]), true, &defined, into);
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
    let sources: Vec<(&str, bool)> = file["_meta"]["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let pypi = s["url"].as_str().is_some_and(is_pypi);
            (s["name"].as_str().unwrap_or_default(), pypi)
        })
        .collect();
    let other_index = sources.iter().any(|(_, pypi)| !pypi);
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
                // An entry may say which of the sources it is from.
                unknown: match (
                    by_address,
                    other_index
                        && !entry["index"]
                            .as_str()
                            .is_some_and(|i| sources.contains(&(i, true))),
                ) {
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
