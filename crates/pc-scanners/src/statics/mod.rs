//! White-box analysis of the whole project.

mod calls;
mod config;
mod secrets;
mod taint;
mod value;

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

fn read_other(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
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
            let small = entry.metadata().is_ok_and(|m| m.len() <= 512 * 1024);
            if kind.is_file()
                && config
                && !skip
                && small
                && let Ok(text) = std::fs::read_to_string(&path)
                && let Some(rel) = pc_js::relative(root, &path)
            {
                out.push((rel, text));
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
            note: "value shown masked".into(),
        }];
        out.push(found);
    }
}

/// Scans the project at `root`. Reads files only; nothing is executed.
pub fn run_static(root: &Path, project_id: Uuid) -> anyhow::Result<Vec<Finding>> {
    anyhow::ensure!(root.is_dir(), "{} is not a folder", root.display());
    let files: Vec<SourceFile> = pc_js::source_files(root)
        .iter()
        .filter_map(|path| pc_js::parse_file(root, path).ok())
        .collect();

    let mut engine = Engine::new(&files, root);
    engine.run();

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
    for (path, text) in read_other(root) {
        secret_findings(project_id, &path, &text, &mut out);
    }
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

    out.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    Ok(out)
}

#[cfg(test)]
mod tests;
