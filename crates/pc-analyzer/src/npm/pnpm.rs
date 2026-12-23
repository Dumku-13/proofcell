//! `pnpm-lock.yaml` written as the `package-lock.json` npm reads, so that everything that
//! checks, lists and installs a lockfile applies to it. The versions and checksums are
//! pnpm's; where each copy goes in `node_modules` is decided here, the way npm would.

use super::name_and_spec;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const UNKNOWN_VERSION: &str = "only lockfile versions 6 and 9 of pnpm are read";
const TANGLED: &str = "it is too large or too tangled to read";
/// pnpm nests five deep. A made-up file must not cost a level of the stack per space.
const MAX_DEPTH: usize = 12;
const MAX_PLACED: usize = 30_000;
const MAX_NESTING: usize = 40;
/// Every dependency of every placed copy waits its turn, so many aliases of a package with
/// many dependencies multiply: these bound how many, and what their names add up to.
const MAX_QUEUED: usize = 200_000;
const MAX_QUEUED_BYTES: usize = 32 * 1024 * 1024;
/// npm's own limit on a package name.
const MAX_NAME: usize = 214;

pub(super) struct Converted {
    pub lock: Vec<u8>,
    /// What npm will not do as pnpm would.
    pub notes: Vec<&'static str>,
}

fn unquoted(text: &str) -> &str {
    let text = text.trim();
    for quote in ['\'', '"'] {
        if let Some(inner) = text.strip_prefix(quote).and_then(|t| t.strip_suffix(quote)) {
            return inner;
        }
    }
    text
}

/// The parts of `a, 'b, c', d`.
fn comma_separated(text: &str) -> Vec<&str> {
    let (mut parts, mut start, mut quote) = (Vec::new(), 0, None);
    for (at, c) in text.char_indices() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == ',' => {
                parts.push(&text[start..at]);
                start = at + 1;
            }
            None => {}
        }
    }
    parts.push(&text[start..]);
    parts.retain(|p| !p.trim().is_empty());
    parts
}

/// `key: value`, where either may be quoted.
fn key_and_value(line: &str) -> Option<(&str, &str)> {
    let after_key = match line.chars().next()? {
        quote @ ('\'' | '"') => line[1..].find(quote)? + 2,
        _ => 0,
    };
    let rest = &line[after_key..];
    let colon = after_key
        + rest
            .find(": ")
            .or_else(|| rest.ends_with(':').then(|| rest.len() - 1))?;
    Some((unquoted(&line[..colon]), line[colon + 1..].trim()))
}

fn scalar(text: &str) -> Value {
    if let Some(inner) = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        let items = comma_separated(inner).into_iter();
        return items.map(|i| Value::from(unquoted(i))).collect();
    }
    if let Some(inner) = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
        let items = comma_separated(inner).into_iter();
        let pairs = items.filter_map(|i| key_and_value(i.trim()));
        return Value::Object(
            pairs
                .map(|(k, v)| (k.to_owned(), unquoted(v).into()))
                .collect(),
        );
    }
    unquoted(text).into()
}

/// The part of YAML that pnpm writes: nested mappings, lists of names, one-line collections.
fn parse(text: &str) -> Result<Value, &'static str> {
    struct Open {
        indent: usize,
        key: String,
        value: Value,
    }
    fn close(open: &mut Vec<Open>, to: usize, root: &mut Map<String, Value>) {
        while open.last().is_some_and(|o| o.indent >= to) {
            let Some(done) = open.pop() else { break };
            let parent = match open.last_mut() {
                Some(parent) => parent.value.as_object_mut(),
                None => Some(&mut *root),
            };
            if let Some(parent) = parent {
                parent.insert(done.key, done.value);
            }
        }
    }
    let mut root = Map::new();
    let mut open: Vec<Open> = Vec::new();
    // The lines of a text written over several lines, which nothing here reads.
    let mut skip_deeper_than = None;
    for line in text.lines() {
        let trimmed = line.trim();
        let indent = line.len() - line.trim_start_matches(' ').len();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" {
            continue;
        }
        if skip_deeper_than.is_some_and(|d| indent > d) {
            continue;
        }
        skip_deeper_than = None;
        if let Some(item) = trimmed.strip_prefix("- ") {
            // A list under the last key, which looked like a mapping until now.
            close(&mut open, indent + 1, &mut root);
            if let Some(last) = open.last_mut() {
                if last.value.as_object().is_some_and(Map::is_empty) {
                    last.value = Value::Array(Vec::new());
                }
                if let Some(list) = last.value.as_array_mut() {
                    list.push(unquoted(item).into());
                }
            }
            continue;
        }
        close(&mut open, indent, &mut root);
        let Some((key, value)) = key_and_value(trimmed) else {
            continue;
        };
        if open.len() >= MAX_DEPTH {
            return Err(TANGLED);
        }
        let value = if value.is_empty() {
            Value::Object(Map::new())
        } else {
            if value.starts_with(['|', '>']) {
                skip_deeper_than = Some(indent);
            }
            scalar(value)
        };
        open.push(Open {
            indent,
            key: key.to_owned(),
            value,
        });
    }
    close(&mut open, 0, &mut root);
    Ok(root.into())
}

/// `1.2.3(peer@4.0.0)` without what says which peers it was resolved with.
fn without_peers(text: &str) -> &str {
    text.split_once('(').map_or(text, |(bare, _)| bare)
}

/// A folder of the project, or of the machine that wrote the lockfile.
fn is_local(reference: &str) -> bool {
    ["link:", "file:", "workspace:"]
        .iter()
        .any(|p| reference.starts_with(p))
}

struct Lock {
    v6: bool,
    yaml: Value,
}

/// One dependency as the lockfile refers to it.
struct Found {
    /// The key of what it needs, peers and all.
    key: String,
    /// The name it is published under, which an alias differs from.
    name: String,
    version: String,
}

impl Lock {
    fn find(&self, asked_as: &str, reference: &str) -> Found {
        let starts_with_a_digit = reference.starts_with(|c: char| c.is_ascii_digit());
        let is_address = reference.contains("://") || reference.starts_with("git");
        let (key, name) = if starts_with_a_digit || is_local(reference) {
            let slash = if self.v6 { "/" } else { "" };
            (
                format!("{slash}{asked_as}@{reference}"),
                asked_as.to_owned(),
            )
        } else if self.v6 {
            let name = match reference.strip_prefix('/') {
                Some(alias) => name_and_spec(without_peers(alias)).0,
                None => asked_as,
            };
            (reference.to_owned(), name.to_owned())
        } else if is_address {
            (format!("{asked_as}@{reference}"), asked_as.to_owned())
        } else {
            let name = name_and_spec(without_peers(reference)).0;
            (reference.to_owned(), name.to_owned())
        };
        let info = self.info(&key);
        let written = info.and_then(|i| i.get("version")?.as_str());
        let bare = without_peers(key.strip_prefix('/').unwrap_or(&key));
        let version = written
            .or_else(|| name_and_spec(bare).1)
            .unwrap_or(reference);
        Found {
            version: version.to_owned(),
            key,
            name,
        }
    }

    /// Where it comes from and what it runs on.
    fn info(&self, key: &str) -> Option<&Value> {
        let packages = self.yaml.get("packages")?;
        packages
            .get(key)
            .or_else(|| packages.get(without_peers(key)))
    }

    /// What it needs: with version 9 that is listed apart from `info`.
    fn needs(&self, key: &str) -> Option<&Value> {
        let table = if self.v6 { "packages" } else { "snapshots" };
        self.yaml.get(table)?.get(key)
    }

    /// `name` and reference of each dependency in `table`, with whether it may be left out.
    fn listed<'a>(of: Option<&'a Value>, table: &str) -> Vec<(&'a str, &'a str)> {
        let entries = of.and_then(|o| o.get(table)?.as_object());
        let one = |(name, value): (&'a String, &'a Value)| {
            // The project's own entries also say what was asked for.
            let reference = value.get("version").unwrap_or(value).as_str()?;
            Some((name.as_str(), reference))
        };
        entries.into_iter().flatten().filter_map(one).collect()
    }
}

/// One copy in `node_modules`.
struct Placed {
    identity: String,
    entry: Map<String, Value>,
    /// Paths of what it needs, and whether that may be left out.
    needs: Vec<(String, bool)>,
}

/// The copy Node would load for `name` from the folder `from`.
fn visible<'a>(
    placed: &'a BTreeMap<String, Placed>,
    mut from: &str,
    name: &str,
) -> Option<(String, &'a Placed)> {
    loop {
        let path = if from.is_empty() {
            format!("node_modules/{name}")
        } else {
            format!("{from}/node_modules/{name}")
        };
        if let Some(found) = placed.get(&path) {
            return Some((path, found));
        }
        if from.is_empty() {
            return None;
        }
        from = from
            .rsplit_once("/node_modules/")
            .map_or("", |(parent, _)| parent);
    }
}

fn entry_of(lock: &Lock, asked_as: &str, found: &Found) -> Map<String, Value> {
    let info = lock.info(&found.key);
    let mut entry = Map::new();
    if found.name != asked_as {
        entry.insert("name".to_owned(), found.name.clone().into());
    }
    entry.insert("version".to_owned(), found.version.clone().into());
    let resolution = info.and_then(|i| i.get("resolution"));
    let text = |key: &str| resolution.and_then(|r| r.get(key)?.as_str());
    // An address only where pnpm wrote one. Without one npm asks the registry it is set up
    // with, and so does whoever checks where this may be fetched from.
    if let Some(repository) = text("repo") {
        entry.insert("resolved".to_owned(), format!("git+{repository}").into());
    } else if let Some(address) = text("tarball") {
        entry.insert("resolved".to_owned(), address.into());
    } else if is_local(without_peers(&found.key))
        || text("directory").is_some()
        || found.key.contains("@link:")
        || found.key.contains("@file:")
    {
        entry.insert("link".to_owned(), true.into());
    }
    if let Some(integrity) = text("integrity") {
        entry.insert("integrity".to_owned(), integrity.into());
    }
    for key in ["os", "cpu", "libc"] {
        if let Some(value) = info.and_then(|i| i.get(key)) {
            entry.insert(key.to_owned(), value.clone());
        }
    }
    if info.and_then(|i| i.get("requiresBuild")?.as_str()) == Some("true") {
        entry.insert("hasInstallScript".to_owned(), true.into());
    }
    entry
}

/// The spec that asks for exactly what is placed.
fn exact(asked_as: &str, found: &Found) -> Value {
    if found.name == asked_as {
        found.version.clone().into()
    } else {
        format!("npm:{}@{}", found.name, found.version).into()
    }
}

/// Everything reached from `from`, going on through what may be left out only if `optional`.
fn reached(
    placed: &BTreeMap<String, Placed>,
    from: &[(String, bool)],
    optional: bool,
) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut queue: Vec<&(String, bool)> = from.iter().collect();
    while let Some((path, may_be_left_out)) = queue.pop() {
        if (optional || !may_be_left_out)
            && found.insert(path.clone())
            && let Some(package) = placed.get(path)
        {
            queue.extend(&package.needs);
        }
    }
    found
}

pub(super) fn to_package_lock(text: &str) -> Result<Converted, &'static str> {
    let yaml = parse(&text.replace('\r', ""))?;
    let version = yaml.get("lockfileVersion").and_then(Value::as_str);
    let v6 = match version.and_then(|v| v.split('.').next()) {
        Some("6") => true,
        Some("9") => false,
        _ => return Err(UNKNOWN_VERSION),
    };
    let lock = Lock { v6, yaml };
    let mut notes = Vec::new();
    if lock.yaml.get("patchedDependencies").is_some() {
        notes.push("the project patches some packages with pnpm; they are installed unpatched");
    }
    if lock.yaml.get("overrides").is_some() {
        notes.push("the project overrides versions with pnpm; npm may resolve those anew");
    }
    let importers = lock.yaml.get("importers");
    if importers
        .and_then(Value::as_object)
        .is_some_and(|i| i.len() > 1)
    {
        notes.push("of its workspaces, only the root's packages are installed");
    }
    let project = match importers {
        Some(importers) => importers.get("."),
        None => Some(&lock.yaml),
    };

    let mut placed: BTreeMap<String, Placed> = BTreeMap::new();
    let mut root = Map::new();
    // What the project asks for, in the order that decides which version is at the top.
    let tables = ["dependencies", "optionalDependencies", "devDependencies"];
    let mut queue: VecDeque<(String, String, String, bool)> = VecDeque::new();
    for table in tables {
        let mut specs = Map::new();
        for (name, reference) in Lock::listed(project, table) {
            let asked = project.and_then(|p| p.get(table)?.get(name)?.get("specifier"));
            specs.insert(name.to_owned(), asked.cloned().unwrap_or(reference.into()));
            let optional = table == "optionalDependencies";
            queue.push_back((
                String::new(),
                name.to_owned(),
                reference.to_owned(),
                optional,
            ));
        }
        if !specs.is_empty() {
            root.insert(table.to_owned(), specs.into());
        }
    }
    let direct = queue.clone();
    let (mut queued, mut queued_bytes) = (0, 0);
    while let Some((from, asked_as, reference, optional)) = queue.pop_front() {
        let found = lock.find(&asked_as, &reference);
        // Both are copied for every package that asks.
        if found.name.len() > MAX_NAME || found.version.len() > super::MAX_SPEC {
            return Err(TANGLED);
        }
        let identity = format!("{}@{}", found.name, found.version);
        let seen = visible(&placed, &from, &asked_as);
        let path = match &seen {
            Some((path, there)) if there.identity == identity => path.clone(),
            None => format!("node_modules/{asked_as}"),
            Some(_) => format!("{from}/node_modules/{asked_as}"),
        };
        let spec = exact(&asked_as, &found);
        if let Some(parent) = placed.get_mut(&from) {
            parent.needs.push((path.clone(), optional));
            let table = if optional {
                "optionalDependencies"
            } else {
                "dependencies"
            };
            let specs = parent.entry.entry(table).or_insert_with(|| json!({}));
            if let Some(specs) = specs.as_object_mut() {
                specs.insert(asked_as.clone(), spec);
            }
        }
        if placed.contains_key(&path) {
            continue;
        }
        if placed.len() >= MAX_PLACED || path.matches("node_modules/").count() > MAX_NESTING {
            return Err(TANGLED);
        }
        let needs = lock.needs(&found.key);
        for (table, optional) in [("dependencies", false), ("optionalDependencies", true)] {
            for (name, reference) in Lock::listed(needs, table) {
                queued += 1;
                queued_bytes += path.len() + name.len() + reference.len();
                if queued > MAX_QUEUED || queued_bytes > MAX_QUEUED_BYTES {
                    return Err(TANGLED);
                }
                let next = (
                    path.clone(),
                    name.to_owned(),
                    reference.to_owned(),
                    optional,
                );
                queue.push_back(next);
            }
        }
        let entry = entry_of(&lock, &asked_as, &found);
        placed.insert(
            path,
            Placed {
                identity,
                entry,
                needs: Vec::new(),
            },
        );
    }

    // What is only for development, or may be left out.
    let roots = |dev: bool| -> Vec<(String, bool)> {
        let wanted = direct.iter().filter(|(_, name, ..)| {
            let in_dev = root
                .get("devDependencies")
                .is_some_and(|d| d.get(name).is_some());
            dev || !in_dev
        });
        wanted
            .map(|(_, name, _, optional)| (format!("node_modules/{name}"), *optional))
            .collect()
    };
    eprintln!(
        "probe queued={queued} bytes={queued_bytes} placed={}",
        placed.len()
    );
    let needed_to_run = reached(&placed, &roots(false), true);
    let always = reached(&placed, &roots(true), false);
    let mut packages = Map::from_iter([(String::new(), Value::from(root.clone()))]);
    for (path, mut package) in placed {
        if !needed_to_run.contains(&path) {
            package.entry.insert("dev".to_owned(), true.into());
        }
        if !always.contains(&path) {
            package.entry.insert("optional".to_owned(), true.into());
        }
        packages.insert(path, package.entry.into());
    }
    let lock = json!({ "lockfileVersion": 3, "requires": true, "packages": packages });
    Ok(Converted {
        lock: serde_json::to_vec_pretty(&lock).map_err(|_| TANGLED)?,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const V9: &str = "lockfileVersion: '9.0'

importers:

  .:
    dependencies:
      debug:
        specifier: 4.4.1
        version: 4.4.1
      express-rate-limit:
        specifier: ^8.0.0
        version: 8.7.6(express@5.3.0)
      ms-alias:
        specifier: npm:ms@2.0.0
        version: ms@2.0.0
      '@scope/private':
        specifier: github:owner/repo
        version: https://codeload.github.com/owner/repo/tar.gz/abc
      sibling:
        specifier: workspace:*
        version: link:../sibling
    devDependencies:
      typescript:
        specifier: 5.9.2
        version: 5.9.2

packages:

  '@scope/private@https://codeload.github.com/owner/repo/tar.gz/abc':
    resolution: {tarball: https://codeload.github.com/owner/repo/tar.gz/abc}
    version: 1.0.0

  debug@4.4.1:
    resolution: {integrity: sha512-debug}
    engines: {node: '>=6.0, <99'}
    deprecated: |
      a long: text
        over lines

  express-rate-limit@8.7.6:
    resolution: {integrity: sha512-limit}

  express@5.3.0:
    resolution: {integrity: sha512-express}

  fsevents@2.3.3:
    resolution: {integrity: sha512-fs}
    os: [darwin]

  ms@2.0.0:
    resolution: {integrity: sha512-old}

  ms@2.1.3:
    resolution: {integrity: sha512-new}

  typescript@5.9.2:
    resolution: {integrity: sha512-ts}

snapshots:

  '@scope/private@https://codeload.github.com/owner/repo/tar.gz/abc': {}

  debug@4.4.1:
    dependencies:
      ms: 2.1.3

  express-rate-limit@8.7.6(express@5.3.0):
    dependencies:
      express: 5.3.0
    optionalDependencies:
      fsevents: 2.3.3
    transitivePeerDependencies:
      - supports-color

  express@5.3.0:
    dependencies:
      ms: 2.0.0

  fsevents@2.3.3: {}

  ms@2.0.0: {}

  ms@2.1.3: {}

  typescript@5.9.2: {}
";

    fn packages(text: &str) -> Value {
        let converted = to_package_lock(text).unwrap();
        let mut lock: Value = serde_json::from_slice(&converted.lock).unwrap();
        lock["packages"].take()
    }

    #[test]
    fn versions_and_their_places_come_out_as_npm_would_lay_them_out() {
        let packages = packages(V9);
        let version = |path: &str| packages[path]["version"].as_str().unwrap_or("-");
        assert_eq!(version("node_modules/debug"), "4.4.1");
        assert_eq!(version("node_modules/express-rate-limit"), "8.7.6");
        assert_eq!(version("node_modules/express"), "5.3.0");
        // Two versions of one package: one is at the top, the other where it is needed.
        assert_eq!(version("node_modules/ms"), "2.1.3");
        assert_eq!(version("node_modules/express/node_modules/ms"), "2.0.0");
        assert_eq!(
            packages["node_modules/express"]["dependencies"]["ms"],
            "2.0.0"
        );
        assert_eq!(packages["node_modules/ms-alias"]["name"], "ms");
        assert_eq!(packages["node_modules/debug"]["integrity"], "sha512-debug");
        assert!(packages["node_modules/debug"].get("resolved").is_none());
        assert_eq!(packages["node_modules/typescript"]["dev"], true);
        assert!(packages["node_modules/debug"].get("dev").is_none());
        let optional = &packages["node_modules/fsevents"];
        assert_eq!(
            (&optional["optional"], &optional["os"][0]),
            (&true.into(), &"darwin".into())
        );
        // What the project asks for is kept as it asks for it.
        assert_eq!(packages[""]["dependencies"]["ms-alias"], "npm:ms@2.0.0");
        assert_eq!(packages[""]["devDependencies"]["typescript"], "5.9.2");
    }

    #[test]
    fn what_does_not_come_from_the_registry_keeps_saying_so() {
        let packages = packages(V9);
        let private = &packages["node_modules/@scope/private"];
        assert!(private["resolved"].as_str().unwrap().contains("codeload"));
        assert_eq!(packages["node_modules/sibling"]["link"], true);
        let git = V9.replace(
            "resolution: {integrity: sha512-express}",
            "resolution: {type: git, repo: ssh://git@example.com/x.git, commit: abc}",
        );
        let resolved = &self::packages(&git)["node_modules/express"]["resolved"];
        assert_eq!(resolved, "git+ssh://git@example.com/x.git");
    }

    /// A lockfile in which `aliases` names all stand for one package with `needs` of its own.
    fn fan(aliases: usize, needs: usize, name: &str) -> String {
        let mut text = "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n".to_owned();
        for i in 0..aliases {
            text +=
                &format!("      a{i}:\n        specifier: npm:hub@1\n        version: hub@1.0.0\n");
        }
        text += "snapshots:\n  hub@1.0.0:\n    dependencies:\n";
        for i in 0..needs {
            text += &format!("      {name}{i}: 1.0.0\n");
        }
        text
    }

    #[test]
    fn a_lockfile_that_multiplies_is_refused_before_it_fills_the_memory() {
        let started = std::time::Instant::now();
        // A million to queue from 70 KB, and then names that no registry would take.
        let many = fan(1000, 1000, "dep");
        assert!(many.len() < 100_000);
        assert_eq!(to_package_lock(&many).err(), Some(TANGLED));
        let long = "n".repeat(5000);
        assert_eq!(to_package_lock(&fan(10, 10, &long)).err(), Some(TANGLED));
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        // Many aliases are fine while what they need stays in proportion.
        let lock = packages(&fan(200, 20, "dep"));
        for path in ["node_modules/a0", "node_modules/a199", "node_modules/dep19"] {
            assert!(lock.get(path).is_some(), "{path}");
        }
    }

    #[test]
    fn version_6_keys_start_with_a_slash_and_hold_their_own_needs() {
        let packages = packages(
            "lockfileVersion: '6.0'

dependencies:
  debug:
    specifier: ^4.0.0
    version: 4.3.4
  old:
    specifier: npm:ms@2.0.0
    version: /ms@2.0.0

packages:

  /debug@4.3.4:
    resolution: {integrity: sha512-debug}
    requiresBuild: true
    dependencies:
      ms: 2.1.2
    dev: false

  /ms@2.0.0:
    resolution: {integrity: sha512-old}

  /ms@2.1.2:
    resolution: {integrity: sha512-new}
",
        );
        assert_eq!(packages["node_modules/debug"]["version"], "4.3.4");
        assert_eq!(packages["node_modules/debug"]["hasInstallScript"], true);
        assert_eq!(packages["node_modules/ms"]["version"], "2.1.2");
        assert_eq!(packages["node_modules/old"]["version"], "2.0.0");
        assert_eq!(packages["node_modules/old"]["name"], "ms");
    }

    #[test]
    fn other_versions_and_hostile_files_are_refused_not_read() {
        let old = "lockfileVersion: 5.4\n";
        assert_eq!(to_package_lock(old).err(), Some(UNKNOWN_VERSION));
        assert_eq!(to_package_lock("{}").err(), Some(UNKNOWN_VERSION));
        let deep: String = (0..5000)
            .map(|i| format!("{}a:\n", " ".repeat(i)))
            .collect();
        assert_eq!(to_package_lock(&deep).err(), Some(TANGLED));
        // Each version needs the other, one folder deeper every time.
        let round = "lockfileVersion: '9.0'
importers:
  .:
    dependencies:
      a: {version: 1.0.0}
snapshots:
  a@1.0.0:
    dependencies:
      b: 1.0.0
  b@1.0.0:
    dependencies:
      a: 2.0.0
  a@2.0.0:
    dependencies:
      b: 2.0.0
  b@2.0.0:
    dependencies:
      a: 1.0.0
";
        assert_eq!(to_package_lock(round).err(), Some(TANGLED));
    }
}
