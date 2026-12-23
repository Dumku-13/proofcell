//! White-box analysis of the whole project.

mod calls;
mod config;
mod secrets;
mod taint;
mod value;

use anyhow::Context as _;
use pc_core::{Confidence, Evidence, Finding, FindingSource, Severity, TraceStep};
use pc_js::SourceFile;
use std::collections::HashMap;
use std::path::Path;
use taint::{Engine, Hit};
use uuid::Uuid;
use value::class;

struct Rule {
    id: &'static str,
    title: &'static str,
    cwe: &'static str,
    severity: Severity,
    what: &'static str,
    fix: &'static str,
}

fn rule(bit: u16) -> Rule {
    let (id, title, cwe, severity, what, fix) = match bit {
        class::SQL => (
            "static.sqli",
            "SQL injection",
            "CWE-89",
            Severity::Critical,
            "becomes part of a SQL statement",
            "Pass values as bound parameters instead of building the statement from them.",
        ),
        class::SHELL => (
            "static.command-injection",
            "Command injection",
            "CWE-78",
            Severity::Critical,
            "becomes part of a shell command",
            "Use `execFile` with an argument list and no shell, and check the value against an allow-list.",
        ),
        class::CODE => (
            "static.code-injection",
            "Code injection",
            "CWE-94",
            Severity::Critical,
            "is executed as code",
            "Never evaluate input. Parse it as data, or pick the behaviour from a fixed table.",
        ),
        class::PATH => (
            "static.path-traversal",
            "Path traversal",
            "CWE-22",
            Severity::High,
            "chooses a file path",
            "Reduce the value with `path.basename`, or resolve it and check that it stays under the intended folder.",
        ),
        class::HTML => (
            "static.xss",
            "Cross-site scripting",
            "CWE-79",
            Severity::High,
            "is written into an HTML response",
            "Escape it for HTML, or send it with a non-HTML content type.",
        ),
        class::REDIRECT => (
            "static.open-redirect",
            "Open redirect",
            "CWE-601",
            Severity::Medium,
            "decides where the browser is redirected",
            "Redirect only to local paths or to hosts on an allow-list.",
        ),
        class::SSRF => (
            "static.ssrf",
            "Server-side request forgery",
            "CWE-918",
            Severity::High,
            "decides where the server sends a request",
            "Allow only known hosts and protocols, and never follow redirects to others.",
        ),
        class::NOSQL => (
            "static.nosqli",
            "NoSQL injection",
            "CWE-943",
            Severity::High,
            "reaches a database query as an object, so operators such as `$ne` are obeyed",
            "Convert each field to the expected type, for example with `String(value)`, before querying.",
        ),
        class::REQUIRE => (
            "static.dynamic-require",
            "Module chosen by the caller",
            "CWE-98",
            Severity::High,
            "names a module that is loaded",
            "Map the input to a fixed set of modules.",
        ),
        class::REGEX => (
            "static.regex-injection",
            "Regular expression built from input",
            "CWE-1333",
            Severity::Medium,
            "is compiled into a regular expression, which can be made to run for ever",
            "Escape the value, or match it as plain text with `includes`.",
        ),
        _ => (
            "static.header-injection",
            "Response header controlled by input",
            "CWE-113",
            Severity::Medium,
            "is written into a response header or cookie",
            "Encode the value with `encodeURIComponent` and never let input name a header.",
        ),
    };
    Rule {
        id,
        title,
        cwe,
        severity,
        what,
        fix,
    }
}

fn finding(project_id: Uuid, rule_id: &str, file: &str, line: u32, parts: &[&str]) -> Finding {
    let mut key = vec!["static", rule_id, file];
    key.extend_from_slice(parts);
    Finding {
        id: Uuid::new_v4(),
        project_id,
        session_id: None,
        source: FindingSource::Static,
        rule_id: rule_id.to_owned(),
        title: String::new(),
        severity: Severity::Info,
        confidence: Confidence::Medium,
        cwe: String::new(),
        file: Some(file.to_owned()),
        line: Some(line),
        endpoint_id: None,
        param: None,
        fingerprint: Finding::fingerprint_of(&key),
        description: String::new(),
        evidence: Evidence::default(),
        recommendation: String::new(),
    }
}

fn flow_finding(project_id: Uuid, hit: &Hit, nth: usize) -> Finding {
    let rule = rule(hit.class);
    let nth = nth.to_string();
    let code = hit.code.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = finding(project_id, rule.id, &hit.file, hit.line, &[&code, &nth]);
    let param = hit.source.clone();
    out.title = format!("{} from `{param}`", rule.title);
    out.severity = rule.severity;
    out.confidence = Confidence::High;
    out.cwe = rule.cwe.into();
    out.param = Some(param);
    out.description = format!(
        "Request input {} without being made safe on the way.",
        rule.what
    );
    out.recommendation = rule.fix.into();
    out.evidence.trace = hit.trace.clone();
    out
}

/// A relative path for reporting even when the real one is not valid
/// Unicode: `pc_js::relative` (which `read_other`'s own output otherwise
/// uses) returns `None` for that case, which must never mean the file is
/// silently left out of `skipped` too.
fn relative_lossy(root: &Path, path: &Path) -> String {
    pc_js::relative(root, path).unwrap_or_else(|| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    })
}

/// A byte-order mark, or enough NUL bytes in the first stretch of the file
/// to say this is UTF-16 or similar, not UTF-8: decoding it as UTF-8 regardless
/// (lossily) would turn every secret and every brace in it to replacement
/// characters, which must read as "not checked", never as "checked and
/// clean".
fn looks_like_utf16(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    let sample = &bytes[..bytes.len().min(256)];
    sample.len() >= 4 && sample.iter().filter(|b| **b == 0).count() * 3 >= sample.len()
}

/// A test file: `test`, `tests`, `__tests__` or `cypress` as a path
/// segment, or `.spec.` / `.test.` in the file name -- exactly as named,
/// each checked as a whole segment so a real file that merely contains one
/// of these words, such as a juice shop's own `cypressJuiceDispenser.ts`,
/// is not caught by it. Kept apart from `pc_analyzer`'s own, similarly
/// named but not identical check, which this crate does not reuse because
/// it is private.
fn is_test_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let mut segments = lower.split('/').rev();
    let name = segments.next().unwrap_or_default();
    name.contains(".spec.") || name.contains(".test.") || {
        let mut segments = lower.split('/');
        segments.any(|s| matches!(s, "test" | "tests" | "__tests__" | "cypress"))
    }
}

/// Several findings of the same rule *and* the same kind of secret in one
/// file become one, naming the count and the first few lines, instead of
/// repeating the same thing -- almost always a batch of unrelated sample
/// or translation values, not a batch of unrelated problems -- once per
/// match. The kind of secret (carried in `title`, e.g. "hard-coded
/// credential" vs. a specific token format) is part of the grouping key
/// too, so two different kinds sharing a rule never merge into one that
/// hides which of them is actually there. Never drops any of them: every
/// original finding's own evidence survives in the merged one's trace,
/// even the ones the description does not list by line, and the merged
/// fingerprint is built from every member's own fingerprint, so it changes
/// if the set of secrets behind it does, rather than staying identical
/// (and so reading, across scans, as "nothing changed here") when one is
/// swapped for a different one.
fn collapse_repeats_per_file(findings: Vec<Finding>) -> Vec<Finding> {
    let mut groups: HashMap<(String, String, String), Vec<Finding>> = HashMap::new();
    for found in findings {
        let key = (
            found.file.clone().unwrap_or_default(),
            found.rule_id.clone(),
            found.title.clone(),
        );
        groups.entry(key).or_default().push(found);
    }
    const SHOWN: usize = 5;
    let mut out = Vec::new();
    for mut group in groups.into_values() {
        group.sort_by_key(|f| f.line.unwrap_or(0));
        if group.len() == 1 {
            out.push(group.into_iter().next().expect("len == 1"));
            continue;
        }
        let count = group.len();
        let mut merged = group[0].clone();
        let lines: Vec<String> = group
            .iter()
            .take(SHOWN)
            .map(|f| f.line.unwrap_or(0).to_string())
            .collect();
        let rest = count.saturating_sub(SHOWN);
        let shown = if rest > 0 {
            format!("lines {} and {rest} more", lines.join(", "))
        } else {
            format!("lines {}", lines.join(", "))
        };
        merged.description = format!(
            "{} Found {count} times in this file ({shown}); each is kept in full below.",
            merged.description
        );
        merged.recommendation =
            merged
                .recommendation
                .replacen("this value", "every value listed above", 1);
        merged.evidence.trace = group
            .iter()
            .flat_map(|f| f.evidence.trace.iter().cloned())
            .collect();
        let mut key_parts: Vec<&str> = vec!["static", &merged.rule_id];
        let file = merged.file.clone().unwrap_or_default();
        key_parts.push(&file);
        key_parts.push("collapsed");
        // A member's own fingerprint is (rule, file, name) -- never the
        // value, by design: a hardcoded secret that gets rotated in place
        // is still the same unresolved issue, not a new one, and hashing
        // a low-entropy value directly, unsalted, into a fingerprint this
        // crate stores and shows back would itself leak which common
        // values are in use. For several secrets sharing one name on
        // different lines, that leaves this merged fingerprint unable to
        // tell "the value on an existing line changed" from "nothing
        // changed" -- only line numbers move. Adding or removing one is
        // still caught, through its own member joining or leaving.
        let lines: Vec<String> = group
            .iter()
            .map(|f| f.line.unwrap_or(0).to_string())
            .collect();
        let members: Vec<&str> = group
            .iter()
            .zip(&lines)
            .flat_map(|(f, line)| [f.fingerprint.as_str(), line.as_str()])
            .collect();
        key_parts.extend(members);
        merged.fingerprint = Finding::fingerprint_of(&key_parts);
        out.push(merged);
    }
    out
}

/// `skipped` gets a `(path, reason)` for every config-like file this could
/// not read, the same honesty the source files get: a secret in a file
/// this never actually looked at must never read as one it checked and
/// found clean.
fn read_other(root: &Path, skipped: &mut Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                skipped.push((
                    relative_lossy(root, &dir),
                    format!("could not list this folder: {e}"),
                ));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    skipped.push((
                        relative_lossy(root, &dir),
                        format!("could not read an entry in this folder: {e}"),
                    ));
                    continue;
                }
            };
            let path = entry.path();
            let rel = relative_lossy(root, &path);
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(e) => {
                    skipped.push((
                        rel,
                        format!("could not tell what kind of entry this is: {e}"),
                    ));
                    continue;
                }
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if kind.is_dir() {
                if !pc_js::SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(path);
                }
                continue;
            }
            let config = [".json", ".yml", ".yaml", ".toml", ".pem", ".key"]
                .iter()
                .any(|e| name.ends_with(e));
            // Lock files are noise; proofcell.json holds test identities on purpose.
            let skip = name.ends_with("-lock.json")
                || name.ends_with("-lock.yaml")
                || name == "proofcell.json";
            if !kind.is_file() || !config || skip {
                continue;
            }
            match entry.metadata() {
                Ok(m) if m.len() > 512 * 1024 => {
                    skipped.push((rel, "it is over 512 KiB".into()));
                }
                Ok(_) => match std::fs::read(&path) {
                    Ok(bytes) if looks_like_utf16(&bytes) => {
                        skipped.push((rel, "it looks like UTF-16, not UTF-8".into()));
                    }
                    Ok(bytes) => out.push((rel, String::from_utf8_lossy(&bytes).into_owned())),
                    Err(e) => skipped.push((rel, format!("could not read it: {e}"))),
                },
                Err(e) => skipped.push((rel, format!("could not read its size: {e}"))),
            }
        }
    }
    out.sort();
    out
}

fn secret_findings(project_id: Uuid, file: &str, text: &str, out: &mut Vec<Finding>) {
    for secret in secrets::scan(text) {
        let mut found = finding(project_id, secret.rule, file, secret.line, &[&secret.name]);
        found.title = format!("Secret in source: {}", secret.what);
        found.severity = if secret.high {
            Severity::Critical
        } else {
            Severity::High
        };
        found.confidence = if secret.high {
            Confidence::High
        } else {
            Confidence::Medium
        };
        found.cwe = "CWE-798".into();
        found.description = format!(
            "A {} is stored in the source code, where everyone with the repository can read it.",
            secret.what
        );
        found.recommendation =
            "Revoke this value, then read the new one from the environment or a secret store."
                .into();
        found.evidence.trace = vec![TraceStep {
            file: file.to_owned(),
            line: secret.line,
            code: secret.code,
            // Named so this stands on its own once several of these sit
            // together in one finding's trace, not just the first.
            note: format!("{}: {} (value shown masked)", secret.what, secret.name),
        }];
        out.push(found);
    }
}

/// What a static scan covered, not only what it found: a file nowhere in
/// `files_read` or `skipped` was outside `pc_js::source_files` to begin with
/// (not JS/TS, over the size limit, or in `node_modules`).
pub struct StaticScan {
    pub findings: Vec<Finding>,
    pub files_read: Vec<String>,
    /// File, and why it could not be analyzed (or not fully).
    pub skipped: Vec<(String, String)>,
}

/// The known HTTP-verb-like method names a route can be registered under,
/// matching `pc_analyzer`'s own `METHODS` (plus `use`, which never becomes
/// an `Endpoint`, so it needs no span here -- middleware's own body never
/// matches any endpoint's span, which already keeps a finding inside it
/// unattributed).
const ROUTE_METHODS: [&str; 8] = [
    "get", "post", "put", "delete", "patch", "options", "head", "all",
];

/// One `X.verb(...)` registration call found in the syntax tree: `line` is
/// the verb token's own start line -- `router.route(p).get(h)` reports the
/// line of `get`, not of `route`, the same convention `pc_analyzer` itself
/// uses for `Endpoint.line` -- and `span` is the call's *arguments* alone
/// (`(h)`, not `router.route(p).get(h)`), so a chained
/// `.route(p).get(h1).post(h2)` gives GET and POST non-overlapping spans,
/// instead of POST's naive span (which starts at `router`) swallowing
/// GET's handler too.
struct Registration {
    method: String,
    line: u32,
    span: (u32, u32),
}

fn find_registrations(file: &SourceFile) -> Vec<Registration> {
    let mut found = Vec::new();
    pc_js::walk(file.root(), &mut |node| {
        if node.kind() != "call_expression" {
            return;
        }
        let Some(function) = node.child_by_field_name("function") else {
            return;
        };
        let Some(property) = function.child_by_field_name("property") else {
            return;
        };
        let method = file.text(property).to_ascii_lowercase();
        if !ROUTE_METHODS.contains(&method.as_str()) {
            return;
        }
        let Some(arguments) = node.child_by_field_name("arguments") else {
            return;
        };
        found.push(Registration {
            method,
            line: file.line(property),
            span: (
                file.line(arguments),
                arguments.end_position().row as u32 + 1,
            ),
        });
    });
    found
}

/// Sets `Finding.endpoint_id` only when its line is known to lie inside
/// that specific route's own registration call -- never a guess from
/// "the nearest route registered before it", which a helper function
/// defined between two routes and called from the *later* one, not the
/// nearer one, would get wrong, hiding the finding from the route that
/// really has it (the server drops a finding that names a different
/// endpoint than the one being tested). A file with no route registered
/// at all (a shared helper such as `db.js`), a registration this syntax
/// walk could not resolve to a span, or two registrations whose spans
/// both cover the line (two verbs sharing one line, the same handler
/// registered under two routes) all leave `endpoint_id` as `None`.
fn attribute_routes(files: &[SourceFile], root: &Path, findings: &mut [Finding]) {
    let Ok(endpoints) = pc_analyzer::list_endpoints(root) else {
        return;
    };
    if endpoints.is_empty() {
        return;
    }
    // Every registration call this syntax walk found, per file, keyed by
    // (method, line) the same way `pc_analyzer` itself identifies one --
    // `None` once a second call lands on the same key, since there is then
    // no single span to trust for it.
    // (file) -> (method, line) -> that registration's own span, or None once
    // a second one lands on the same key.
    type Span = (u32, u32);
    type ByKey = HashMap<(String, u32), Option<Span>>;
    let mut by_file: HashMap<&str, ByKey> = HashMap::new();
    for file in files {
        if !endpoints.iter().any(|e| e.file == file.path) {
            continue;
        }
        let registrations = by_file.entry(file.path.as_str()).or_default();
        for found in find_registrations(file) {
            let key = (found.method, found.line);
            registrations
                .entry(key)
                .and_modify(|span| *span = None)
                .or_insert(Some(found.span));
        }
    }
    // Each endpoint's own span, resolved through that map -- `None` when
    // this walk never found a matching, unambiguous registration for it.
    let mut spans: Vec<(&str, &str, (u32, u32))> = Vec::new();
    for endpoint in &endpoints {
        let key = (endpoint.method.to_ascii_lowercase(), endpoint.line);
        if let Some(Some(span)) = by_file
            .get(endpoint.file.as_str())
            .and_then(|r| r.get(&key))
        {
            spans.push((endpoint.file.as_str(), endpoint.id.as_str(), *span));
        }
    }
    for found in findings.iter_mut() {
        if found.endpoint_id.is_some() {
            continue;
        }
        let (Some(file), Some(line)) = (found.file.as_deref(), found.line) else {
            continue;
        };
        let mut matches = spans
            .iter()
            .filter(|(f, _, (start, end))| *f == file && *start <= line && line <= *end);
        if let (Some((_, id, _)), None) = (matches.next(), matches.next()) {
            found.endpoint_id = Some((*id).to_owned());
        }
    }
}

/// Reads a source file as text even when it is not valid UTF-8, instead of
/// dropping it: a scan that silently skips a file must never read as having
/// passed it.
/// `Err` names why this source file was not read: an I/O error, or (the same
/// check `read_other` uses) that it looks like UTF-16, which decoding
/// lossily as UTF-8 regardless would turn into replacement characters --
/// hiding whatever it actually contains behind a scan that reads as having
/// checked it and found nothing.
fn read_lossy(root: &Path, path: &str) -> Result<String, String> {
    let bytes = std::fs::read(root.join(path)).map_err(|e| format!("could not read it: {e}"))?;
    if looks_like_utf16(&bytes) {
        return Err("it looks like UTF-16, not UTF-8".into());
    }
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

/// How much stack a dedicated thread gets for [`run_static`]. `MAX_SYNTAX_DEPTH`
/// bounds our own recursion, but tree-sitter's native tree, built and torn
/// down just as deep, recurses on the same thread and is not ours to bound;
/// giving it a generous stack of its own is the standard mitigation for that.
const SCAN_STACK_BYTES: usize = 64 * 1024 * 1024;

/// Scans the project at `root`. Reads files only; nothing is executed.
pub fn run_static(root: &Path, project_id: Uuid) -> anyhow::Result<StaticScan> {
    let root = root.to_path_buf();
    std::thread::Builder::new()
        .stack_size(SCAN_STACK_BYTES)
        .spawn(move || scan_project(&root, project_id))
        .context("could not start the analysis thread")?
        .join()
        .map_err(|_| anyhow::anyhow!("the analysis thread panicked"))?
}

fn scan_project(root: &Path, project_id: Uuid) -> anyhow::Result<StaticScan> {
    anyhow::ensure!(root.is_dir(), "{} is not a folder", root.display());
    let mut skipped: Vec<(String, String)> = Vec::new();
    let mut files: Vec<SourceFile> = Vec::new();
    for path in pc_js::source_files(root) {
        let source = match read_lossy(root, &path) {
            Ok(source) => source,
            Err(reason) => {
                skipped.push((path, reason));
                continue;
            }
        };
        match pc_js::parse(&path, source) {
            Ok(file) => files.push(file),
            Err(e) => skipped.push((path, format!("could not parse it: {e}"))),
        }
    }
    let files_read: Vec<String> = files.iter().map(|f| f.path.clone()).collect();

    let mut engine = Engine::new(&files, root);
    engine.run();
    for &index in &engine.overflowed {
        skipped.push((
            files[index].path.clone(),
            "too deeply nested, or too large, to analyze fully".into(),
        ));
    }

    let mut out = Vec::new();
    let mut seen: HashMap<(u16, &str, &str), usize> = HashMap::new();
    for hit in engine.hits.values() {
        let nth = seen
            .entry((hit.class, hit.file.as_str(), hit.code.as_str()))
            .or_default();
        out.push(flow_finding(project_id, hit, *nth));
        *nth += 1;
    }

    for danger in engine.dangerous.values() {
        // Input reaching it is already reported as something worse.
        if engine
            .hits
            .values()
            .any(|h| h.file == danger.file && h.line == danger.line)
        {
            continue;
        }
        let mut found = finding(
            project_id,
            "static.dangerous-call",
            &danger.file,
            danger.line,
            &[&danger.code],
        );
        found.title = format!("Risky call: {}", danger.what);
        found.severity = Severity::Low;
        found.confidence = Confidence::Low;
        found.cwe = "CWE-95".into();
        found.description = "This runs text as code or as a command. No request input was traced to it, but any change that lets input in would be exploitable.".into();
        found.recommendation =
            "Replace it with a fixed function, or `execFile` with an argument list.".into();
        found.evidence.trace = vec![TraceStep {
            file: danger.file.clone(),
            line: danger.line,
            code: danger.code.clone(),
            note: danger.what.into(),
        }];
        out.push(found);
    }

    for file in &files {
        secret_findings(project_id, &file.path, &file.source, &mut out);
        let mut counts: HashMap<(&str, String), usize> = HashMap::new();
        for weak in config::scan(file) {
            let text = weak.detail.clone();
            let nth = counts.entry((weak.rule, text.clone())).or_default();
            let index = nth.to_string();
            *nth += 1;
            let mut found = finding(
                project_id,
                weak.rule,
                &file.path,
                weak.line,
                &[&text, &index],
            );
            found.title = weak.title.into();
            found.severity = weak.severity;
            found.cwe = weak.cwe.into();
            found.description = format!("{}.", weak.title);
            found.recommendation = weak.fix.into();
            found.evidence.trace = vec![TraceStep {
                file: file.path.clone(),
                line: weak.line,
                code: weak.detail,
                note: weak.title.into(),
            }];
            out.push(found);
        }
    }
    let mut non_code = Vec::new();
    for (path, text) in read_other(root, &mut skipped) {
        secret_findings(project_id, &path, &text, &mut non_code);
    }
    out.extend(collapse_repeats_per_file(non_code));
    if let Some((index, line)) = config::missing_headers(&files) {
        let file = &files[index];
        let mut found = finding(
            project_id,
            "static.missing-security-headers",
            &file.path,
            line,
            &[],
        );
        found.title = "No security headers".into();
        found.severity = Severity::Info;
        found.cwe = "CWE-693".into();
        found.description =
            "The application sets no Content-Security-Policy or related headers.".into();
        found.recommendation = "Add `helmet()` before the routes.".into();
        found.evidence.trace = vec![TraceStep {
            file: file.path.clone(),
            line,
            code: file.line_text(line).to_owned(),
            note: "the app is created here".into(),
        }];
        out.push(found);
    }

    attribute_routes(&files, root, &mut out);

    // Still reported, never dropped: a test file can have the exact flaw
    // this finding describes, intentionally or not, and hiding it would
    // be its own silent coverage loss. Only its priority changes.
    for found in &mut out {
        if found.file.as_deref().is_some_and(is_test_file) {
            found.severity = Severity::Info;
            found.description = format!(
                "{} This is in a test file, kept for visibility only.",
                found.description
            );
        }
    }

    out.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });

    // Belt and braces: whatever built a trace line or a note, mask anything
    // in it that still looks like a secret before it leaves this function.
    for found in &mut out {
        for step in &mut found.evidence.trace {
            step.code = secrets::redact(&step.code);
            step.note = secrets::redact(&step.note);
        }
        if let Some(note) = &mut found.evidence.note {
            *note = secrets::redact(note);
        }
    }

    skipped.sort();
    skipped.dedup();
    Ok(StaticScan {
        findings: out,
        files_read,
        skipped,
    })
}

#[cfg(test)]
mod tests;
