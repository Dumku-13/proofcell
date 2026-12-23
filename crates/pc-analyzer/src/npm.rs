//! What may be fetched when dependencies are installed. A dependency from anywhere but the
//! npm registry can run code while it is installed, `--ignore-scripts` or not: npm installs
//! a git repository's own dependencies with that repository's `.npmrc`.
//!
//! Only versions, tags and `npm:` aliases are installed, and lockfiles are cleared of
//! everything else. No refused address is repeated in a message: it may hold a password.

mod stale;
pub use stale::out_of_sync;
mod inventory;
mod pnpm;
mod registries;

pub use inventory::{Installed, Inventory, inventory, inventory_from};
use registries::Registries;
pub use registries::registry_settings;

use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

/// Most preferred first: the ones npm reads, in the order it picks them, then pnpm's.
pub const LOCKFILES: [&str; 4] = [
    "npm-shrinkwrap.json",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
];

/// A lockfile as npm can read it.
pub struct Readable {
    /// The name npm has to find it under.
    pub name: &'static str,
    pub bytes: Vec<u8>,
    /// What npm will not do as the tool that wrote it would.
    pub notes: Vec<&'static str>,
}

/// `name`, one of `LOCKFILES`, with contents `bytes`, in a form npm reads: its own stay as they
/// are, pnpm's is written again as `package-lock.json`.
pub fn readable(name: &'static str, bytes: Vec<u8>) -> Result<Readable, &'static str> {
    if name != "pnpm-lock.yaml" {
        return Ok(Readable {
            name,
            bytes,
            notes: Vec::new(),
        });
    }
    let converted = pnpm::to_package_lock(&String::from_utf8_lossy(&bytes))?;
    Ok(Readable {
        name: "package-lock.json",
        bytes: converted.lock,
        notes: converted.notes,
    })
}
const REGISTRY: &str = "https://registry.npmjs.org/";
/// Other addresses of the same registry, which lockfiles hold.
const SAME_REGISTRY: [&str; 3] = [
    "http://registry.npmjs.org/",
    "https://registry.yarnpkg.com/",
    "http://registry.yarnpkg.com/",
];
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_LOCKFILE_BYTES: u64 = 20 * 1024 * 1024;
/// Longer than any spec that could be allowed. It is the first thing looked at: a lockfile
/// may hold a version of many megabytes, and be asked about it again and again.
const MAX_SPEC: usize = 512;
const BAD_SPEC: &str = "it is not a version from the npm registry (a git, URL or file dependency can run code while it is installed)";
const BAD_SOURCE: &str = "the lockfile takes it from somewhere other than registry.npmjs.org";
const ELSEWHERE: &str = "the project takes it from another registry";

/// A lockfile entry that is not used.
#[derive(Debug, PartialEq, Eq)]
pub struct Refusal {
    pub package: String,
    /// Whether it can be the copy the project itself asks for.
    pub direct: bool,
    pub reason: &'static str,
}

pub struct Lockfile {
    /// The lockfile without the refused entries; `None` if it cannot be read at all.
    pub bytes: Option<Vec<u8>>,
    pub refused: Vec<Refusal>,
    /// A refused package that another one asks for by version. It cannot safely be
    /// left out: npm reads what a package needs from the registry whenever a lockfile is
    /// old or out of date, and would install whatever is public under that name.
    pub confusable: Option<String>,
}

const TABLES: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "optionalDependencies",
    "peerDependencies",
];

/// Only a package name is ever repeated: anything else here may hold a password.
fn shown(name: &str) -> String {
    if valid_name(name) {
        name.to_owned()
    } else {
        "an entry with an unusable name".to_owned()
    }
}

/// `name@spec`, where a scoped name starts with an `@` of its own.
fn name_and_spec(key: &str) -> (&str, Option<&str>) {
    match key.char_indices().skip(1).find(|(_, c)| *c == '@') {
        Some((at, _)) => (&key[..at], Some(&key[at + 1..])),
        None => (key, None),
    }
}

/// The contents of a manifest or lockfile, if there is one and it is of a sane size.
pub fn read(path: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    let limit = if matches!(name, "package.json" | ".npmrc") {
        MAX_MANIFEST_BYTES
    } else {
        MAX_LOCKFILE_BYTES
    };
    let Ok(file) = std::fs::File::open(path) else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    // Read one byte past the limit, rather than trust the size the folder reports.
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {name}: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{name} is over the limit of {limit} bytes"));
    }
    Ok(Some(bytes))
}

pub fn valid_name(name: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with(['.', '_'])
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-~".contains(c))
    };
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(scope, name)| part(scope) && part(name)),
            None => part(name),
        }
}

/// Why a dependency written as `spec` is not installed, if it is not.
pub fn refused_spec(spec: &str) -> Option<&'static str> {
    // Before `trim`, which reads as far as the spaces go.
    if spec.len() > MAX_SPEC {
        return Some(BAD_SPEC);
    }
    let spec = spec.trim();
    let allowed = match spec.strip_prefix("npm:") {
        Some(alias) => {
            let at = alias.rfind('@').filter(|i| *i > 0);
            let (name, range) = at.map_or((alias, ""), |i| (&alias[..i], &alias[i + 1..]));
            valid_name(name) && is_version_or_tag(range)
        }
        None => is_version_or_tag(spec),
    };
    (!allowed).then_some(BAD_SPEC)
}

/// No `/`, `:` or `#`, so no path, URL or repository.
fn is_version_or_tag(spec: &str) -> bool {
    if spec.len() > 256 {
        return false;
    }
    let lower = spec.to_ascii_lowercase();
    spec
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " .*^~<>=|+-_".contains(c))
        // A folder or an archive next to `package.json`.
        && !spec.starts_with('.')
        && ![".tgz", ".tar.gz", ".tar"].iter().any(|e| lower.ends_with(e))
}

/// The spec `package.json` gives a package, in the order npm looks.
pub fn declared<'a>(manifest: &'a Value, name: &str) -> Option<&'a Value> {
    ["dependencies", "devDependencies", "optionalDependencies"]
        .iter()
        .find_map(|table| manifest.get(table)?.get(name))
}

/// Which of these packages must not be installed, and why.
pub fn refused_packages<'a>(
    root: &Path,
    packages: impl IntoIterator<Item = &'a String>,
) -> Result<BTreeMap<String, &'static str>, String> {
    let manifest: Value = read(&root.join("package.json"), "package.json")?
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let registries = Registries::read(root, &manifest);
    let mut locked = Vec::new();
    // Names the lockfile gives a public address for.
    let mut addressed = BTreeSet::new();
    for name in LOCKFILES {
        if let Some(bytes) = read(&root.join(name), name)? {
            // One that cannot be read is not installed from either.
            if let Ok(lock) = readable(name, bytes) {
                locked = clean_lockfile_with(lock.name, &lock.bytes, &registries).refused;
                addressed = public_addresses(lock.name, &lock.bytes);
            }
            break;
        }
    }
    let mut refused = BTreeMap::new();
    for name in packages {
        let spec = declared(&manifest, name).and_then(Value::as_str);
        let reason = if !valid_name(name) {
            Some("it is not a package name")
        } else {
            spec.and_then(refused_spec)
                .or_else(|| {
                    locked
                        .iter()
                        .find(|r| r.direct && r.package == *name)
                        .map(|r| r.reason)
                })
                .or_else(|| {
                    // Without an address npm would ask the public registry, where a
                    // private scope's name may be somebody else's.
                    let alias = spec.and_then(|s| s.strip_prefix("npm:"));
                    let real = alias.map_or(name.as_str(), |a| name_and_spec(a).0);
                    (registries.unsafe_to_guess(real) && !addressed.contains(name))
                        .then_some(ELSEWHERE)
                })
        };
        if let Some(reason) = reason {
            refused.insert(name.clone(), reason);
        }
    }
    Ok(refused)
}

/// The names the lockfile's top level takes from the public registry by address.
fn public_addresses(name: &str, bytes: &[u8]) -> BTreeSet<String> {
    let public = |url: Option<&Value>| {
        url.and_then(Value::as_str)
            .is_some_and(|u| registry_path(u).is_some())
    };
    if name == "yarn.lock" {
        let mut found = BTreeSet::new();
        for block in String::from_utf8_lossy(bytes)
            .replace('\r', "")
            .split("\n\n")
        {
            let mut lines = block.lines().filter(|l| !l.starts_with('#'));
            let header = lines.next().unwrap_or_default().trim_end_matches(':');
            let resolved = lines.find_map(|l| l.trim().strip_prefix("resolved "));
            let resolved = resolved.map(|r| r.trim_matches('"'));
            if resolved.is_some_and(|r| registry_path(r).is_some()) {
                for key in header.split(", ") {
                    found.insert(name_and_spec(key.trim_matches('"')).0.to_owned());
                }
            }
        }
        return found;
    }
    let lock: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let packages = lock.get("packages").and_then(Value::as_object);
    let by_path = packages.into_iter().flatten().filter_map(|(path, entry)| {
        let name = path.strip_prefix("node_modules/")?;
        public(entry.get("resolved")).then(|| name.to_owned())
    });
    let tree = lock.get("dependencies").and_then(Value::as_object);
    let by_name = tree
        .into_iter()
        .flatten()
        .filter(|(_, entry)| public(entry.get("resolved")))
        .map(|(name, _)| name.clone());
    by_path.chain(by_name).collect()
}

/// `overrides` with only registry versions. `$name` may point at a dependency we keep.
pub fn clean_overrides(
    value: &Value,
    kept: &BTreeSet<&str>,
    refused: &mut Vec<String>,
) -> Option<Value> {
    let entries = value.as_object()?;
    let mut clean = Map::new();
    for (key, value) in entries {
        match value {
            Value::String(spec) => {
                let allowed = match spec.strip_prefix('$') {
                    Some(name) => kept.contains(name),
                    None => refused_spec(spec).is_none(),
                };
                if allowed {
                    clean.insert(key.clone(), value.clone());
                } else {
                    refused.push(shown(name_and_spec(key).0));
                }
            }
            Value::Object(_) => {
                if let Some(nested) = clean_overrides(value, kept, refused) {
                    clean.insert(key.clone(), nested);
                }
            }
            _ => refused.push(shown(name_and_spec(key).0)),
        }
    }
    (!clean.is_empty()).then(|| clean.into())
}

pub fn clean_lockfile(name: &str, bytes: &[u8]) -> Lockfile {
    clean_lockfile_with(name, bytes, &Registries::default())
}

/// The lockfile of the project at `root`, cleared also of what npm would take from another
/// registry that the project sets up: an entry without an address does not say so itself.
pub fn clean_project_lockfile(root: &Path, name: &str, bytes: &[u8]) -> Lockfile {
    let manifest: Value = read(&root.join("package.json"), "package.json")
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    clean_lockfile_with(name, bytes, &Registries::read(root, &manifest))
}

fn clean_lockfile_with(name: &str, bytes: &[u8], registries: &Registries) -> Lockfile {
    let mut refused = Vec::new();
    let mut confusable = None;
    let bytes = if name == "yarn.lock" {
        clean_yarn(
            &String::from_utf8_lossy(bytes),
            registries,
            &mut refused,
            &mut confusable,
        )
        .map(String::into_bytes)
    } else {
        serde_json::from_slice::<Value>(bytes)
            .ok()
            .and_then(|mut lock| {
                if let Some(packages) = lock.get_mut("packages").and_then(Value::as_object_mut) {
                    clean_packages(packages, registries, &mut refused, &mut confusable);
                }
                if let Some(lock) = lock.as_object_mut() {
                    let mut scopes = Vec::new();
                    clean_tree(
                        lock,
                        true,
                        registries,
                        &mut refused,
                        &mut confusable,
                        &mut scopes,
                    );
                }
                // Written again, so that npm reads exactly what was checked.
                serde_json::to_vec_pretty(&lock).ok()
            })
    };
    Lockfile {
        bytes,
        refused,
        confusable,
    }
}

/// The part of a registry address after the host; `None` for any other address.
fn registry_path(url: &str) -> Option<&str> {
    std::iter::once(REGISTRY)
        .chain(SAME_REGISTRY)
        .find_map(|prefix| url.strip_prefix(prefix))
}

/// Moves a registry address to its usual form.
fn to_usual_address(entry: &mut Value) {
    if let Some(Value::String(url)) = entry.get_mut("resolved")
        && let Some(path) = registry_path(url)
    {
        *url = format!("{REGISTRY}{path}");
    }
}

fn entry_problem(entry: &Value) -> Option<&'static str> {
    if entry.get("link").is_some_and(|l| l != &Value::Bool(false)) {
        return Some(BAD_SOURCE);
    }
    // An alias says here which package it fetches.
    if entry
        .get("name")
        .is_some_and(|n| !n.as_str().is_some_and(valid_name))
    {
        return Some(BAD_SOURCE);
    }
    let registry = match entry.get("resolved") {
        Some(Value::String(url)) => registry_path(url).is_some(),
        Some(_) => false,
        None => true,
    };
    if !registry {
        return Some(BAD_SOURCE);
    }
    match entry.get("version") {
        Some(Value::String(version)) => refused_spec(version),
        Some(_) => Some(BAD_SPEC),
        None => None,
    }
}

fn strip_specs(entry: &mut Value, tables: &[&str]) {
    for table in tables {
        if let Some(specs) = entry.get_mut(table).and_then(Value::as_object_mut) {
            specs.retain(|_, spec| spec.as_str().is_some_and(|s| refused_spec(s).is_none()));
        }
    }
}

/// The entry Node would load for `name` from the package at `from`.
fn installed_at(paths: &BTreeSet<String>, mut from: &str, name: &str) -> Option<String> {
    loop {
        let candidate = if from.is_empty() {
            format!("node_modules/{name}")
        } else {
            format!("{from}/node_modules/{name}")
        };
        if paths.contains(&candidate) {
            return Some(candidate);
        }
        if from.is_empty() {
            return None;
        }
        from = from
            .rsplit_once("/node_modules/")
            .map_or("", |(parent, _)| parent);
    }
}

/// `packages` of lockfile version 2 and 3.
fn clean_packages(
    packages: &mut Map<String, Value>,
    registries: &Registries,
    refused: &mut Vec<Refusal>,
    confusable: &mut Option<String>,
) {
    let mut dropped = BTreeMap::new();
    for (path, entry) in packages.iter_mut() {
        if path.is_empty() {
            continue;
        }
        // Anything outside `node_modules` is a folder of the project.
        let named = path.starts_with("node_modules/")
            && path
                .split("node_modules/")
                .skip(1)
                .all(|part| valid_name(part.trim_end_matches('/')));
        let problem = if named {
            to_usual_address(entry);
            let key = path.rsplit_once("node_modules/").map_or("", |(_, n)| n);
            entry_problem(entry).or_else(|| registries.problem(entry, key))
        } else {
            Some(BAD_SOURCE)
        };
        if let Some(reason) = problem {
            let name = path.rsplit_once("node_modules/").map_or("", |(_, n)| n);
            refused.push(Refusal {
                package: shown(name),
                direct: path.matches("node_modules/").count() == 1,
                reason,
            });
            dropped.insert(path.clone(), reason);
        }
    }
    let paths: BTreeSet<String> = packages.keys().cloned().collect();
    packages.retain(|path, _| !dropped.contains_key(path));
    for (path, entry) in packages.iter_mut() {
        strip_specs(entry, &TABLES);
        for table in TABLES {
            // The project's own list is matched by the package.json the build writes, and
            // what a dependency needs only for its own development is not installed.
            let needed = !path.is_empty() && table != "devDependencies";
            if let Some(specs) = entry.get_mut(table).and_then(Value::as_object_mut) {
                specs.retain(|name, _| {
                    let reason = installed_at(&paths, path, name).and_then(|at| dropped.get(&at));
                    if needed && reason.is_some() {
                        confusable.get_or_insert_with(|| shown(name));
                    }
                    reason.is_none()
                });
            }
        }
        if let Some(entry) = entry.as_object_mut() {
            entry.remove("workspaces");
            entry.remove("from");
        }
    }
}

/// `dependencies` of lockfile version 1 and 2, under the lockfile itself or one of its
/// entries. `scopes` says, level by level, why a name was dropped, if it was: an entry's
/// `requires` reaches the nearest copy, at its own level or any above.
fn clean_tree(
    node: &mut Map<String, Value>,
    direct: bool,
    registries: &Registries,
    refused: &mut Vec<Refusal>,
    confusable: &mut Option<String>,
    scopes: &mut Vec<BTreeMap<String, Option<&'static str>>>,
) {
    let mut own_level = false;
    if let Some(tree) = node.get_mut("dependencies").and_then(Value::as_object_mut) {
        let mut level = BTreeMap::new();
        tree.retain(|name, entry| {
            let problem = if valid_name(name) {
                to_usual_address(entry);
                entry_problem(entry).or_else(|| registries.problem(entry, name))
            } else {
                Some(BAD_SOURCE)
            };
            level.insert(name.clone(), problem);
            if let Some(reason) = problem {
                refused.push(Refusal {
                    package: shown(name),
                    direct,
                    reason,
                });
                return false;
            }
            strip_specs(entry, &["requires"]);
            if let Some(entry) = entry.as_object_mut() {
                entry.remove("from");
            }
            true
        });
        scopes.push(level);
        own_level = true;
        for entry in tree.values_mut().filter_map(Value::as_object_mut) {
            clean_tree(entry, false, registries, refused, confusable, scopes);
        }
    }
    if let Some(needs) = node.get_mut("requires").and_then(Value::as_object_mut) {
        needs.retain(|name, _| {
            let reason = scopes.iter().rev().find_map(|l| l.get(name)).copied();
            if reason.flatten().is_some() {
                confusable.get_or_insert_with(|| shown(name));
            }
            reason.flatten().is_none()
        });
    }
    if own_level {
        scopes.pop();
    }
}

/// Drops every block of a `yarn.lock` that names anything but the registry. Stricter than
/// the format needs, so that it does not matter how leniently npm reads it.
fn clean_yarn(
    text: &str,
    registries: &Registries,
    refused: &mut Vec<Refusal>,
    confusable: &mut Option<String>,
) -> Option<String> {
    // The newer format is one npm does not read.
    if text.contains("__metadata:") {
        return None;
    }
    let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
    for other in SAME_REGISTRY {
        text = text.replace(other, REGISTRY);
    }
    let unquote = |s: &str| s.trim().trim_matches(['"', '\'']).to_owned();
    let mut kept = Vec::new();
    let mut needed = BTreeSet::new();
    let mut elsewhere = Vec::new();
    for block in text.split("\n\n") {
        let (mut bad_source, mut bad_header, mut bad_need) = (false, false, false);
        let mut package = String::new();
        let mut addressed = false;
        // Whether any package the block stands for must not be fetched by name alone.
        let mut guarded = false;
        // Names this block also gives by version.
        let mut by_version = Vec::new();
        for line in block.lines().filter(|l| !l.trim_start().starts_with('#')) {
            let address = line.matches("://").count() != line.matches(REGISTRY).count();
            if !line.starts_with([' ', '\t']) {
                for key in line.trim_end_matches(':').split(", ") {
                    let key = unquote(key);
                    let (name, spec) = name_and_spec(&key);
                    if let Some(spec) = spec {
                        // An alias says which package it really is.
                        let alias = spec.strip_prefix("npm:");
                        let real = alias.map_or(name, |a| name_and_spec(a).0);
                        guarded |= registries.unsafe_to_guess(real);
                        if package.is_empty() {
                            package = name.to_owned();
                        }
                        match refused_spec(spec) {
                            Some(_) => bad_header = true,
                            None => by_version.push(name.to_owned()),
                        }
                    }
                }
                bad_header |= address;
                continue;
            }
            bad_source |= address;
            let trimmed = line.trim();
            let (field, value) = trimmed.split_once(' ').unwrap_or((trimmed, ""));
            if unquote(field) == "resolved" {
                addressed = true;
                bad_source |= !unquote(value).starts_with(REGISTRY);
            } else if line.starts_with("    ") {
                needed.insert(unquote(field));
                bad_need |= refused_spec(&unquote(value)).is_some();
            }
        }
        let private = !addressed && guarded;
        bad_source |= private;
        if !(bad_source || bad_header || bad_need) {
            kept.push(block);
            continue;
        }
        // Asked for by version, yet taken from elsewhere: the name exists somewhere else.
        if bad_source || bad_header {
            elsewhere.append(&mut by_version);
        }
        refused.push(Refusal {
            package: shown(&package),
            direct: true,
            reason: match (private, bad_source) {
                (true, _) => ELSEWHERE,
                (false, true) => BAD_SOURCE,
                (false, false) => BAD_SPEC,
            },
        });
    }
    *confusable = elsewhere
        .into_iter()
        .find(|name| needed.contains(name))
        .map(|name| shown(&name));
    Some(kept.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_versions_tags_and_aliases_are_installed() {
        for spec in [
            "1.2.3",
            "^5.0.0",
            "~1",
            ">=1.0.0 <2.0.0 || 3.x",
            "*",
            "",
            "latest",
            "v2.0.0-rc.1+build",
            "npm:ms@^2",
            "npm:@scope/pkg@1.0.0",
            "npm:ms",
        ] {
            assert_eq!(refused_spec(spec), None, "{spec}");
        }
        for spec in [
            "git+https://example.invalid/x.git",
            "git://example.invalid/x",
            "git@example.invalid:a/b.git",
            "github:user/repo",
            "user/repo",
            "user/repo#semver:^1",
            "https://example.invalid/x.tgz",
            "http://10.0.0.1/",
            "file:../x",
            "link:./x",
            "workspace:*",
            "./folder",
            "..",
            "~/x",
            "/abs",
            "C:\\x",
            "archive.tgz",
            "x.tar.gz",
            "npm:ms@file:x",
            "npm:../x@1",
        ] {
            assert!(refused_spec(spec).is_some(), "{spec}");
        }
    }

    #[test]
    fn a_version_1_lock_stops_requiring_what_was_dropped_at_any_depth() {
        let from = |url: &str| json!({ "version": "1.0.0", "resolved": url });
        let mirror = "https://npm.corp.invalid/private.tgz";
        let public = "https://registry.npmjs.org/x/-/x-1.0.0.tgz";
        let mut a = from(public);
        a["requires"] = json!({ "private": "^1", "b": "^1" });
        a["dependencies"] = json!({ "b": from(public) });
        a["dependencies"]["b"]["requires"] = json!({ "private": "^1" });
        // `c` asks for its own copy, which is from the registry.
        let mut c = from(public);
        c["requires"] = json!({ "private": "^2", "d": "^1" });
        c["dependencies"] = json!({ "private": from(public), "d": from(mirror) });
        let lock = json!({
            "lockfileVersion": 1,
            "requires": true,
            "dependencies": { "a": a, "c": c, "private": from(mirror) },
        });
        let cleaned = clean_lockfile("package-lock.json", lock.to_string().as_bytes());
        let kept: Value = serde_json::from_slice(&cleaned.bytes.unwrap()).unwrap();
        let tree = &kept["dependencies"];
        assert!(tree.get("private").is_none());
        assert_eq!(tree["a"]["requires"], json!({ "b": "^1" }));
        assert_eq!(tree["a"]["dependencies"]["b"]["requires"], json!({}));
        assert_eq!(tree["c"]["requires"], json!({ "private": "^2" }));
        assert_eq!(cleaned.confusable.as_deref(), Some("private"));
    }

    #[test]
    fn a_block_asked_for_by_version_and_by_path_still_counts_as_needed() {
        let lock = concat!(
            "\"private@^1\", \"private@file:./vendor/private\":\n",
            "  version \"1.0.0\"\n",
            "  resolved \"https://npm.corp.invalid/private-1.0.0.tgz\"\n",
            "\n",
            "\"a@^1\":\n",
            "  version \"1.0.0\"\n",
            "  resolved \"https://registry.npmjs.org/a/-/a-1.0.0.tgz\"\n",
            "  dependencies:\n",
            "    private \"^1\"\n",
        );
        let cleaned = clean_lockfile("yarn.lock", lock.as_bytes());
        assert_eq!(cleaned.confusable.as_deref(), Some("private"));
        // A folder dependency often has no address at all.
        let lock = lock.replace(
            "  resolved \"https://npm.corp.invalid/private-1.0.0.tgz\"\n",
            "",
        );
        let cleaned = clean_lockfile("yarn.lock", lock.as_bytes());
        assert_eq!(cleaned.confusable.as_deref(), Some("private"));
    }

    #[test]
    fn a_folder_package_others_ask_for_by_version_is_not_simply_left_out() {
        // Version 1 names a folder in `version`, with no address to judge it by.
        let v1 = json!({"lockfileVersion": 1, "dependencies": {
            "a": {"version": "1.0.0", "requires": {"private": "^1"}},
            "private": {"version": "file:vendor/private"}
        }});
        let v3 = json!({"lockfileVersion": 3, "packages": {
            "node_modules/a": {"version": "1.0.0", "dependencies": {"private": "^1"}},
            "node_modules/private": {"version": "file:vendor/private"}
        }});
        for lock in [v1, v3] {
            let cleaned = clean_lockfile("package-lock.json", lock.to_string().as_bytes());
            assert_eq!(cleaned.confusable.as_deref(), Some("private"), "{lock}");
        }
    }

    #[test]
    fn a_package_lock_keeps_only_registry_entries() {
        let lock = json!({
            "lockfileVersion": 3,
            "packages": {
                "": {"dependencies": {"a": "^1", "g": "git+https://x.invalid/g.git"}},
                "node_modules/a": {"version": "1.0.0", "resolved": "https://registry.yarnpkg.com/a/-/a-1.0.0.tgz",
                    "dependencies": {"b": "1", "evil": "file:/x"}},
                "node_modules/b": {"version": "1.0.0", "resolved": "http://10.0.0.1/b.tgz"},
                "node_modules/a/node_modules/c": {"version": "git+ssh://x.invalid/c"},
                "node_modules/l": {"link": true, "resolved": "packages/l"},
                "packages/l": {"version": "1.0.0"}
            },
            "dependencies": {"d": {"version": "file:../d"}, "e": {"version": "npm:ms@2.1.3",
                "requires": {"f": "github:u/f"}}}
        });
        let cleaned = clean_lockfile("package-lock.json", &serde_json::to_vec(&lock).unwrap());
        let text = String::from_utf8(cleaned.bytes.unwrap()).unwrap();
        for bad in [
            "10.0.0.1",
            "yarnpkg",
            "git+",
            "file:",
            "github:",
            "packages/l",
        ] {
            assert!(!text.contains(bad), "{bad}: {text}");
        }
        assert!(
            text.contains("https://registry.npmjs.org/a/-/a-1.0.0.tgz"),
            "{text}"
        );
        let direct: Vec<&str> = cleaned
            .refused
            .iter()
            .filter(|r| r.direct)
            .map(|r| r.package.as_str())
            .collect();
        assert_eq!(direct, ["b", "l", "d"]);
        assert_eq!(cleaned.refused.len(), 5);
        assert!(
            clean_lockfile("package-lock.json", b"{oops")
                .bytes
                .is_none()
        );
    }

    #[test]
    fn a_yarn_lock_keeps_only_registry_blocks() {
        let lock = "# yarn lockfile v1\n\n\n\
            a@^1:\r\n  version \"1.0.0\"\n  resolved \"https://registry.yarnpkg.com/a/-/a-1.0.0.tgz#abc\"\n  dependencies:\n    b \"~1\"\n\n\
            \"b@~1\":\n  version \"1.0.0\"\n  resolved \"http://elsewhere.invalid/b.tgz\"\n\n\
            \"g@git+https://x.invalid/g.git\":\n  version \"1.0.0\"\n\n\
            h@^1:\n  version \"1.0.0\"\n  dependencies:\n    i \"github:u/i\"\n\n\
            j@^1:\n  version \"1.0.0\"\n  \"resolved\" \"file:../j\"\n";
        let lock = lock.replace("\r\n", "\n");
        let cleaned = clean_lockfile("yarn.lock", lock.as_bytes());
        let text = String::from_utf8(cleaned.bytes.unwrap()).unwrap();
        assert!(
            text.contains("https://registry.npmjs.org/a/-/a-1.0.0.tgz"),
            "{text}"
        );
        for bad in ["elsewhere", "x.invalid", "github:", "file:"] {
            assert!(!text.contains(bad), "{bad}: {text}");
        }
        let names: Vec<&str> = cleaned.refused.iter().map(|r| r.package.as_str()).collect();
        assert_eq!(names, ["b", "g", "h", "j"]);
        assert!(
            clean_lockfile("yarn.lock", b"__metadata:\n  version: 6\n")
                .bytes
                .is_none()
        );
    }

    #[test]
    fn a_dropped_package_is_not_left_for_npm_to_find_elsewhere() {
        let lock = json!({"packages": {
            "node_modules/a": {"version": "1.0.0", "dependencies": {"private": "^1", "ok": "1"}},
            "node_modules/private": {"version": "1.0.0", "resolved": "https://registry.mycorp.invalid/p.tgz"},
            "node_modules/ok": {"version": "1.0.0"},
            "node_modules/b": {"version": "1.0.0", "dependencies": {"private": "^2"}},
            "node_modules/b/node_modules/private": {"version": "2.0.0"}
        }});
        let cleaned = clean_lockfile("package-lock.json", &serde_json::to_vec(&lock).unwrap());
        let out: Value = serde_json::from_slice(&cleaned.bytes.unwrap()).unwrap();
        let needs = |path: &str| out["packages"][path]["dependencies"].clone();
        assert_eq!(needs("node_modules/a"), json!({"ok": "1"}));
        // Its own copy comes from the registry, so it keeps it.
        assert_eq!(needs("node_modules/b"), json!({"private": "^2"}));
        assert_eq!(cleaned.confusable.as_deref(), Some("private"));
    }

    #[test]
    fn a_package_only_the_project_needs_is_simply_left_out() {
        let lock = json!({"packages": {
            "": {"dependencies": {"private": "^1", "a": "^1"}},
            // Needed by nothing that is installed: `a` only develops with it.
            "node_modules/a": {"version": "1.0.0", "devDependencies": {"private": "^1"}},
            "node_modules/private": {"version": "1.0.0", "resolved": "https://registry.mycorp.invalid/p.tgz"},
            // Asked for as the git repository it is, so no version of it is looked up.
            "node_modules/b": {"version": "1.0.0", "dependencies": {"forked": "github:u/forked"}},
            "node_modules/forked": {"version": "1.0.0", "resolved": "git+ssh://git@x.invalid/f.git"}
        }});
        let cleaned = clean_lockfile("package-lock.json", &serde_json::to_vec(&lock).unwrap());
        assert_eq!(cleaned.confusable, None);
        assert_eq!(cleaned.refused.len(), 2);
    }

    #[test]
    fn a_yarn_lock_that_cannot_leave_a_package_out_says_so() {
        let lock = "a@^1:\n  version \"1.0.0\"\n  dependencies:\n    private \"^1\"\n\n\
            private@^1:\n  version \"1.0.0\"\n  resolved \"https://registry.mycorp.invalid/p.tgz\"\n";
        let cleaned = clean_lockfile("yarn.lock", lock.as_bytes());
        assert_eq!(cleaned.confusable.as_deref(), Some("private"));
    }

    #[test]
    fn no_password_in_a_lockfile_reaches_a_message() {
        let secret = "git+https://user:hunter2@x.invalid/g.git";
        let yarn =
            format!("g@{secret}:\n  version \"1.0.0\"\n\n\"{secret}@1\":\n  version \"1\"\n");
        let json = serde_json::to_vec(&json!({
            "packages": {
                secret: {"version": "1.0.0"},
                format!("node_modules/{secret}"): {},
                "node_modules/n": {"name": secret, "version": "1.0.0"},
                "node_modules/v": {"version": [secret]}
            },
            "dependencies": {secret: {"version": "1.0.0"}}
        }))
        .unwrap();
        for (name, lock) in [
            ("yarn.lock", yarn.into_bytes()),
            ("package-lock.json", json),
        ] {
            let cleaned = clean_lockfile(name, &lock);
            let said = format!("{:?} {:?}", cleaned.refused, cleaned.confusable);
            assert!(!said.contains("hunter2"), "{said}");
            let kept = String::from_utf8(cleaned.bytes.unwrap()).unwrap();
            assert!(!kept.contains("hunter2"), "{kept}");
        }
        let mut refused = Vec::new();
        let overrides = json!({format!("o@{secret}"): secret, secret: 1});
        clean_overrides(&overrides, &BTreeSet::new(), &mut refused);
        assert!(!format!("{refused:?}").contains("hunter2"), "{refused:?}");
    }

    #[test]
    fn overrides_keep_only_registry_versions() {
        let overrides = json!({
            "a": "2.0.0",
            "b": "git+https://x.invalid/b.git",
            "c": {".": "1", "d": "file:x"},
            "e": "$kept",
            "f": "$dropped"
        });
        let mut refused = Vec::new();
        let clean = clean_overrides(&overrides, &BTreeSet::from(["kept"]), &mut refused);
        assert_eq!(
            clean.unwrap(),
            json!({"a": "2.0.0", "c": {".": "1"}, "e": "$kept"})
        );
        assert_eq!(refused, ["b", "d", "f"]);
    }
}
