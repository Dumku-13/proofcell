//! `paths` and `baseUrl` from `tsconfig.json`, which `tsx` also follows at run time.

use crate::config;
use crate::select::is_secret;
use pc_js::Import;
use serde_json::Value;
use std::path::Path;

const MAX_EXTENDS: usize = 8;
const MAX_PATTERNS: usize = 200;
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Default)]
pub(crate) struct Aliases {
    base_url: Option<String>,
    /// `(prefix, suffix, targets)` of each `paths` key, targets relative to the root.
    patterns: Vec<(String, String, Vec<String>)>,
    /// The config files read, which `tsx` needs too.
    pub files: Vec<String>,
    /// Packages named by `extends`.
    pub packages: Vec<String>,
}

impl Aliases {
    pub fn load(root: &Path) -> Self {
        let mut aliases = Self::default();
        let mut next = Some("tsconfig.json".to_owned());
        let (mut base_url, mut paths) = (None, None);
        while let Some(file) = next.take() {
            if aliases.files.len() >= MAX_EXTENDS || aliases.files.contains(&file) {
                break;
            }
            let Some(json) = read(root, &file) else {
                break;
            };
            let dir = file.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
            aliases.files.push(file);
            let options = &json["compilerOptions"];
            // A setting nearer to `tsconfig.json` wins over an inherited one.
            if base_url.is_none() {
                base_url = options["baseUrl"].as_str().and_then(|b| join(&dir, b));
            }
            if paths.is_none() {
                paths = options["paths"]
                    .as_object()
                    .map(|p| (dir.clone(), p.clone()));
            }
            let extends = match &json["extends"] {
                Value::String(one) => Some(one.clone()),
                Value::Array(many) => many
                    .iter()
                    .rev()
                    .find_map(|v| v.as_str())
                    .map(str::to_owned),
                _ => None,
            };
            match extends {
                Some(parent) if parent.starts_with('.') => {
                    next = join(&dir, &parent).map(|p| {
                        if p.ends_with(".json") {
                            p
                        } else {
                            format!("{p}.json")
                        }
                    });
                }
                Some(parent) => {
                    if let pc_js::Import::Package(name) = pc_js::resolve(root, "x", &parent) {
                        aliases.packages.push(name);
                    }
                }
                None => {}
            }
        }
        if let Some((dir, map)) = paths {
            let from = base_url.clone().unwrap_or(dir);
            for (key, targets) in map.iter().take(MAX_PATTERNS) {
                let (prefix, suffix) = key.split_once('*').unwrap_or((key, ""));
                let targets = targets
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| join(&from, t.as_str()?))
                    .take(8)
                    .collect();
                aliases
                    .patterns
                    .push((prefix.to_owned(), suffix.to_owned(), targets));
            }
            // The most specific pattern first, as TypeScript picks it.
            aliases
                .patterns
                .sort_by_key(|(prefix, ..)| std::cmp::Reverse(prefix.len()));
        }
        aliases.base_url = base_url;
        aliases
    }

    /// `pc_js::resolve`, with the project's own names for its files.
    pub fn resolve(&self, root: &Path, from: &str, specifier: &str) -> Import {
        if !specifier.starts_with('.') && !specifier.starts_with("node:") {
            let file = |path: &str| match pc_js::resolve(root, "x", &format!("./{path}")) {
                Import::File(found) => Some(found),
                _ => None,
            };
            let mapped = self.patterns.iter().find_map(|(prefix, suffix, targets)| {
                let star = specifier.strip_prefix(prefix)?.strip_suffix(suffix)?;
                // Without a `*`, the key must match the whole name.
                targets.iter().find_map(|t| file(&t.replacen('*', star, 1)))
            });
            let found = mapped.or_else(|| {
                let base = self.base_url.as_deref()?;
                file(&join(base, specifier)?)
            });
            if let Some(found) = found {
                return Import::File(found);
            }
        }
        pc_js::resolve(root, from, specifier)
    }
}

/// `dir/path`, if it stays inside the project.
fn join(dir: &str, path: &str) -> Option<String> {
    let joined = format!("./{dir}/{path}").replace("//", "/");
    // `.` itself is the root, which `clean_relative` calls nothing.
    Some(config::clean_relative(&joined).unwrap_or_default())
        .filter(|cleaned| !cleaned.is_empty() || !joined.split('/').any(|part| part == ".."))
}

fn read(root: &Path, file: &str) -> Option<Value> {
    let real = config::resolved(root, file)?;
    // `extends` can name any file.
    if is_secret(file) || is_secret(&real) {
        return None;
    }
    let path = root.join(real);
    if std::fs::metadata(&path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&plain_json(text.trim_start_matches('\u{feff}'))).ok()
}

/// JSON with comments and trailing commas, as TypeScript reads it, made plain.
fn plain_json(text: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                out.extend(chars.next());
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '/' if chars.peek() == Some(&'/') => while chars.next_if(|c| *c != '\n').is_some() {},
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut star = false;
                for c in chars.by_ref() {
                    if star && c == '/' {
                        break;
                    }
                    star = c == '*';
                }
            }
            '}' | ']' => {
                if let Some(last) = out.iter().rposition(|c| !c.is_whitespace())
                    && out[last] == ','
                {
                    out.remove(last);
                }
                out.push(c);
            }
            _ => {
                in_string = c == '"';
                out.push(c);
            }
        }
    }
    out.into_iter().collect()
}
