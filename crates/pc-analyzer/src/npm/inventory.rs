//! Which packages a lockfile pins, for the dependency list, the vulnerability check and the
//! SBOM. Only what is certainly a version from the npm registry may be looked up: the name
//! of a private package must not leave the machine.

use super::{
    BAD_SOURCE, BAD_SPEC, ELSEWHERE, LOCKFILES, Registries, entry_problem, name_and_spec, read,
    refused_spec, registry_path, shown, valid_name,
};
use pc_core::Dependency;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const NOT_SAID: &str = "the lockfile does not say where it comes from";
const NOT_EXACT: &str = "the lockfile does not pin an exact version";
const FOLDER: &str = "it is a folder of the project, not a published package";
const OLD_YARN: &str = "this yarn.lock format is not supported";
const UNREADABLE: &str = "it cannot be read as a lockfile";
const OTHER_PACKAGE: &str = "the address in the lockfile is not that of this name and version";
const NOT_LOCKED: &str = "package.json asks for it and the lockfile does not have it";
const MAX_LICENSE: usize = 200;
/// Real trees are far shallower. A made-up one must not cost its whole depth per entry.
const MAX_BUNDLE_DEPTH: usize = 32;

/// One package as installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub dependency: Dependency,
    /// Why it is not looked up anywhere; `None` if it is a version from the npm registry.
    pub unknown_source: Option<&'static str>,
}

#[derive(Debug, Default)]
pub struct Inventory {
    /// The file the list comes from.
    pub lockfile: Option<String>,
    /// Sorted by name and version, each once.
    pub packages: Vec<Installed>,
    /// A lockfile that is there but gave no list, and why.
    pub unreadable: Option<(String, String)>,
    /// What belongs in the list and is not there, and why. While there is any, the list
    /// is not complete, however short it is.
    pub unlisted: Vec<(String, String)>,
}

/// What a lockfile gave.
struct Listed {
    packages: Vec<Installed>,
    /// Asked for by `package.json` and not in the lockfile.
    missing: Vec<String>,
    /// Entries of the lockfile that could not be read.
    dropped: usize,
}

/// What `package.json` asks for, by name, with the spec as written.
struct Declared<'a> {
    needed: BTreeMap<&'a str, &'a str>,
    development: BTreeMap<&'a str, &'a str>,
    /// What has to be installed: the spec that counts for each name.
    wanted: BTreeMap<&'a str, &'a str>,
}

impl<'a> Declared<'a> {
    fn of(manifest: &'a Value) -> Self {
        let tables = |names: &[&str]| {
            names
                .iter()
                .filter_map(|t| manifest.get(t).and_then(Value::as_object))
                .flatten()
                .map(|(name, spec)| (name.as_str(), spec.as_str().unwrap_or_default()))
                .collect()
        };
        Self {
            needed: tables(&["dependencies", "optionalDependencies", "peerDependencies"]),
            development: tables(&["devDependencies"]),
            // A later table wins, as it does for npm.
            wanted: tables(&["devDependencies", "dependencies", "optionalDependencies"]),
        }
    }

    fn names(&self, name: &str) -> bool {
        self.needed.contains_key(name) || self.development.contains_key(name)
    }

    /// The names asked for that `locked` does not find, given each with its spec.
    fn missing(&self, locked: impl Fn(&str, &str) -> bool) -> Vec<String> {
        self.wanted
            .iter()
            .filter(|(name, spec)| !locked(name, spec))
            .map(|(name, _)| shown(name))
            .collect()
    }
}

/// The installed packages of the project at `root`. Fails only on a `package.json` that
/// cannot be used; a lockfile that cannot is reported in the result.
pub fn inventory(root: &Path) -> Result<Inventory, String> {
    listing(root, None)
}

/// Like `inventory`, for a copy of the project in `original`. There, `.npmrc` says which
/// registries the project uses, and only knowing that can a lockfile entry without an
/// address be taken to be from the public one.
pub fn inventory_from(root: &Path, original: &Path) -> Result<Inventory, String> {
    listing(root, original.is_dir().then_some(original))
}

fn listing(root: &Path, original: Option<&Path>) -> Result<Inventory, String> {
    let manifest = match read(&root.join("package.json"), "package.json")? {
        Some(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|e| format!("package.json: {e}"))?
        }
        None => Value::Null,
    };
    let declared = Declared::of(&manifest);
    let registries = original.map(|original| Registries::read(original, &manifest));
    for name in LOCKFILES {
        let listed = match read(&root.join(name), name) {
            Ok(None) => continue,
            Ok(Some(bytes)) if name == "yarn.lock" => {
                yarn(&String::from_utf8_lossy(&bytes), &declared).map_err(str::to_owned)
            }
            Ok(Some(bytes)) => {
                package_lock(&bytes, &declared, registries.as_ref()).map_err(str::to_owned)
            }
            Err(why) => Err(why),
        };
        return Ok(match listed {
            Ok(listed) => {
                let mut unlisted: Vec<(String, String)> = listed
                    .missing
                    .into_iter()
                    .map(|missing| (missing, NOT_LOCKED.to_owned()))
                    .collect();
                if listed.dropped > 0 {
                    let why = format!("{} of its entries cannot be read", listed.dropped);
                    unlisted.push((name.to_owned(), why));
                }
                Inventory {
                    lockfile: Some(name.to_owned()),
                    packages: merged(listed.packages),
                    unreadable: None,
                    unlisted,
                }
            }
            Err(why) => Inventory {
                unreadable: Some((name.to_owned(), why)),
                ..Default::default()
            },
        });
    }
    Ok(Inventory::default())
}

/// The same version installed in several places is one package.
fn merged(packages: Vec<Installed>) -> Vec<Installed> {
    let mut unique: BTreeMap<(String, String, Option<&str>), Installed> = BTreeMap::new();
    for package in packages {
        let key = (
            package.dependency.name.clone(),
            package.dependency.version.clone(),
            package.unknown_source,
        );
        match unique.entry(key) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(package);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                let kept = &mut slot.get_mut().dependency;
                kept.direct |= package.dependency.direct;
                kept.dev &= package.dependency.dev;
                kept.license = kept.license.take().or(package.dependency.license);
            }
        }
    }
    unique.into_values().collect()
}

/// `1.2.3`, with an optional pre-release and build.
fn is_exact(version: &str) -> bool {
    if version.len() > 100 {
        return false;
    }
    let core = version.split_once('+').map_or(version, |(core, _)| core);
    let numbers = core.split_once('-').map_or(core, |(numbers, _)| numbers);
    version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
        && numbers.split('.').count() == 3
        && numbers
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Why a lockfile entry may not be looked up. `bundled` is one that came inside a public
/// package's own archive, and so has no address of its own.
fn source_problem(
    entry: &Value,
    name: &str,
    bundled: bool,
    registries: Option<&Registries>,
) -> Option<&'static str> {
    entry_problem(entry).or_else(|| {
        if entry.get("resolved").is_some() || bundled {
            return None;
        }
        match registries {
            Some(known) if known.elsewhere(name) => Some(ELSEWHERE),
            // What was installed is checked against this, so it names one published file.
            Some(_) if has_integrity(entry) => None,
            _ => Some(NOT_SAID),
        }
    })
}

fn has_integrity(entry: &Value) -> bool {
    let value = entry.get("integrity").and_then(Value::as_str);
    value.is_some_and(|v| v.starts_with("sha512-") || v.starts_with("sha1-"))
}

/// Whether a registry address downloads `name` at `version`. What is installed is what the
/// address says, whatever the lockfile calls it.
fn downloads(address: &str, name: &str, version: &str) -> bool {
    let Some(path) = registry_path(address) else {
        return false;
    };
    // Yarn appends a checksum, and may encode the slash of a scoped name.
    let path = path.split(['#', '?']).next().unwrap_or_default();
    let path = path
        .replace("%2f", "/")
        .replace("%2F", "/")
        .replace("%40", "@");
    let base = name.rsplit_once('/').map_or(name, |(_, base)| base);
    let without_build = version.split_once('+').map_or(version, |(v, _)| v);
    [version, without_build]
        .iter()
        .any(|v| path == format!("{name}/-/{base}-{v}.tgz"))
}

/// Refuses an entry whose address is for another package than it names.
fn checked(
    entry: &Value,
    name: &str,
    version: &str,
    problem: Option<&'static str>,
) -> Option<&'static str> {
    problem.or_else(|| {
        let address = entry.get("resolved").and_then(Value::as_str)?;
        (!downloads(address, name, version)).then_some(OTHER_PACKAGE)
    })
}

fn flag(entry: &Value, key: &str) -> bool {
    entry.get(key) == Some(&Value::Bool(true))
}

fn package(
    name: &str,
    version: &str,
    unknown_source: Option<&'static str>,
    direct: bool,
    dev: bool,
    license: Option<&str>,
) -> Installed {
    // Anything but a plain version may be an address, which may hold a password.
    let version = if is_exact(version) { version } else { "" };
    let unknown_source = unknown_source.or_else(|| (!valid_name(name)).then_some(BAD_SOURCE));
    Installed {
        unknown_source: unknown_source.or_else(|| version.is_empty().then_some(NOT_EXACT)),
        dependency: Dependency {
            name: shown(name),
            version: version.to_owned(),
            direct,
            dev,
            license: license.map(|l| {
                l.chars()
                    .filter(|c| !c.is_control())
                    .take(MAX_LICENSE)
                    .collect()
            }),
        },
    }
}

fn package_lock(
    bytes: &[u8],
    declared: &Declared<'_>,
    registries: Option<&Registries>,
) -> Result<Listed, &'static str> {
    let lock: Value = serde_json::from_slice(bytes).map_err(|_| UNREADABLE)?;
    let mut found = Vec::new();
    let missing = if let Some(packages) = lock.get("packages").and_then(Value::as_object) {
        from_packages(packages, declared, registries, &mut found);
        declared.missing(|name, _| packages.contains_key(&format!("node_modules/{name}")))
    } else if let Some(tree) = lock.get("dependencies").and_then(Value::as_object) {
        from_tree(tree, declared, registries, true, false, &mut found);
        declared.missing(|name, _| tree.contains_key(name))
    } else if lock.get("lockfileVersion").is_some() {
        declared.missing(|_, _| false)
    } else {
        return Err(UNREADABLE);
    };
    Ok(Listed {
        packages: found,
        missing,
        dropped: 0,
    })
}

/// Whether the nearest package around `path` that has an archive of its own is public.
fn inside_a_public_archive(
    packages: &Map<String, Value>,
    mut path: &str,
    registries: Option<&Registries>,
) -> bool {
    for _ in 0..MAX_BUNDLE_DEPTH {
        let Some((parent, _)) = path.rsplit_once("/node_modules/") else {
            break;
        };
        let Some(entry) = packages.get(parent) else {
            return false;
        };
        if !flag(entry, "inBundle") {
            let key = parent.rsplit_once("node_modules/").map_or("", |(_, n)| n);
            let name = entry.get("name").and_then(Value::as_str).unwrap_or(key);
            return source_problem(entry, name, false, registries).is_none();
        }
        path = parent;
    }
    false
}

/// The `packages` table of lockfile versions 2 and 3.
fn from_packages(
    packages: &Map<String, Value>,
    declared: &Declared<'_>,
    registries: Option<&Registries>,
    found: &mut Vec<Installed>,
) {
    for (path, entry) in packages {
        // The project itself and its workspaces are not dependencies.
        let Some((around, key)) = path.rsplit_once("node_modules/") else {
            continue;
        };
        let alias = entry.get("name").and_then(Value::as_str);
        let name = alias.filter(|n| valid_name(n)).unwrap_or(key);
        let bundled =
            flag(entry, "inBundle") && inside_a_public_archive(packages, path, registries);
        let named = path
            .split("node_modules/")
            .skip(1)
            .all(|part| valid_name(part.trim_end_matches('/')));
        let problem = if flag(entry, "link") {
            Some(FOLDER)
        } else if !named {
            Some(BAD_SOURCE)
        } else {
            source_problem(entry, name, bundled, registries)
        };
        let version = entry.get("version").and_then(Value::as_str).unwrap_or("");
        found.push(package(
            name,
            version,
            checked(entry, name, version, problem),
            around.is_empty() && declared.names(key),
            flag(entry, "dev"),
            entry.get("license").and_then(Value::as_str),
        ));
    }
}

/// The `dependencies` tree of lockfile version 1.
fn from_tree(
    tree: &Map<String, Value>,
    declared: &Declared<'_>,
    registries: Option<&Registries>,
    top: bool,
    around_is_public: bool,
    found: &mut Vec<Installed>,
) {
    for (key, entry) in tree {
        let version = entry.get("version").and_then(Value::as_str).unwrap_or("");
        // An alias says here which package it is.
        let (name, version) = match version.strip_prefix("npm:") {
            Some(alias) => {
                let (name, version) = name_and_spec(alias);
                (name, version.unwrap_or(""))
            }
            None => (key.as_str(), version),
        };
        let bundled = flag(entry, "bundled") && around_is_public;
        let problem = if valid_name(key) {
            source_problem(entry, name, bundled, registries)
        } else {
            Some(BAD_SOURCE)
        };
        found.push(package(
            name,
            version,
            checked(entry, name, version, problem),
            top && declared.names(key),
            flag(entry, "dev"),
            None,
        ));
        if let Some(nested) = entry.get("dependencies").and_then(Value::as_object) {
            from_tree(
                nested,
                declared,
                registries,
                false,
                problem.is_none(),
                found,
            );
        }
    }
}

#[derive(Default)]
struct Block {
    /// `(name, spec)`, as the header lists them.
    keys: Vec<(String, String)>,
    version: String,
    resolved: Option<String>,
    needs: Vec<(String, String)>,
}

fn unquote(text: &str) -> String {
    text.trim().trim_matches(['"', '\'']).to_owned()
}

/// The entries of a `yarn.lock`, and how many could not be read.
fn blocks(text: &str) -> (Vec<Block>, usize) {
    let mut blocks: Vec<Block> = Vec::new();
    let mut in_needs = false;
    for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
        if line.trim().is_empty() {
            continue;
        }
        if !line.starts_with([' ', '\t']) {
            let keys = line.trim_end_matches(':').split(", ").filter_map(|key| {
                let key = unquote(key);
                let (name, spec) = name_and_spec(&key);
                spec.map(|spec| (name.to_owned(), spec.to_owned()))
            });
            blocks.push(Block {
                keys: keys.collect(),
                ..Default::default()
            });
            continue;
        }
        let Some(block) = blocks.last_mut() else {
            continue;
        };
        let trimmed = line.trim();
        let (field, value) = trimmed.split_once(' ').unwrap_or((trimmed, ""));
        if line.starts_with("    ") {
            if in_needs {
                block.needs.push((unquote(field), unquote(value)));
            }
            continue;
        }
        in_needs = matches!(trimmed, "dependencies:" | "optionalDependencies:");
        match unquote(field).as_str() {
            "version" => block.version = unquote(value),
            "resolved" => block.resolved = Some(unquote(value)),
            _ => {}
        }
    }
    let all = blocks.len();
    blocks.retain(|b| !b.keys.is_empty());
    let dropped = all - blocks.len();
    (blocks, dropped)
}

/// The blocks reached from what `roots` asks for.
fn reached(
    blocks: &[Block],
    index: &BTreeMap<(&str, &str), usize>,
    roots: &BTreeMap<&str, &str>,
) -> BTreeSet<usize> {
    let mut queue: Vec<usize> = roots
        .iter()
        .filter_map(|(name, spec)| index.get(&(*name, *spec)).copied())
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(at) = queue.pop() {
        if seen.insert(at) {
            queue.extend(
                blocks[at]
                    .needs
                    .iter()
                    .filter_map(|(name, spec)| index.get(&(name.as_str(), spec.as_str())).copied()),
            );
        }
    }
    seen
}

/// `yarn.lock` of yarn 1.
fn yarn(text: &str, declared: &Declared<'_>) -> Result<Listed, &'static str> {
    if text.contains("__metadata:") {
        return Err(OLD_YARN);
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let (blocks, dropped) = blocks(&text);
    let has_content = text
        .lines()
        .any(|l| !l.trim().is_empty() && !l.starts_with('#'));
    if blocks.is_empty() && has_content {
        return Err(UNREADABLE);
    }
    let index: BTreeMap<(&str, &str), usize> = blocks
        .iter()
        .enumerate()
        .flat_map(|(at, b)| {
            b.keys
                .iter()
                .map(move |(n, s)| ((n.as_str(), s.as_str()), at))
        })
        .collect();
    let needed = reached(&blocks, &index, &declared.needed);
    let development = reached(&blocks, &index, &declared.development);
    let asked = |(name, spec): &(String, String)| {
        let same = |table: &BTreeMap<&str, &str>| table.get(name.as_str()) == Some(&spec.as_str());
        same(&declared.needed) || same(&declared.development)
    };
    // A block is filed under what was asked for, so a changed spec is found too.
    let missing = declared.missing(|name, spec| index.contains_key(&(name, spec)));
    let packages = blocks
        .iter()
        .enumerate()
        .map(|(at, block)| {
            let (key, spec) = &block.keys[0];
            let name = match spec.strip_prefix("npm:") {
                Some(alias) => name_and_spec(alias).0,
                None => key,
            };
            let by_version = block.keys.iter().all(|(_, s)| refused_spec(s).is_none());
            let problem = match &block.resolved {
                Some(url) if registry_path(url).is_none() => Some(BAD_SOURCE),
                _ if !by_version => Some(BAD_SPEC),
                None => Some(NOT_SAID),
                Some(url) if !downloads(url, name, &block.version) => Some(OTHER_PACKAGE),
                Some(_) => None,
            };
            package(
                name,
                &block.version,
                problem,
                block.keys.iter().any(asked),
                development.contains(&at) && !needed.contains(&at),
                None,
            )
        })
        .collect();
    Ok(Listed {
        packages,
        missing,
        dropped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    /// `name@version`, with marks for direct, development only and not looked up.
    fn listed(inventory: &Inventory) -> Vec<String> {
        inventory
            .packages
            .iter()
            .map(|p| {
                let d = &p.dependency;
                let mut text = format!("{}@{}", d.name, d.version);
                for (mark, on) in [
                    (" direct", d.direct),
                    (" dev", d.dev),
                    (" unknown", p.unknown_source.is_some()),
                ] {
                    if on {
                        text.push_str(mark);
                    }
                }
                text
            })
            .collect()
    }

    fn address(host: &str, name: &str, version: &str) -> String {
        let base = name.rsplit_once('/').map_or(name, |(_, base)| base);
        format!("https://{host}/{name}/-/{base}-{version}.tgz")
    }

    fn registry(name: &str, version: &str) -> Value {
        let url = address("registry.npmjs.org", name, version);
        json!({ "version": version, "resolved": url })
    }

    #[test]
    fn a_package_lock_lists_what_is_installed_and_where_it_comes_from() {
        let manifest = json!({
            "dependencies": { "express": "^5", "@corp/ui": "^1", "alias": "npm:ms@^2" },
            "devDependencies": { "typescript": "^5" }
        });
        let mut express = registry("express", "5.1.0");
        express["license"] = json!("MIT");
        let mut typescript = registry("typescript", "5.9.3");
        typescript["dev"] = json!(true);
        let mut alias = registry("ms", "2.1.3");
        alias["name"] = json!("ms");
        let mut bundler = registry("bundler", "1.0.0");
        bundler["devOptional"] = json!(true);
        let lock = json!({ "lockfileVersion": 3, "packages": {
            "": {},
            "packages/own": { "version": "1.0.0" },
            "node_modules/own": { "link": true, "resolved": "packages/own" },
            "node_modules/express": express,
            "node_modules/typescript": typescript,
            "node_modules/alias": alias,
            "node_modules/express/node_modules/ms": registry("ms", "2.1.3"),
            "node_modules/bundler": bundler,
            "node_modules/bundler/node_modules/inside": { "version": "3.0.0", "inBundle": true },
            "node_modules/@corp/ui": {
                "version": "1.2.0", "resolved": "https://npm.corp.invalid/ui.tgz"
            },
            "node_modules/unsaid": { "version": "1.0.0" },
            "node_modules/forked": {
                "version": "git+https://user:hunter2@x.invalid/f.git"
            }
        }});
        let dir = project(&[
            ("package.json", &manifest.to_string()),
            ("package-lock.json", &lock.to_string()),
        ]);
        let found = inventory(dir.path()).unwrap();
        assert_eq!(found.lockfile.as_deref(), Some("package-lock.json"));
        assert_eq!(
            listed(&found),
            [
                "@corp/ui@1.2.0 direct unknown",
                "bundler@1.0.0",
                "express@5.1.0 direct",
                "forked@ unknown",
                "inside@3.0.0",
                "ms@2.1.3 direct",
                "own@ unknown",
                "typescript@5.9.3 direct dev",
                "unsaid@1.0.0 unknown",
            ]
        );
        let express = &found.packages[2];
        assert_eq!(express.dependency.license.as_deref(), Some("MIT"));
        assert!(!format!("{found:?}").contains("hunter2"));
    }

    /// As `omit-lockfile-registry-resolved` writes an entry.
    fn unaddressed(version: &str) -> Value {
        json!({ "version": version, "integrity": "sha512-AAAA" })
    }

    #[test]
    fn an_entry_without_an_address_is_public_only_if_no_other_registry_is_set_up() {
        let lock = json!({ "lockfileVersion": 3, "packages": {
            "node_modules/express": unaddressed("5.1.0"),
            "node_modules/@corp/ui": unaddressed("1.0.0"),
            "node_modules/@open/kit": unaddressed("2.0.0"),
            "node_modules/bare": { "version": "1.0.0" }
        }});
        let files = [("package-lock.json", lock.to_string())];
        let copy = project(&[(files[0].0, &files[0].1)]);
        let original = |npmrc: &str| project(&[(".npmrc", npmrc)]);

        // Without the original nothing says which registry the project uses.
        assert_eq!(
            listed(&inventory(copy.path()).unwrap()),
            [
                "@corp/ui@1.0.0 unknown",
                "@open/kit@2.0.0 unknown",
                "bare@1.0.0 unknown",
                "express@5.1.0 unknown",
            ]
        );
        let scoped = original(
            "; a comment\n@corp:registry = https://npm.corp.invalid/\n\
             //npm.corp.invalid/:_authToken=hunter2\n",
        );
        let found = inventory_from(copy.path(), scoped.path()).unwrap();
        assert_eq!(
            listed(&found),
            [
                "@corp/ui@1.0.0 unknown",
                "@open/kit@2.0.0",
                "bare@1.0.0 unknown",
                "express@5.1.0",
            ]
        );
        assert_eq!(found.packages[0].unknown_source, Some(ELSEWHERE));
        assert!(!format!("{found:?}").contains("hunter2"));

        // Another default registry, with one scope that stays public.
        let proxied = original(
            "registry=https://proxy.corp.invalid/npm/\n\
             @open:registry=https://registry.npmjs.org\n",
        );
        assert_eq!(
            listed(&inventory_from(copy.path(), proxied.path()).unwrap()),
            [
                "@corp/ui@1.0.0 unknown",
                "@open/kit@2.0.0",
                "bare@1.0.0 unknown",
                "express@5.1.0 unknown",
            ]
        );
    }

    #[test]
    fn settings_that_cannot_be_read_or_name_a_private_scope_keep_names_out() {
        let manifest = json!({ "dependencies": {
            "@corp/ui": "^1", "@corp/locked": "^1", "express": "^5", "alias": "npm:@corp/x@^1"
        }});
        let lock = json!({ "lockfileVersion": 3, "packages": {
            "node_modules/@corp/locked": registry("@corp/locked", "1.0.0"),
            "node_modules/express": unaddressed("5.1.0")
        }});
        let dir = project(&[
            ("package.json", &manifest.to_string()),
            ("package-lock.json", &lock.to_string()),
            (".npmrc", "@corp:registry=https://npm.corp.invalid/\n"),
        ]);
        let names: Vec<String> = ["@corp/ui", "@corp/locked", "express", "alias"]
            .map(str::to_owned)
            .to_vec();
        let refused = super::super::refused_packages(dir.path(), &names).unwrap();
        assert_eq!(
            refused.into_keys().collect::<Vec<_>>(),
            ["@corp/ui", "alias"]
        );
        // A yarn block without an address, in a private scope.
        let yarn = "\"@corp/ui@^1\":\n  version \"1.0.0\"\n";
        let cleaned =
            super::super::clean_project_lockfile(dir.path(), "yarn.lock", yarn.as_bytes());
        assert_eq!(cleaned.refused[0].reason, ELSEWHERE);

        // A transitive alias into the private scope.
        let yarn = "\"alias@npm:@corp/x@^1\":\n  version \"1.0.0\"\n";
        let cleaned =
            super::super::clean_project_lockfile(dir.path(), "yarn.lock", yarn.as_bytes());
        assert_eq!(cleaned.refused[0].reason, ELSEWHERE);

        // A folder where the settings should be: they are there and cannot be read.
        let broken = project(&[(".npmrc/keep", "")]);
        let found = inventory_from(dir.path(), broken.path()).unwrap();
        assert_eq!(
            listed(&found),
            ["@corp/locked@1.0.0 direct", "express@5.1.0 direct unknown"]
        );
        // Nor is any name without an address installed then, scoped or not.
        let unreadable = project(&[("package.json", &manifest.to_string()), (".npmrc/keep", "")]);
        let refused = super::super::refused_packages(unreadable.path(), &names).unwrap();
        assert_eq!(refused.len(), names.len(), "{refused:?}");

        assert_eq!(
            super::super::registry_settings(
                "//npm.corp.invalid/:_authToken=hunter2\n\
                 @corp:registry=\"https://me:hunter2@npm.corp.invalid/a?token=hunter2\"\n\
                 registry = https://registry.npmjs.org/\n\
                 @bad scope:registry=https://x.invalid/\n"
            ),
            "@corp:registry=https://npm.corp.invalid/a\nregistry=https://registry.npmjs.org/\n"
        );
    }

    #[test]
    fn publish_config_and_a_missing_original_keep_names_in() {
        let manifest = json!({ "name": "@corp/app", "publishConfig": {
            "registry": "https://npm.corp.invalid/"
        }});
        let lock = json!({ "lockfileVersion": 1, "dependencies": {
            "@corp/ui": unaddressed("1.0.0"),
            "express": unaddressed("5.1.0")
        }});
        let dir = project(&[
            ("package.json", &manifest.to_string()),
            ("package-lock.json", &lock.to_string()),
        ]);
        assert_eq!(
            listed(&inventory_from(dir.path(), dir.path()).unwrap()),
            ["@corp/ui@1.0.0 unknown", "express@5.1.0"]
        );
        let gone = dir.path().join("no-such-folder");
        assert_eq!(
            listed(&inventory_from(dir.path(), &gone).unwrap()),
            ["@corp/ui@1.0.0 unknown", "express@5.1.0 unknown"]
        );
    }

    #[test]
    fn a_package_is_only_looked_up_if_its_address_downloads_it() {
        let lock = json!({ "lockfileVersion": 3, "packages": {
            // Named as one package, downloading another, or another version of it.
            "node_modules/express": registry("evil", "1.0.0"),
            "node_modules/@corp/secret": registry("ms", "2.1.3"),
            "node_modules/ms": {
                "version": "2.1.3",
                "resolved": address("registry.npmjs.org", "ms", "0.7.0")
            },
            "node_modules/@types/node": {
                "version": "24.0.0",
                "resolved": "https://registry.npmjs.org/@types%2fnode/-/node-24.0.0.tgz"
            }
        }});
        let dir = project(&[("package-lock.json", &lock.to_string())]);
        assert_eq!(
            listed(&inventory(dir.path()).unwrap()),
            [
                "@corp/secret@2.1.3 unknown",
                "@types/node@24.0.0",
                "express@1.0.0 unknown",
                "ms@2.1.3 unknown",
            ]
        );
    }

    #[test]
    fn a_version_1_lock_is_read_with_its_nesting_and_aliases() {
        let mut debug = registry("debug", "4.3.4");
        debug["dependencies"] = json!({ "ms": registry("ms", "2.1.2") });
        let mut alias = registry("ms", "2.0.0");
        alias["version"] = json!("npm:ms@2.0.0");
        let mut private = registry("secret", "1.0.0");
        private["resolved"] = json!("https://npm.corp.invalid/s.tgz");
        private["dependencies"] = json!({ "inside": { "version": "1.0.0", "bundled": true } });
        let lock = json!({ "lockfileVersion": 1, "dependencies": {
            "debug": debug, "old-ms": alias, "secret": private
        }});
        let dir = project(&[
            (
                "package.json",
                r#"{"dependencies":{"debug":"4","old-ms":"npm:ms@2.0.0"}}"#,
            ),
            ("package-lock.json", &lock.to_string()),
        ]);
        assert_eq!(
            listed(&inventory(dir.path()).unwrap()),
            [
                "debug@4.3.4 direct",
                // Bundled inside a package that is not public, so not public either.
                "inside@1.0.0 unknown",
                "ms@2.0.0 direct",
                "ms@2.1.2",
                "secret@1.0.0 unknown",
            ]
        );
    }

    #[test]
    fn a_yarn_lock_tells_development_packages_apart_by_who_needs_them() {
        let block = |keys: &str, name: &str, version: &str, needs: &str| {
            let needs = if needs.is_empty() {
                String::new()
            } else {
                format!("  dependencies:\n    {needs}\n")
            };
            let url = address("registry.yarnpkg.com", name, version);
            format!("{keys}:\n  version \"{version}\"\n  resolved \"{url}#abc123\"\n{needs}\n")
        };
        let lock = format!(
            "# yarn lockfile v1\n\n\n{}{}{}{}{}\
             \"@corp/ui@^1\":\n  version \"1.0.0\"\n  resolved \"https://npm.corp.invalid/u.tgz\"\n",
            block("express@^5", "express", "5.1.0", "ms \"^2\""),
            block("jest@^29", "jest", "29.0.0", "helper \"^1\""),
            block("helper@^1", "helper", "1.0.0", "ms \"^2\""),
            block("ms@^2", "ms", "2.1.3", ""),
            block("\"old-ms@npm:ms@^1\"", "ms", "1.0.0", ""),
        );
        let manifest = r#"{"dependencies":{"express":"^5","old-ms":"npm:ms@^1","@corp/ui":"^1"},
            "devDependencies":{"jest":"^29"}}"#;
        let dir = project(&[("package.json", manifest), ("yarn.lock", &lock)]);
        assert_eq!(
            listed(&inventory(dir.path()).unwrap()),
            [
                "@corp/ui@1.0.0 direct unknown",
                "express@5.1.0 direct",
                "helper@1.0.0 dev",
                "jest@29.0.0 direct dev",
                "ms@1.0.0 direct",
                // Also needed to run, so not for development only.
                "ms@2.1.3",
            ]
        );
    }

    fn unlisted(files: &[(&str, &str)]) -> Vec<String> {
        let dir = project(files);
        let found = inventory(dir.path()).unwrap();
        found.unlisted.into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn what_package_json_asks_for_and_the_lockfile_lacks_is_said() {
        let manifest = r#"{"dependencies":{"lodash":"4.17.4","old-ms":"npm:ms@^1"},
            "devDependencies":{"jest":"^29"},"optionalDependencies":{"fsevents":"^2"},
            "peerDependencies":{"react":"*"}}"#;
        let all = ["fsevents", "jest", "lodash", "old-ms"];
        for lock in [
            r#"{"lockfileVersion":3,"packages":{}}"#,
            r#"{"lockfileVersion":1,"dependencies":{}}"#,
            r#"{"lockfileVersion":3}"#,
            // A copy further down does not satisfy the project.
            r#"{"lockfileVersion":3,"packages":{"node_modules/a/node_modules/lodash":{},
                "node_modules/ms":{}}}"#,
        ] {
            let files = [("package.json", manifest), ("package-lock.json", lock)];
            assert_eq!(unlisted(&files), all, "{lock}");
        }
        // An alias is found under the name `package.json` gives it.
        let lock = r#"{"lockfileVersion":3,"packages":{"node_modules/old-ms":{},
            "node_modules/jest":{},"node_modules/fsevents":{},"node_modules/lodash":{}}}"#;
        let files = [("package.json", manifest), ("package-lock.json", lock)];
        assert!(unlisted(&files).is_empty());
        // yarn.lock files an entry under the spec, so one that has since changed is found.
        let lock = "lodash@^3:\n  version \"3.0.0\"\n\n\"old-ms@npm:ms@^1\":\n  \
                    version \"1.0.0\"\n\njest@^29:\n  version \"29.0.0\"\n\n\
                    fsevents@^2:\n  version \"2.0.0\"\n";
        let files = [("package.json", manifest), ("yarn.lock", lock)];
        assert_eq!(unlisted(&files), ["lodash"]);
    }

    #[test]
    fn a_yarn_entry_that_cannot_be_read_is_counted() {
        let lock = "ms@^2:\n  version \"2.1.3\"\n\nnot an entry:\n  version \"1.0.0\"\n";
        let dir = project(&[("yarn.lock", lock)]);
        let found = inventory(dir.path()).unwrap();
        assert_eq!(found.packages.len(), 1);
        assert_eq!(
            found.unlisted,
            [(
                "yarn.lock".to_owned(),
                "1 of its entries cannot be read".to_owned()
            )]
        );
    }

    #[test]
    fn a_crafted_lockfile_is_listed_quickly() {
        // A version of many megabytes on the package around 200,000 bundled ones.
        let mut lock =
            String::from(r#"{"lockfileVersion":3,"packages":{"node_modules/p":{"version":" "#);
        lock.push_str(&"1".repeat(9 * 1024 * 1024));
        lock.push_str(r#""}"#);
        for n in 0..200_000 {
            lock.push_str(&format!(
                r#","node_modules/p/node_modules/{n}":{{"inBundle":true}}"#
            ));
        }
        lock.push_str("}}");
        assert!((lock.len() as u64) < super::super::MAX_LOCKFILE_BYTES);
        let dir = project(&[("package-lock.json", &lock)]);
        let started = std::time::Instant::now();
        let found = inventory(dir.path()).unwrap();
        let took = started.elapsed();
        println!("a {} byte lockfile was listed in {took:?}", lock.len());
        assert!(took < std::time::Duration::from_secs(60), "{took:?}");
        assert_eq!(found.packages.len(), 200_001);
    }

    #[test]
    fn no_lockfile_and_an_unreadable_one_are_said_apart_from_an_empty_list() {
        let none = project(&[("package.json", "{}")]);
        let found = inventory(none.path()).unwrap();
        assert!(found.lockfile.is_none() && found.unreadable.is_none());
        for (name, text) in [
            ("package-lock.json", "{ not json"),
            ("package-lock.json", "{}"),
            ("yarn.lock", "__metadata:\n  version: 6\n"),
            ("yarn.lock", "  stray\nnonsense\n"),
        ] {
            let dir = project(&[("package.json", "{}"), (name, text)]);
            let found = inventory(dir.path()).unwrap();
            assert!(found.lockfile.is_none(), "{text}");
            assert_eq!(found.unreadable.unwrap().0, name, "{text}");
        }
        let empty = project(&[("package-lock.json", r#"{"lockfileVersion":1}"#)]);
        let found = inventory(empty.path()).unwrap();
        assert_eq!(found.lockfile.as_deref(), Some("package-lock.json"));
        assert!(found.packages.is_empty());
    }

    #[test]
    fn the_fixture_has_only_public_packages() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/vuln-express");
        let found = inventory(&root).unwrap();
        assert!(found.packages.len() > 50, "{}", found.packages.len());
        assert!(found.packages.iter().all(|p| p.unknown_source.is_none()));
        assert!(found.unlisted.is_empty(), "{:?}", found.unlisted);
        assert!(
            found
                .packages
                .iter()
                .any(|p| p.dependency.name == "express" && p.dependency.direct)
        );
    }
}
