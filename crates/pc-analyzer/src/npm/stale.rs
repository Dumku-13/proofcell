//! Whether a lockfile still holds what package.json asks for. npm would quietly install
//! another version in its place, so a run would not test what the project has locked.
//!
//! Only what is certain is reported: prereleases, tags, overridden packages and anything
//! else that cannot be judged are left to npm.

use serde_json::{Map, Value};
use std::collections::BTreeSet;

type Version = (u64, u64, u64);

/// The packages of `manifest` (dependencies and optional ones) that the lockfile does not
/// hold as asked, each as one line. `original` is the whole package.json, for overrides.
pub fn out_of_sync(
    manifest: &Value,
    original: &Value,
    lockfile: &str,
    bytes: &[u8],
) -> Vec<String> {
    let overridden = overridden(original);
    let yarn = (lockfile == "yarn.lock").then(|| yarn_keys(bytes));
    let lock: Value = serde_json::from_slice(bytes).unwrap_or_default();
    if yarn.as_ref().is_some_and(BTreeSet::is_empty)
        || (yarn.is_none() && lock.get("packages").or(lock.get("dependencies")).is_none())
    {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (table, optional) in [("dependencies", false), ("optionalDependencies", true)] {
        let declared = manifest.get(table).and_then(Value::as_object);
        for (name, spec) in declared.into_iter().flatten() {
            let Some(spec) = spec
                .as_str()
                .filter(|_| !overridden.contains(name.as_str()))
            else {
                continue;
            };
            // `npm:other@^1.0.0` is installed under `name` with a version of `other`.
            let range = match spec.strip_prefix("npm:") {
                Some(alias) => alias
                    .rfind('@')
                    .filter(|at| *at > 0)
                    .map(|at| &alias[at + 1..]),
                None => Some(spec),
            };
            let Some(range) = range.filter(|r| satisfies("0.0.0", r).is_some()) else {
                continue;
            };
            let problem = match &yarn {
                Some(keys) => {
                    let asked = [format!("{name}@{spec}"), format!("{name}@npm:{spec}")];
                    (!asked.iter().any(|key| keys.contains(key)))
                        .then(|| format!("{name}: {spec} is not in {lockfile}"))
                }
                None => match locked(&lock, name) {
                    Some(Some(version)) => (satisfies(&version, range) == Some(false)).then(|| {
                        format!("{name}: locked at {version}, package.json asks for {spec}")
                    }),
                    Some(None) => None,
                    None => (!optional).then(|| format!("{name}: {spec} is not in {lockfile}")),
                },
            };
            found.extend(problem);
        }
    }
    found
}

/// What the lockfile installs as `name`: `Some(None)` for an entry without a version to
/// compare, such as a link.
fn locked(lock: &Value, name: &str) -> Option<Option<String>> {
    let entry = match lock.get("packages") {
        Some(packages) => packages.get(format!("node_modules/{name}")),
        None => lock.get("dependencies").and_then(|d| d.get(name)),
    }?;
    Some(
        entry
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned),
    )
}

/// Names that the project forces to a version of its own choosing.
fn overridden(manifest: &Value) -> BTreeSet<String> {
    fn keys(table: &Map<String, Value>, out: &mut BTreeSet<String>) {
        for (key, value) in table {
            // `name@range`, and yarn's `**/parent/name`.
            let plain = key
                .rfind('@')
                .filter(|at| *at > 0)
                .map_or(key.as_str(), |at| &key[..at]);
            out.insert(plain.to_owned());
            if let Some((_, last)) = plain.rsplit_once('/').filter(|_| !plain.starts_with('@')) {
                out.insert(last.to_owned());
            }
            if let Some(inner) = value.as_object() {
                keys(inner, out);
            }
        }
    }
    let mut out = BTreeSet::new();
    let pnpm = manifest.get("pnpm").and_then(|p| p.get("overrides"));
    for table in [manifest.get("overrides"), manifest.get("resolutions"), pnpm] {
        if let Some(table) = table.and_then(Value::as_object) {
            keys(table, &mut out);
        }
    }
    out
}

/// Every `name@range` a yarn.lock has resolved.
fn yarn_keys(bytes: &[u8]) -> BTreeSet<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.starts_with([' ', '#']) && line.trim_end().ends_with(':'))
        .flat_map(|line| line.trim_end().trim_end_matches(':').split(", "))
        .map(|key| key.trim_matches('"').to_owned())
        .collect()
}

/// Whether an npm `range` holds `version`; `None` when that cannot be told for sure.
fn satisfies(version: &str, range: &str) -> Option<bool> {
    let version = version.trim().trim_start_matches('v');
    let version = version.split('+').next()?;
    let version = match partial(version)? {
        [Some(major), Some(minor), Some(patch)] => (major, minor, patch),
        _ => return None,
    };
    let mut any = false;
    // Every alternative is read, so that one that cannot be judged is never skipped over.
    for alternative in range.split("||") {
        any |= within(version, alternative.trim())?;
    }
    Some(any)
}

fn within(version: Version, range: &str) -> Option<bool> {
    if let Some((from, to)) = range.split_once(" - ") {
        let (from, to) = (partial(from.trim())?, partial(to.trim())?);
        return Some(version >= bounds(">=", from)?.0 && below(version, bounds("<=", to)?.1));
    }
    let mut operator = "";
    let mut all = true;
    for token in range.split_whitespace() {
        let at = token
            .find(|c: char| !matches!(c, '<' | '>' | '=' | '^' | '~'))
            .unwrap_or(token.len());
        // `>= 1.2.0`: the version is the next word.
        if at == token.len() {
            operator = token;
            continue;
        }
        let written = if at > 0 { &token[..at] } else { operator };
        operator = "";
        let (from, to) = bounds(written, partial(&token[at..])?)?;
        all &= version >= from && below(version, to);
    }
    Some(all)
}

fn below(version: Version, end: Option<Version>) -> bool {
    end.is_none_or(|end| version < end)
}

/// `1.2.x` as its numbers, `None` from the first part left open.
fn partial(text: &str) -> Option<[Option<u64>; 3]> {
    let text = text.strip_prefix('v').unwrap_or(text);
    let mut parts = [None; 3];
    let mut open = false;
    for (i, part) in text.split('.').enumerate() {
        let slot = parts.get_mut(i)?;
        if matches!(part, "x" | "X" | "*" | "") {
            open = true;
        } else if !open {
            // A prerelease or a tag ends here.
            *slot = Some(part.parse().ok().filter(|n| *n < u64::MAX)?);
        }
    }
    Some(parts)
}

/// The first version allowed, and the first one above that is not.
fn bounds(operator: &str, parts: [Option<u64>; 3]) -> Option<(Version, Option<Version>)> {
    let [major, minor, patch] = parts;
    let floor = (major.unwrap_or(0), minor.unwrap_or(0), patch.unwrap_or(0));
    // The first version above everything the written parts cover.
    let above = match (major, minor, patch) {
        (None, ..) => None,
        (Some(major), None, _) => Some((major + 1, 0, 0)),
        (Some(major), Some(minor), None) => Some((major, minor + 1, 0)),
        (Some(major), Some(minor), Some(patch)) => Some((major, minor, patch + 1)),
    };
    let zero = (0, 0, 0);
    Some(match operator {
        "" | "=" => (floor, above),
        ">=" => (floor, None),
        ">" => (above?, None),
        "<" => (zero, Some(floor)),
        "<=" => (zero, above),
        "~" | "~>" => {
            let end = match (major, minor) {
                (Some(major), Some(minor)) => Some((major, minor + 1, 0)),
                _ => above,
            };
            (floor, end)
        }
        "^" => {
            let end = match (major, minor, patch) {
                (Some(0), Some(0), Some(patch)) => Some((0, 0, patch + 1)),
                (Some(0), Some(minor), _) => Some((0, minor + 1, 0)),
                (Some(0), None, _) => Some((1, 0, 0)),
                (Some(major), ..) => Some((major + 1, 0, 0)),
                (None, ..) => None,
            };
            (floor, end)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ranges_are_read_as_npm_reads_them() {
        let holds = |range: &str, version: &str| satisfies(version, range);
        for (range, inside, outside) in [
            ("^1.2.3", "1.9.0", "2.0.0"),
            ("^0.2.3", "0.2.9", "0.3.0"),
            ("^0.0.3", "0.0.3", "0.0.4"),
            ("^0", "0.9.9", "1.0.0"),
            ("~1.2.3", "1.2.9", "1.3.0"),
            ("~1", "1.9.9", "2.0.0"),
            ("1.2.3", "1.2.3", "1.2.4"),
            ("v1.2", "1.2.7", "1.3.0"),
            ("1.x", "1.0.0", "2.0.0"),
            (">=1.2.0 <2", "1.2.0", "2.0.0"),
            (">= 1.2.0 < 1.4", "1.3.9", "1.4.0"),
            (">1.2", "1.3.0", "1.2.9"),
            ("<=1.2", "1.2.9", "1.3.0"),
            ("1.2.3 - 2.3", "2.3.9", "2.4.0"),
            ("^1.0.0 || ^3.0.0", "3.1.0", "2.0.0"),
        ] {
            assert_eq!(holds(range, inside), Some(true), "{range} {inside}");
            assert_eq!(holds(range, outside), Some(false), "{range} {outside}");
        }
        assert_eq!(holds("*", "7.0.0"), Some(true));
        assert_eq!(holds("", "7.0.0"), Some(true));
        // Left to npm.
        for (range, version) in [
            ("latest", "1.0.0"),
            ("^1.0.0-beta.1", "1.0.0"),
            ("^1.0.0", "1.1.0-rc.1"),
            ("http://example.com/x.tgz", "1.0.0"),
            ("1.0.0 || next", "1.0.0"),
        ] {
            assert_eq!(holds(range, version), None, "{range} {version}");
        }
    }

    #[test]
    fn only_packages_the_lockfile_does_not_hold_as_asked_are_named() {
        let manifest = json!({
            "dependencies": {
                "fine": "^1.0.0", "old": "^2.0.0", "gone": "~1.0.0", "alias": "npm:ms@^2.0.0",
                "forced": "^9.0.0", "tagged": "latest"
            },
            "optionalDependencies": { "elsewhere": "^1.0.0" },
        });
        let original = json!({ "overrides": { "forced": "1.0.0" } });
        let lock = json!({ "lockfileVersion": 3, "packages": {
            "node_modules/fine": { "version": "1.4.0" },
            "node_modules/old": { "version": "1.9.0" },
            "node_modules/alias": { "name": "ms", "version": "2.1.3" },
            "node_modules/forced": { "version": "1.0.0" },
            "node_modules/tagged": { "version": "3.0.0" },
        }});
        let found = out_of_sync(
            &manifest,
            &original,
            "package-lock.json",
            lock.to_string().as_bytes(),
        );
        assert_eq!(
            found,
            [
                "gone: ~1.0.0 is not in package-lock.json",
                "old: locked at 1.9.0, package.json asks for ^2.0.0",
            ]
        );
        let yarn = "# yarn lockfile v1\n\n\"fine@^1.0.0\", fine@^1.2.0:\n  version \"1.4.0\"\n\n\
                    old@^1.0.0:\n  version \"1.9.0\"\n";
        let asked = json!({ "dependencies": { "fine": "^1.2.0", "old": "^2.0.0" } });
        assert_eq!(
            out_of_sync(&asked, &json!({}), "yarn.lock", yarn.as_bytes()),
            ["old: ^2.0.0 is not in yarn.lock"]
        );
        // A file that cannot be read is not judged.
        assert_eq!(
            out_of_sync(&asked, &json!({}), "package-lock.json", b"{"),
            Vec::<String>::new()
        );
    }
}
