//! Without Docker: the job, and reading reports. `tests/data/semgrep` holds reports of the
//! pinned image over the sample apps and over two small files, one of them broken
//! (`tests/semgrep.rs` records the former with `SEMGREP_RECORD`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::{Job, job, last_words, read};
use crate::{StaticScan, merge, run_static};
use pc_core::{Endpoint, Severity, Stack};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const VULN_EXPRESS: &str = include_str!("../../tests/data/semgrep/vuln-express.json");
const VULN_FASTAPI: &str = include_str!("../../tests/data/semgrep/vuln-fastapi.json");
const PARTIAL_PARSE: &str = include_str!("../../tests/data/semgrep/partial-parse.json");

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

fn names(job: &Job) -> Vec<&str> {
    job.files.iter().map(|(path, _)| path.as_str()).collect()
}

fn file<'a>(job: &'a Job, name: &str) -> &'a str {
    let found = job.files.iter().find(|(path, _)| path == name);
    std::str::from_utf8(&found.expect(name).1).unwrap()
}

fn recorded(app: &str, stack: Stack, report: &str) -> StaticScan {
    let root = fixture(app);
    let job = job(&root, stack).unwrap();
    let endpoints = pc_analyzer::list_endpoints(&root).unwrap_or_default();
    read(&job, report.as_bytes(), Some(0), Uuid::nil(), &endpoints).unwrap()
}

/// A report of one match of a rule of ours for each `(path, line, message, metadata)`.
fn report(matches: &[(&str, u32, &str, Value)], scanned: &[&str]) -> Vec<u8> {
    let results: Vec<Value> = matches
        .iter()
        .map(|(path, line, message, metadata)| {
            json!({
                "path": path,
                "start": {"line": line, "col": 1},
                "end": {"line": line, "col": 2},
                "extra": {"message": message, "metadata": metadata},
            })
        })
        .collect();
    let report = json!({"results": results, "errors": [], "paths": {"scanned": scanned}});
    serde_json::to_vec(&report).unwrap()
}

fn sqli() -> Value {
    json!({"rule_id": "static.sqli", "title": "SQL injection", "cwe": "CWE-89",
        "severity": "critical", "what": "becomes part of a SQL statement", "advice": "Bind it."})
}

fn places(scan: &StaticScan) -> BTreeSet<(&str, &str, u32)> {
    let findings = scan.findings.iter();
    findings
        .map(|f| {
            let file = f.file.as_deref().unwrap_or_default();
            (f.rule_id.as_str(), file, f.line.unwrap_or_default())
        })
        .collect()
}

#[test]
fn an_express_job_has_the_rules_the_sources_and_nothing_left_out() {
    let dir = project(&[
        ("server.js", "1;\n"),
        ("tests/util.cts", "export const a = 1;\n"),
        ("node_modules/x/index.js", "1;\n"),
        ("README.md", "text\n"),
    ]);
    let job = job(dir.path(), Stack::Express).unwrap();
    let mut files = names(&job);
    files.sort_unstable();
    assert_eq!(
        files,
        [
            "code/.semgrepignore",
            "code/server.js",
            "code/tests/util.cts.ts",
            "rules/javascript.yaml"
        ]
    );
    for wanted in [
        "--json",
        "--metrics=off",
        "--disable-version-check",
        "--disable-nosem",
    ] {
        assert!(job.command.iter().any(|a| a == wanted), "{wanted}");
    }
    let sources: Vec<String> = job.sources().map(|(path, _)| path).collect();
    assert!(
        sources.contains(&"tests/util.cts".to_owned()),
        "{sources:?}"
    );
    assert_eq!(sources.len(), 2);
}

#[test]
fn a_fastapi_job_leaves_out_the_dependencies_of_the_project() {
    let dir = project(&[
        (
            "app/main.py",
            "CurrentUser = Annotated[User, Depends(current)]\n",
        ),
        (".venv/lib/x.py", "x = 1\n"),
        ("secrets.py", "x = 1\n"),
    ]);
    let job = job(dir.path(), Stack::Fastapi).unwrap();
    let rules = file(&job, "rules/python.yaml");
    assert!(!rules.contains("__ALIASES__"));
    assert!(rules.contains("CurrentUser"));
    assert!(names(&job).contains(&"code/app/main.py"));
    assert!(!names(&job).iter().any(|n| n.contains(".venv")));
}

#[test]
fn a_folder_of_the_project_called_env_is_read() {
    let dir = project(&[
        ("main.py", "import env.keys\n"),
        ("env/keys.py", "x = 1\n"),
        ("sandbox/pyvenv.cfg", ""),
        ("sandbox/lib/x.py", "x = 1\n"),
    ]);
    let job = job(dir.path(), Stack::Fastapi).unwrap();
    assert!(names(&job).contains(&"code/env/keys.py"));
    assert!(!names(&job).contains(&"code/sandbox/lib/x.py"));
}

#[test]
fn a_file_that_cannot_go_into_the_job_is_named() {
    let dir = project(&[("server.js", "1;\n"), ("big.js", "")]);
    std::fs::write(dir.path().join("big.js"), vec![b' '; 1024 * 1024 + 1]).unwrap();
    std::fs::write(dir.path().join("wide.js"), [0xff, 0xfe, b'a', 0]).unwrap();
    let job = job(dir.path(), Stack::Express).unwrap();
    let left: Vec<&str> = job.skipped.iter().map(|(path, _)| path.as_str()).collect();
    assert!(
        left.contains(&"big.js") && left.contains(&"wide.js"),
        "{left:?}"
    );
    assert!(!names(&job).contains(&"code/big.js"));
}

#[test]
fn a_project_without_source_is_an_error_and_not_a_clean_scan() {
    let dir = project(&[("README.md", "text\n")]);
    assert!(job(dir.path(), Stack::Express).is_err());
}

#[test]
fn the_report_of_the_express_app_gives_findings_with_places_and_traces() {
    let scan = recorded("vuln-express", Stack::Express, VULN_EXPRESS);
    assert_eq!(scan.findings.len(), 10, "{:#?}", places(&scan));
    assert!(scan.skipped.is_empty(), "{:?}", scan.skipped);
    assert!(scan.files_read.contains(&"server.js".to_owned()));
    for finding in &scan.findings {
        assert_eq!(finding.tool.as_deref(), Some("semgrep"));
        let sink = finding.evidence.trace.last().expect("a trace");
        assert_eq!(Some(sink.line), finding.line, "{finding:#?}");
        assert_eq!(Some(&sink.file), finding.file.as_ref());
    }
    let sqli = scan.findings.iter().find(|f| f.rule_id == "static.sqli");
    let sqli = sqli.expect("SQL injection");
    assert_eq!(sqli.severity, Severity::Critical);
    assert!(sqli.param.is_some(), "{sqli:#?}");
    assert!(sqli.endpoint_id.is_some(), "{sqli:#?}");
    assert!(sqli.evidence.trace.len() > 1, "{sqli:#?}");
}

#[test]
fn the_report_of_the_fastapi_app_gives_the_same_problems() {
    let express = recorded("vuln-express", Stack::Express, VULN_EXPRESS);
    let fastapi = recorded("vuln-fastapi", Stack::Fastapi, VULN_FASTAPI);
    let rules = |scan: &StaticScan| -> BTreeSet<String> {
        scan.findings.iter().map(|f| f.rule_id.clone()).collect()
    };
    assert_eq!(rules(&express), rules(&fastapi));
    assert_eq!(fastapi.findings.len(), 10, "{:#?}", places(&fastapi));
}

/// The endpoints are written out here: which ones a FastAPI project has is not this crate's
/// business.
#[test]
fn a_python_handler_names_its_endpoint() {
    let code = "@router.get(\"/a\")\n@limit(1)\ndef a(q: str):\n    db.execute(\n        q)\n\n\
        def helper(q):\n    db.execute(q)\n";
    let dir = project(&[("app/routes.py", code), ("app/main.py", "x = 1\n")]);
    let job = job(dir.path(), Stack::Fastapi).unwrap();
    // Registered in one file, written in another.
    let endpoint: Endpoint = serde_json::from_value(json!({
        "id": "GET /a", "method": "GET", "path": "/a", "file": "app/main.py", "line": 1,
        "handler": "a", "handler_file": "app/routes.py", "handler_line": 1, "middlewares": [],
    }))
    .unwrap();
    let found = [4, 8].map(|line| ("code/app/routes.py", line, "q", sqli()));
    let found = report(&found, &["code/app/routes.py", "code/app/main.py"]);
    let scan = read(&job, &found, Some(0), Uuid::nil(), &[endpoint]).unwrap();
    let at: Vec<_> = scan
        .findings
        .iter()
        .map(|f| (f.line, f.endpoint_id.as_deref()))
        .collect();
    assert_eq!(at, [(Some(4), Some("GET /a")), (Some(8), None)]);
}

#[test]
fn a_file_that_was_only_partly_parsed_is_skipped_and_still_searched() {
    let dir = project(&[("ok.js", "1;\n2;\n3;\n"), ("broken.js", "1;\n2;\n")]);
    let job = job(dir.path(), Stack::Express).unwrap();
    let scan = read(&job, PARTIAL_PARSE.as_bytes(), Some(0), Uuid::nil(), &[]).unwrap();
    assert_eq!(scan.files_read, ["ok.js"]);
    assert_eq!(scan.skipped.len(), 1, "{:?}", scan.skipped);
    assert_eq!(scan.skipped[0].0, "broken.js");
    assert!(scan.skipped[0].1.contains("could not parse"));
    assert!(places(&scan).contains(&("static.xss", "broken.js", 2)));
}

#[test]
fn a_run_that_checked_nothing_is_an_error() {
    let dir = project(&[("server.js", "1;\n")]);
    let job = job(dir.path(), Stack::Express).unwrap();
    let failed = br#"{"results": [], "errors": [{"level": "error", "message": "bad rule"}],
        "paths": {"scanned": []}}"#;
    for (stdout, code, said) in [
        (&b""[..], None, "did not finish"),
        (&b""[..], Some(137), "exit code 137"),
        (&failed[..], Some(7), "bad rule"),
    ] {
        let error = read(&job, stdout, code, Uuid::nil(), &[])
            .err()
            .expect(said);
        let text = error.to_string();
        assert!(text.contains(said), "{text}");
        // The server ends the sentence.
        assert!(!text.ends_with('.'), "{text}");
    }
}

#[test]
fn a_file_that_was_not_scanned_or_a_bad_exit_is_never_clean() {
    let dir = project(&[("a.js", "1;\n"), ("b.js", "1;\n")]);
    let job = job(dir.path(), Stack::Express).unwrap();

    let one = report(&[], &["code/a.js"]);
    let scan = read(&job, &one, Some(0), Uuid::nil(), &[]).unwrap();
    assert_eq!(scan.files_read, ["a.js"]);
    assert_eq!(scan.skipped[0].0, "b.js");

    let found = report(
        &[("code/a.js", 1, "q", sqli())],
        &["code/a.js", "code/b.js"],
    );
    let scan = read(&job, &found, Some(2), Uuid::nil(), &[]).unwrap();
    assert!(scan.files_read.is_empty(), "{:?}", scan.files_read);
    assert_eq!(scan.skipped.len(), 2);
    assert_eq!(scan.findings.len(), 1);
}

#[test]
fn the_fingerprint_stays_when_the_lines_move() {
    let code = "db.all(`select ${req.query.q}`);\ndb.all(`select ${req.query.q}`);\n";
    let moved = format!("// one\n// two\n{code}");
    let prints = |text: &str, lines: [u32; 2]| {
        let dir = project(&[("a.js", text)]);
        let job = job(dir.path(), Stack::Express).unwrap();
        let found = lines.map(|line| ("code/a.js", line, "q", sqli()));
        let found = report(&found, &["code/a.js"]);
        let scan = read(&job, &found, Some(0), Uuid::nil(), &[]).unwrap();
        let findings = scan.findings.iter();
        findings.map(|f| f.fingerprint.clone()).collect::<Vec<_>>()
    };
    let before = prints(code, [1, 2]);
    assert_eq!(before, prints(&moved, [3, 4]));
    assert_ne!(before[0], before[1], "two calls are two findings");
}

#[test]
fn a_secret_is_judged_as_in_our_own_scan_and_never_shown() {
    let secret = "s3cr3t-value-9f8e7d6c5b4a";
    let text = format!("const password = \"{secret}\";\nconst token = `${{password}}`;\n");
    let dir = project(&[("a.js", &text)]);
    let job = job(dir.path(), Stack::Express).unwrap();
    let rule = json!({"rule_id": "static.secret", "secret": true});
    let found = [
        ("code/a.js", 1, "$PARAM", rule.clone()),
        ("code/a.js", 2, "$PARAM", rule),
    ];
    let found = report(&found, &["code/a.js"]);
    let scan = read(&job, &found, Some(0), Uuid::nil(), &[]).unwrap();
    assert_eq!(scan.findings.len(), 1, "{:#?}", scan.findings);
    assert_eq!(scan.findings[0].line, Some(1));
    let shown = serde_json::to_string(&scan.findings).unwrap();
    assert!(!shown.contains(secret), "{shown}");
}

#[test]
fn what_both_scans_found_is_listed_once() {
    let root = fixture("vuln-express");
    let own = run_static(&root, Uuid::nil()).unwrap();
    let other = recorded("vuln-express", Stack::Express, VULN_EXPRESS);
    let ours = own.findings.len();
    let both = merge(own, other);
    let added = both.findings.iter().filter(|f| f.tool.is_some()).count();
    let confirmed = both.findings.iter();
    let confirmed = confirmed.filter(|f| f.description.ends_with("Semgrep found it too."));
    // Every finding of Semgrep is either one of ours or a new one.
    assert_eq!(confirmed.count() + added, 10);
    assert_eq!(added, 3, "{:#?}", places(&both));
    assert_eq!(both.findings.len(), ours + added);
    let severities: Vec<_> = both.findings.iter().map(|f| f.severity).collect();
    assert!(severities.is_sorted_by(|a, b| a >= b), "{severities:?}");
}

#[test]
fn a_dangerous_call_is_dropped_where_an_input_was_traced_to_it() {
    let scan = recorded("vuln-express", Stack::Express, VULN_EXPRESS);
    let traced = scan
        .findings
        .iter()
        .find(|f| f.rule_id.ends_with("-injection"))
        .expect("an injection")
        .clone();
    let mut call = traced.clone();
    call.rule_id = "static.dangerous-call".into();
    call.tool = None;
    call.param = None;
    let mut elsewhere = call.clone();
    elsewhere.line = call.line.map(|line| line + 100);
    let own = StaticScan {
        findings: vec![call, elsewhere.clone()],
        files_read: vec!["a.js".into()],
        skipped: Vec::new(),
    };
    let other = StaticScan {
        findings: vec![traced.clone()],
        files_read: vec!["a.js".into()],
        skipped: vec![("b.js".into(), "why".into())],
    };
    let both = merge(own, other);
    let mut lines: Vec<_> = both
        .findings
        .iter()
        .map(|f| (f.rule_id.clone(), f.line))
        .collect();
    lines.sort();
    let mut wanted = vec![
        ("static.dangerous-call".to_owned(), elsewhere.line),
        (traced.rule_id.clone(), traced.line),
    ];
    wanted.sort();
    assert_eq!(lines, wanted);
    assert_eq!(both.files_read, ["a.js"]);
    assert_eq!(both.skipped.len(), 1);
}

#[test]
fn what_semgrep_said_when_it_failed_carries_no_secret() {
    let key = concat!("sk_", "live_51FixtureOnlyNotARealKey9Qx7");
    let line = format!("error near: const k = '{key}';\n");
    assert!(!last_words(&line).contains(key), "{}", last_words(&line));
    assert!(last_words(&line).contains("error near"));
    // Cut in the middle of the key: the rest of it must not be left either.
    let padded = format!("{line}{}", "x".repeat(480));
    assert!(
        !last_words(&padded).contains("9Qx7"),
        "{}",
        last_words(&padded)
    );
    assert_eq!(last_words(" \n"), "");
}
