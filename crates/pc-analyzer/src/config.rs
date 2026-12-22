//! `proofcell.json`, `package.json` and finding the entry file.

use anyhow::{Context, Result, bail};
use pc_core::ProjectConfig;
use std::collections::BTreeMap;
use std::path::{Component, Path};

const CONFIG_FILE: &str = "proofcell.json";
const KNOWN_KEYS: [&str; 8] = [
    "$schema",
    "entry",
    "port",
    "env",
    "identities",
    "access",
    "samples",
    "services",
];
const USUAL_ENTRIES: [&str; 18] = [
    "server.js",
    "app.js",
    "index.js",
    "main.js",
    "src/server.ts",
    "src/index.ts",
    "src/app.ts",
    "src/main.ts",
    "src/server.js",
    "src/index.js",
    "src/app.js",
    "src/main.js",
    "server.ts",
    "index.ts",
    "app.ts",
    "server.mjs",
    "index.mjs",
    "bin/www",
];

#[derive(Default)]
pub(crate) struct PackageJson {
    pub main: Option<String>,
    pub scripts: BTreeMap<String, String>,
    pub dependencies: BTreeMap<String, String>,
    pub dev_dependencies: BTreeMap<String, String>,
}

pub(crate) fn package_json(root: &Path) -> Result<PackageJson> {
    let path = root.join("package.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(PackageJson::default()),
        Err(e) => return Err(e).context("read package.json"),
    };
    let json: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).context("package.json")?;
    let table = |name: &str| -> BTreeMap<String, String> {
        json.get(name)
            .and_then(|v| v.as_object())
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok(PackageJson {
        main: json.get("main").and_then(|v| v.as_str()).map(str::to_owned),
        scripts: table("scripts"),
        dependencies: table("dependencies"),
        dev_dependencies: table("devDependencies"),
    })
}

/// The file a path really leads to, links followed, if that is inside the project.
pub(crate) fn resolved(root: &Path, relative: &str) -> Option<String> {
    let root = root.canonicalize().ok()?;
    let file = root.join(relative).canonicalize().ok()?;
    file.is_file().then(|| pc_js::relative(&root, &file))?
}

/// A relative path that stays inside the project, with forward slashes.
pub(crate) fn clean_relative(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in Path::new(&path.replace('\\', "/")).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(p) => parts.push(p.to_str()?.to_owned()),
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

pub fn load_config(root: &Path) -> Result<ProjectConfig> {
    let mut config = match std::fs::read_to_string(root.join(CONFIG_FILE)) {
        Ok(text) => parse_config(&text).with_context(|| format!("invalid {CONFIG_FILE}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ProjectConfig::default(),
        Err(e) => return Err(e).context(format!("read {CONFIG_FILE}")),
    };
    match &config.entry {
        Some(entry) => {
            let clean = clean_relative(entry)
                .filter(|e| resolved(root, e).is_some())
                .with_context(|| {
                    format!("invalid {CONFIG_FILE}: `entry` {entry:?} is not a file in the project")
                })?;
            config.entry = Some(clean);
        }
        None => config.entry = detect_entry(root, &package_json(root)?),
    }
    for service in &mut config.services {
        if let Some(seed) = &service.seed {
            let usable = |s: &String| {
                resolved(root, s).is_some_and(|real| {
                    !crate::select::is_secret(s)
                        && !crate::select::is_secret(&real)
                        && !crate::select::holds_a_private_key(root, &real)
                })
            };
            let Some(clean) = clean_relative(seed).filter(usable) else {
                bail!("invalid {CONFIG_FILE}: seed {seed:?} is not a usable file in the project");
            };
            service.seed = Some(clean);
        }
    }
    Ok(config)
}

fn parse_config(text: &str) -> Result<ProjectConfig> {
    let json: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let Some(object) = json.as_object() else {
        bail!("expected a JSON object");
    };
    // A misspelt key would otherwise be ignored without a word.
    if let Some(unknown) = object.keys().find(|k| !KNOWN_KEYS.contains(&k.as_str())) {
        bail!("unknown field `{unknown}`");
    }
    // Field by field, so the error says which one is wrong.
    for (key, value) in object {
        let one = serde_json::json!({ key: value });
        serde_json::from_value::<ProjectConfig>(one).with_context(|| format!("field `{key}`"))?;
    }
    Ok(serde_json::from_value(json)?)
}

/// `dist/server.js` is built from `src/server.ts`; we run the source.
fn source_of(root: &Path, path: &str) -> Option<String> {
    let clean = clean_relative(path)?;
    let mut candidates = Vec::new();
    for built in ["dist/", "build/", "out/"] {
        if let Some(rest) = clean.strip_prefix(built) {
            let stem = rest.rsplit_once('.').map_or(rest, |(stem, _)| stem);
            for ext in ["ts", "tsx", "mts", "js"] {
                candidates.push(format!("src/{stem}.{ext}"));
                candidates.push(format!("{stem}.{ext}"));
            }
        }
    }
    candidates.push(clean.clone());
    for ext in ["js", "ts", "mjs", "cjs"] {
        candidates.push(format!("{clean}.{ext}"));
    }
    candidates.push(format!("{clean}/index.js"));
    candidates.push(format!("{clean}/index.ts"));
    candidates.into_iter().find(|c| root.join(c).is_file())
}

fn is_script_file(word: &str) -> bool {
    let word = word.trim_matches(['"', '\'']);
    [".js", ".ts", ".mjs", ".cjs", ".mts", ".cts"]
        .iter()
        .any(|e| word.ends_with(e))
        || word == "bin/www"
        || word == "./bin/www"
}

/// The file a command such as `nodemon --watch src src/server.ts` runs.
fn script_target(script: &str) -> Option<&str> {
    let command = script.split("&&").last()?;
    let words: Vec<&str> = command.split_whitespace().collect();
    let runner = words.iter().position(|w| {
        matches!(
            *w,
            "node" | "nodemon" | "ts-node" | "ts-node-dev" | "tsx" | "tsnd" | "bun"
        )
    })?;
    words[runner + 1..]
        .iter()
        .rev()
        .find(|w| is_script_file(w))
        .or_else(|| words.get(runner + 1).filter(|w| !w.starts_with('-')))
        .map(|w| w.trim_matches(['"', '\'']))
}

pub(crate) fn detect_entry(root: &Path, package: &PackageJson) -> Option<String> {
    ["start", "serve", "dev"]
        .iter()
        .filter_map(|name| package.scripts.get(*name))
        .filter_map(|s| script_target(s))
        .find_map(|t| source_of(root, t))
        .or_else(|| package.main.as_deref().and_then(|m| source_of(root, m)))
        .or_else(|| {
            USUAL_ENTRIES
                .iter()
                .find(|c| root.join(c).is_file())
                .map(|c| (*c).to_owned())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::project;

    #[test]
    fn defaults_and_detects_entry_from_the_start_script() {
        let dir = project(&[
            (
                "package.json",
                r#"{"main":"index.js","scripts":{"start":"node dist/server.js"}}"#,
            ),
            ("src/server.ts", ""),
            ("index.js", ""),
        ]);
        let config = load_config(dir.path()).unwrap();
        assert_eq!(config.entry.as_deref(), Some("src/server.ts"));
        assert!(config.identities.is_empty());
    }

    #[test]
    fn falls_back_to_main_then_usual_names() {
        let dir = project(&[("package.json", r#"{"main":"boot"}"#), ("boot.js", "")]);
        assert_eq!(
            load_config(dir.path()).unwrap().entry.as_deref(),
            Some("boot.js")
        );
        let dir = project(&[("src/index.ts", "")]);
        assert_eq!(
            load_config(dir.path()).unwrap().entry.as_deref(),
            Some("src/index.ts")
        );
    }

    #[test]
    fn malformed_files_name_the_problem() {
        for (text, expected) in [
            ("{", "EOF"),
            (r#"{"entri":"a.js"}"#, "unknown field `entri`"),
            (r#"{"port":"abc"}"#, "field `port`"),
            (r#"{"entry":"../x.js"}"#, "not a file"),
            (r#"{"entry":"missing.js"}"#, "not a file"),
        ] {
            let dir = project(&[("proofcell.json", text)]);
            let error = format!("{:#}", load_config(dir.path()).unwrap_err());
            assert!(error.contains(expected), "{text}: {error}");
        }
    }
}
