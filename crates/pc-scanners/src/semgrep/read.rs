//! Semgrep's JSON report as findings. Titles, severities and advice are those of our own
//! rules. The report has no source lines and no taint traces, so both come from the files
//! that went into the job.

use super::{CODE, Job, project_path, python};
use crate::statics::{Routes, is_test_file, redact, secret_findings};
use crate::{StaticScan, merge::sort};
use anyhow::{Context as _, bail};
use pc_core::{Confidence, Endpoint, Evidence, Finding, FindingSource, Severity, Stack, TraceStep};
use regex::Regex;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

const TOOL: &str = "semgrep";
/// Source lines of one dangerous call that a trace step shows.
const SHOWN_LINES: u32 = 6;

#[derive(Deserialize)]
struct Report {
    results: Vec<Match>,
    #[serde(default)]
    errors: Vec<Problem>,
    paths: Paths,
}

#[derive(Deserialize)]
struct Paths {
    scanned: Vec<String>,
}

#[derive(Deserialize)]
struct Match {
    path: String,
    start: Position,
    end: Position,
    extra: Extra,
}

#[derive(Deserialize, Clone, Copy)]
struct Position {
    line: u32,
    col: u32,
}

#[derive(Deserialize)]
struct Extra {
    /// The name of the input, or the rules' placeholder for "no name".
    message: String,
    metadata: Metadata,
}

#[derive(Deserialize)]
struct Metadata {
    rule_id: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    cwe: String,
    #[serde(default)]
    severity: String,
    #[serde(default)]
    what: String,
    #[serde(default)]
    advice: String,
    #[serde(default)]
    secret: bool,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(default)]
    level: String,
    /// A name, or a name followed by details.
    #[serde(rename = "type", default)]
    kind: serde_json::Value,
    path: Option<String>,
    #[serde(default)]
    message: String,
}

/// What Semgrep found in `job`. `exit_code` is `None` if it was stopped for taking too long.
///
/// An error means that Semgrep checked nothing. Anything less than that is in `skipped`,
/// file by file.
pub fn read(
    job: &Job,
    stdout: &[u8],
    exit_code: Option<i64>,
    project_id: Uuid,
    endpoints: &[Endpoint],
) -> anyhow::Result<StaticScan> {
    let Some(exit) = exit_code else {
        bail!(
            "Semgrep did not finish within {} seconds",
            job.timeout.as_secs()
        );
    };
    let report: Report = serde_json::from_slice(stdout)
        .with_context(|| format!("Semgrep ended with exit code {exit} without a report"))?;
    if exit != 0 && report.results.is_empty() {
        let said = report.errors.iter().map(|p| short(&p.message)).next();
        bail!(
            "Semgrep stopped with exit code {exit}: {}",
            said.unwrap_or_else(|| "it did not say why".into())
        );
    }

    let sources: BTreeMap<String, String> = job
        .sources()
        .map(|(path, bytes)| (path, String::from_utf8_lossy(bytes).into_owned()))
        .collect();
    let gaps = gaps(job, &report, &sources, exit);

    // Attribution builds syntax trees, which wants more stack than a server thread has.
    let findings = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn_scoped(scope, || {
                findings(job.stack, &report, &sources, project_id, endpoints)
            })
            .context("could not start the analysis thread")?
            .join()
            .map_err(|_| anyhow::anyhow!("reading Semgrep's report panicked"))
    })?;

    let files_read = sources
        .keys()
        .filter(|path| !gaps.contains_key(*path))
        .cloned()
        .collect();
    let mut skipped: Vec<(String, String)> = job.skipped.clone();
    skipped.extend(gaps);
    skipped.sort();
    skipped.dedup();
    Ok(StaticScan {
        findings,
        files_read,
        skipped,
    })
}

/// The end of what Semgrep wrote besides its report, to say why it failed. It can quote the
/// project's source, so secrets are masked, and before the text is cut: half a key would no
/// longer look like one.
pub fn last_words(stderr: &str) -> String {
    let said = redact(stderr.trim());
    let from = said.char_indices().rev().nth(499).map_or(0, |(at, _)| at);
    said[from..].to_owned()
}

/// The files Semgrep did not fully check, each with why.
fn gaps(
    job: &Job,
    report: &Report,
    sources: &BTreeMap<String, String>,
    exit: i64,
) -> BTreeMap<String, String> {
    let mut gaps = BTreeMap::new();
    let mut everywhere = None;
    if exit != 0 {
        everywhere = Some(format!(
            "Semgrep ended with exit code {exit}, so this may not be fully checked"
        ));
    }
    for problem in &report.errors {
        let kind = match &problem.kind {
            serde_json::Value::Array(parts) => parts.first().and_then(|p| p.as_str()),
            other => other.as_str(),
        }
        .unwrap_or_default();
        let reason = if kind.contains("Pars") || kind.contains("Syntax") || kind.contains("Lexical")
        {
            "Semgrep could not parse all of it, so parts of it were not checked".to_owned()
        } else if kind.contains("Timeout") {
            "Semgrep ran out of time on it".to_owned()
        } else if kind.contains("Memory") {
            "Semgrep ran out of memory on it".to_owned()
        } else {
            format!("Semgrep reported a problem: {}", short(&problem.message))
        };
        match &problem.path {
            Some(path) => {
                gaps.entry(local(path)).or_insert(reason);
            }
            // About no file in particular, and more than a remark.
            None if !matches!(problem.level.as_str(), "warn" | "info") => {
                everywhere.get_or_insert(reason);
            }
            None => {}
        }
    }
    let scanned: BTreeSet<String> = report.paths.scanned.iter().map(|p| local(p)).collect();
    for path in sources.keys() {
        if !scanned.contains(path) {
            gaps.entry(path.clone())
                .or_insert_with(|| "Semgrep did not scan it".into());
        } else if let Some(reason) = &everywhere {
            gaps.entry(path.clone()).or_insert_with(|| reason.clone());
        }
    }
    debug_assert!(job.sources().count() == sources.len());
    gaps
}

/// The path in the project of a path in the report.
fn local(path: &str) -> String {
    project_path(path.strip_prefix(CODE).unwrap_or(path))
}

fn short(message: &str) -> String {
    let line = message.lines().next().unwrap_or_default().trim();
    redact(line).chars().take(200).collect()
}

/// One match of a rule of ours, ready to become a finding.
struct Found<'a> {
    rule_id: &'a str,
    file: String,
    start: Position,
    end: Position,
    param: Option<String>,
    metadata: &'a Metadata,
}

fn findings(
    stack: Stack,
    report: &Report,
    sources: &BTreeMap<String, String>,
    project_id: Uuid,
    endpoints: &[Endpoint],
) -> Vec<Finding> {
    // One finding for each rule and line: a rule can match one call once for each input.
    let mut places: BTreeMap<(String, u32, &str), Found<'_>> = BTreeMap::new();
    let mut secret_lines: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut matches: Vec<&Match> = report.results.iter().collect();
    matches.sort_by_key(|m| (&m.path, m.start.line, m.start.col));
    for found in matches {
        let metadata = &found.extra.metadata;
        let Some(rule_id) = metadata.rule_id.as_deref() else {
            continue;
        };
        let file = local(&found.path);
        if !sources.contains_key(&file) {
            continue;
        }
        if rule_id == "static.secret" {
            secret_lines
                .entry(file)
                .or_default()
                .insert(found.start.line);
            continue;
        }
        let message = &found.extra.message;
        let param = (!message.starts_with('$')).then(|| message.clone());
        let key = (file.clone(), found.start.line, rule_id);
        let entry = places.entry(key).or_insert(Found {
            rule_id,
            file,
            start: found.start,
            end: found.end,
            param: None,
            metadata,
        });
        if entry.param.is_none() && param.is_some() {
            entry.param = param;
            entry.start = found.start;
            entry.end = found.end;
        }
    }

    let places_of = Places::new(stack, sources, endpoints);
    let mut out = Vec::new();
    let mut seen: HashMap<(&str, String, String), usize> = HashMap::new();
    for found in places.values() {
        let Some(source) = sources.get(&found.file) else {
            continue;
        };
        let endpoint = places_of.at(&found.file, found.start.line);
        let mut finding = flow_finding(project_id, found, source, &places_of);
        let code = finding
            .evidence
            .trace
            .last()
            .map(|step| step.code.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        let nth = seen
            .entry((found.rule_id, found.file.clone(), code.clone()))
            .or_default();
        finding.fingerprint =
            Finding::fingerprint_of(&[TOOL, found.rule_id, &found.file, &code, &nth.to_string()]);
        *nth += 1;
        finding.endpoint_id = endpoint.map(str::to_owned);
        out.push(finding);
    }

    // Semgrep only points at the lines: whether a value there is a secret, and how much of
    // it may be shown, is judged as in Proofcell's own scan.
    for (file, lines) in secret_lines {
        let Some(source) = sources.get(&file) else {
            continue;
        };
        let mut secrets = Vec::new();
        secret_findings(project_id, &file, source, &mut secrets);
        for mut finding in secrets {
            let Some(line) = finding.line.filter(|l| lines.contains(l)) else {
                continue;
            };
            let name = finding.title.clone();
            finding.tool = Some(TOOL.into());
            finding.fingerprint = Finding::fingerprint_of(&[TOOL, &finding.rule_id, &file, &name]);
            finding.endpoint_id = places_of.only_user(&file, line).map(str::to_owned);
            // The same name on several lines is one finding, as in our own scan.
            if !out
                .iter()
                .any(|f: &Finding| f.fingerprint == finding.fingerprint)
            {
                out.push(finding);
            }
        }
    }

    for finding in &mut out {
        let file = finding.file.clone().unwrap_or_default();
        if is_test_file(&file) || is_python_test(&file) {
            finding.severity = Severity::Info;
            finding.description = format!(
                "{} This is in a test file, kept for visibility only.",
                finding.description
            );
        }
        for step in &mut finding.evidence.trace {
            step.code = redact(&step.code);
            step.note = redact(&step.note);
        }
    }
    sort(&mut out);
    out
}

fn is_python_test(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.ends_with(".py")
        && (name.starts_with("test_") || name.ends_with("_test.py") || name == "conftest.py")
}

fn flow_finding(project_id: Uuid, found: &Found<'_>, source: &str, places: &Places<'_>) -> Finding {
    let lines: Vec<&str> = source.lines().collect();
    let line = found.start.line;
    let text = |number: u32| {
        lines
            .get(number.saturating_sub(1) as usize)
            .copied()
            .unwrap_or_default()
    };
    // The matched expression, when it is within its first line.
    let expression: String = if found.end.line == line {
        let skip = found.start.col.saturating_sub(1) as usize;
        let take = found.end.col.saturating_sub(found.start.col) as usize;
        text(line).chars().skip(skip).take(take).collect()
    } else {
        String::new()
    };
    let last = found.end.line.min(line + SHOWN_LINES - 1);
    let sink = (line..=last)
        .map(|n| text(n).trim())
        .collect::<Vec<_>>()
        .join("\n");

    let what = found.metadata.what.as_str();
    let taint = !what.is_empty();
    let mut param = found.param.clone();
    let mut trace = Vec::new();
    if taint {
        let from = places.function_start(&found.file, line);
        if let Some(name) = &param {
            if let Some(at) = source_line(&lines, from, line, name, places.stack) {
                trace.push(step(
                    &found.file,
                    at,
                    text(at),
                    format!("`{name}` comes with the request"),
                ));
            }
            if let Some(field) = field_of(&sink, name, places.stack) {
                param = Some(field);
            }
        }
        if let Some(at) = assignment(&lines, from, line, expression.trim())
            && trace.iter().all(|s: &TraceStep| s.line != at)
        {
            let note = format!("it is put into `{}`", expression.trim());
            trace.push(step(&found.file, at, text(at), note));
        }
    }
    let note = if taint {
        format!("the value {what}")
    } else {
        found.metadata.title.clone()
    };
    trace.push(TraceStep {
        file: found.file.clone(),
        line,
        code: sink,
        note,
    });

    let title = match &param {
        Some(name) => format!("{} from `{name}`", found.metadata.title),
        None => found.metadata.title.clone(),
    };
    let description = if taint {
        format!("Request input {what} without being made safe on the way.")
    } else {
        format!("{}.", found.metadata.title)
    };
    if found.metadata.secret {
        for step in &mut trace {
            step.code = mask_strings(&step.code);
        }
    }
    Finding {
        id: Uuid::new_v4(),
        project_id,
        session_id: None,
        source: FindingSource::Static,
        tool: Some(TOOL.into()),
        rule_id: found.rule_id.to_owned(),
        title,
        severity: severity(&found.metadata.severity),
        confidence: Confidence::Medium,
        cwe: found.metadata.cwe.clone(),
        file: Some(found.file.clone()),
        line: Some(line),
        endpoint_id: None,
        param,
        fingerprint: String::new(),
        description,
        evidence: Evidence {
            trace,
            ..Evidence::default()
        },
        recommendation: found.metadata.advice.clone(),
    }
}

fn step(file: &str, line: u32, code: &str, note: String) -> TraceStep {
    TraceStep {
        file: file.to_owned(),
        line,
        code: code.trim().to_owned(),
        note,
    }
}

fn severity(name: &str) -> Severity {
    match name {
        "critical" => Severity::Critical,
        "high" => Severity::High,
        "medium" => Severity::Medium,
        "low" => Severity::Low,
        _ => Severity::Info,
    }
}

/// Hides what is between quotes, for lines that are reported because one of them is a key.
fn mask_strings(code: &str) -> String {
    let mut out = String::new();
    let mut open = None;
    for c in code.chars() {
        match open {
            Some(quote) if c == quote => {
                open = None;
                out.push('…');
                out.push(c);
            }
            Some(_) => {}
            None => {
                open = matches!(c, '"' | '\'' | '`').then_some(c);
                out.push(c);
            }
        }
    }
    out
}

fn has_word(text: &str, word: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word)
        .any(|(at, _)| !text[..at].ends_with(part) && !text[at + word.len()..].starts_with(part))
}

/// Where the input `name` enters: in a Python handler its signature, in JavaScript the
/// nearest line above that reads it from the request.
fn source_line(lines: &[&str], from: u32, sink: u32, name: &str, stack: Stack) -> Option<u32> {
    let mut range = (from..=sink).filter(|&n| {
        let line = lines.get(n as usize - 1).copied().unwrap_or_default();
        has_word(line, name)
            && (stack == Stack::Fastapi || line.contains("req.") || line.contains("request."))
    });
    match stack {
        Stack::Fastapi => range.next(),
        Stack::Express => range.next_back(),
    }
}

/// The line above the sink that puts something into the variable the sink is given.
fn assignment(lines: &[&str], from: u32, sink: u32, name: &str) -> Option<u32> {
    let identifier = !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !name.starts_with(|c: char| c.is_numeric());
    if !identifier {
        return None;
    }
    let assigns = Regex::new(&format!(r"(^|[^.\w]){name}\s*(:[^=]*)?=([^=]|$)")).ok()?;
    (from..sink).rev().find(|&n| {
        let line = lines.get(n as usize - 1).copied().unwrap_or_default();
        !line.trim_start().starts_with("def ") && assigns.is_match(line)
    })
}

/// `body` carries the whole request body; `body.host` names the input.
fn field_of(sink: &str, name: &str, stack: Stack) -> Option<String> {
    if stack != Stack::Fastapi {
        return None;
    }
    let pattern =
        format!(r#"\b{name}(?:\.get\(\s*["'](\w+)["']|\[\s*["'](\w+)["']\s*\]|\.(\w+)\b(\s*\()?)"#);
    let found = Regex::new(&pattern).ok()?.captures(sink)?;
    if found.get(4).is_some() {
        return None;
    }
    let field = found.get(1).or(found.get(2)).or(found.get(3))?;
    Some(field.as_str().to_owned())
}

/// Which endpoint a line belongs to, as far as that is certain.
struct Places<'a> {
    stack: Stack,
    routes: Routes,
    files: Vec<pc_js::SourceFile>,
    /// Python handlers: file, endpoint id, first and last line.
    functions: Vec<(String, &'a str, u32, u32)>,
    sources: &'a BTreeMap<String, String>,
}

impl<'a> Places<'a> {
    fn new(stack: Stack, sources: &'a BTreeMap<String, String>, endpoints: &'a [Endpoint]) -> Self {
        let mut files = Vec::new();
        let mut functions = Vec::new();
        match stack {
            Stack::Express => {
                files = sources
                    .iter()
                    .filter_map(|(path, text)| pc_js::parse(path, text.clone()).ok())
                    .collect();
            }
            Stack::Fastapi => {
                for endpoint in endpoints {
                    let file = endpoint.handler_file.as_ref().unwrap_or(&endpoint.file);
                    let from = endpoint.handler_line.unwrap_or(endpoint.line);
                    let Some((def, last)) = sources
                        .get(file)
                        .and_then(|text| python::function_at(text, from))
                    else {
                        continue;
                    };
                    functions.push((file.clone(), endpoint.id.as_str(), from.min(def), last));
                }
            }
        }
        Self {
            stack,
            routes: Routes::new(&files, endpoints),
            files,
            functions,
            sources,
        }
    }

    fn at(&self, file: &str, line: u32) -> Option<&str> {
        if self.stack == Stack::Express {
            return self.routes.at(file, line);
        }
        let mut around = self
            .functions
            .iter()
            .filter(|(f, _, first, last)| f == file && (*first..=*last).contains(&line));
        let (_, id, ..) = around.next()?;
        around.all(|(_, other, ..)| other == id).then_some(*id)
    }

    /// Also a constant at the top of a file that only one route reads.
    fn only_user(&self, file: &str, line: u32) -> Option<&str> {
        let parsed = self.files.iter().find(|f| f.path == file);
        self.at(file, line)
            .or_else(|| self.routes.only_user(parsed?, line))
    }

    /// The first line that may belong to the flow that ends at `line`.
    fn function_start(&self, file: &str, line: u32) -> u32 {
        let fallback = line.saturating_sub(40).max(1);
        if self.stack == Stack::Express {
            return fallback;
        }
        let Some(text) = self.sources.get(file) else {
            return fallback;
        };
        let defs = text.lines().zip(1u32..).filter(|(code, number)| {
            let code = code.trim_start();
            *number <= line && (code.starts_with("def ") || code.starts_with("async def "))
        });
        defs.filter_map(|(_, number)| python::function_at(text, number))
            .filter(|(_, last)| *last >= line)
            .map(|(def, _)| def)
            .last()
            .unwrap_or(fallback)
    }
}
