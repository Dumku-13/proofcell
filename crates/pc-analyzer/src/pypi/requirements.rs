//! `requirements*.txt`, and the lines of the same form in `pyproject.toml`.

use super::valid_name;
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

/// The text of a list of packages, and whether that is certainly what it says. Windows
/// PowerShell writes UTF-16, which pip reads by its mark, as this does.
pub fn decoded(bytes: &[u8]) -> (String, bool) {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = rest.chunks(2).map(|pair| match *pair {
            [a, b] => unit([a, b]),
            // Cut in the middle: not a character.
            _ => 0xD800,
        });
        let text: Result<String, _> = char::decode_utf16(units).collect();
        text.unwrap_or_else(|_| "\0".to_owned())
    };
    let (text, valid) = match bytes {
        [0xFF, 0xFE, rest @ ..] => (wide(rest, u16::from_le_bytes), true),
        [0xFE, 0xFF, rest @ ..] => (wide(rest, u16::from_be_bytes), true),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => (text.trim_start_matches('\u{feff}').to_owned(), true),
            Err(_) => (String::from_utf8_lossy(bytes).into_owned(), false),
        },
    };
    // Python and Rust do not agree on what all of these are, and no such list needs them.
    let odd = |c: char| c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\u{c}');
    // pip follows such a line: `# -*- coding: latin-1 -*-`.
    let declared = text.lines().take(2).any(|line| {
        line.starts_with('#')
            && line.match_indices("coding").any(|(at, word)| {
                let rest = line[at + word.len()..].trim_start();
                rest.strip_prefix([':', '=']).is_some_and(|name| {
                    // Only the start of it: there can be many of these on a long line.
                    let start = name.trim_start().as_bytes().get(..5);
                    !start.is_some_and(|s| s.eq_ignore_ascii_case(b"utf-8"))
                })
            })
    });
    let certain = valid && !declared && !text.contains(odd);
    (text, certain)
}

/// The lines of a requirements file as pip takes them: split where Python splits, and one
/// that ends in a backslash goes on in the next, unless it is a comment.
pub fn logical_lines(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let ends = |c: char| {
        matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}'
                ..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    };
    let mut lines = Vec::new();
    let mut open: Option<String> = None;
    for line in text.split(ends) {
        let comment = line.trim_start().starts_with('#');
        if line.ends_with('\\') && !comment {
            let part = line.trim_matches('\\');
            open.get_or_insert_default().push_str(part);
            continue;
        }
        let mut whole = open.take().unwrap_or_default();
        if comment {
            // Keeps what stands before it from running into the comment.
            whole.push(' ');
        }
        whole.push_str(line);
        lines.push(whole);
    }
    lines.extend(open);
    lines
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
    let line = line.trim();
    // What a variable or an escaped character stands for is not read here.
    if line.starts_with("${") || (line.starts_with('-') && line.contains(['\\', '$'])) {
        return true;
    }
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
    let Ok(Some(content)) = crate::npm::read(&root.join(name), name) else {
        listed.other_index = true;
        return;
    };
    let (content, certain) = decoded(&content);
    listed.other_index |= !certain;
    listed.files += usize::from(!kind.limits);
    let folder = name.rsplit_once('/').map_or("", |(dir, _)| dir);
    let lines = logical_lines(&content);
    listed.other_index |= lines.len() > MAX_LINES;
    for line in lines.iter().take(MAX_LINES) {
        let comment = line.match_indices('#').map(|(at, _)| at);
        let comment = comment
            .filter(|at| line[..*at].ends_with(char::is_whitespace))
            .min();
        let line = line[..comment.unwrap_or(line.len())].trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        listed.other_index |= names_another_index(line);
        if line.starts_with('-') {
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
