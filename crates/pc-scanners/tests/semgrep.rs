//! Real Semgrep over the sample apps, without a network and locked down like a tool run of
//! the sandbox. Needs Docker and the pinned image:
//! `cargo test -p pc-scanners --test semgrep -- --ignored`
//!
//! With `SEMGREP_RECORD=<folder>` each report is also written there; the fast tests read
//! the copies in `tests/data/semgrep`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use pc_core::Stack;
use pc_scanners::{StaticScan, merge, run_static, semgrep};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

/// What a source scan can see of the flaws planted in the sample apps. Who may read an order
/// or the admin data is not written in any one place.
const PLANTED: [&str; 10] = [
    "static.command-injection",
    "static.env-exposed",
    "static.header-injection",
    "static.nosqli",
    "static.open-redirect",
    "static.path-traversal",
    "static.sqli",
    "static.ssrf",
    "static.template-injection",
    "static.xss",
];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn scan(name: &str, stack: Stack) -> StaticScan {
    let root = fixture(name);
    let job = semgrep::job(&root, stack).unwrap();
    let work = tempfile::tempdir().unwrap();
    for (path, bytes) in &job.files {
        let path = work.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let mut docker = Command::new("docker");
    docker.args(["run", "--rm", "--network", "none", "--read-only"]);
    docker.args(["--user", "65534:65534", "--cap-drop", "ALL"]);
    docker.args(["--security-opt", "no-new-privileges", "--pids-limit", "256"]);
    docker.args(["--cpus", "2", "--tmpfs", "/tmp:rw,noexec,nosuid,size=64m"]);
    let memory = job.memory_bytes.to_string();
    docker.args(["--memory", &memory, "--memory-swap", &memory]);
    docker.args(["--label", "proofcell-scanners-test=1", "-e", "HOME=/tmp"]);
    for (name, value) in &job.env {
        docker.args(["-e", &format!("{name}={value}")]);
    }
    docker.args(["-v", &format!("{}:/work:ro", work.path().display())]);
    docker.args(["-w", "/work", semgrep::IMAGE]);
    docker.args(&job.command);
    let output = docker.output().expect("docker is on the PATH");
    if let Some(folder) = std::env::var_os("SEMGREP_RECORD") {
        std::fs::write(
            Path::new(&folder).join(format!("{name}.json")),
            &output.stdout,
        )
        .unwrap();
    }
    let endpoints = pc_analyzer::list_endpoints(&root).unwrap_or_default();
    let code = output.status.code().map(i64::from);
    semgrep::read(&job, &output.stdout, code, Uuid::nil(), &endpoints)
        .unwrap_or_else(|e| panic!("{name}: {e:#}\n{}", String::from_utf8_lossy(&output.stderr)))
}

/// Rule and file of every finding.
fn found(scan: &StaticScan) -> BTreeSet<(&str, &str)> {
    let of = scan.findings.iter();
    of.map(|f| (f.rule_id.as_str(), f.file.as_deref().unwrap_or_default()))
        .collect()
}

fn rules(scan: &StaticScan) -> Vec<&str> {
    let rules: BTreeSet<&str> = scan.findings.iter().map(|f| f.rule_id.as_str()).collect();
    rules.into_iter().collect()
}

#[test]
#[ignore = "needs Docker and the Semgrep image"]
fn both_vulnerable_apps_show_every_flaw_a_source_scan_can_see() {
    for (name, stack) in [
        ("vuln-express", Stack::Express),
        ("vuln-fastapi", Stack::Fastapi),
    ] {
        let scan = scan(name, stack);
        assert_eq!(rules(&scan), PLANTED, "{name}: {:#?}", found(&scan));
        // Each flaw is planted once.
        assert_eq!(scan.findings.len(), PLANTED.len(), "{name}");
        assert!(scan.skipped.is_empty(), "{name}: {:?}", scan.skipped);
    }
}

#[test]
#[ignore = "needs Docker and the Semgrep image"]
fn the_fixed_apps_are_quiet() {
    for (name, stack) in [
        ("fixed-express", Stack::Express),
        ("fixed-fastapi", Stack::Fastapi),
    ] {
        let scan = scan(name, stack);
        assert_eq!(found(&scan), BTreeSet::new(), "{name}");
        assert!(scan.skipped.is_empty(), "{name}: {:?}", scan.skipped);
        assert!(!scan.files_read.is_empty(), "{name}");
    }
}

#[test]
#[ignore = "needs Docker and the Semgrep image"]
fn the_express_pair_joins_with_our_own_scan() {
    let own = run_static(&fixture("vuln-express"), Uuid::nil()).unwrap();
    let ours = own.findings.len();
    let both = merge(own, scan("vuln-express", Stack::Express));
    // New from Semgrep: the store query, the own renderer and the environment in `/debug`.
    let added: Vec<_> = both
        .findings
        .iter()
        .filter(|f| f.tool.is_some())
        .map(|f| f.rule_id.as_str())
        .collect();
    assert_eq!(
        added,
        [
            "static.template-injection",
            "static.nosqli",
            "static.env-exposed"
        ],
        "{added:?}"
    );
    assert_eq!(both.findings.len(), ours + added.len());
    let confirmed = both.findings.iter();
    let confirmed = confirmed.filter(|f| f.description.ends_with("Semgrep found it too."));
    assert_eq!(confirmed.count(), 7);
    // Each new one is in a handler and names its endpoint.
    for finding in both.findings.iter().filter(|f| f.tool.is_some()) {
        assert!(finding.endpoint_id.is_some(), "{finding:#?}");
    }
}

/// The other sample apps: each finding Semgrep reports is one that is really there, down to
/// its line, so that the safe twin of a flawed route in the same file stays quiet. What each
/// app plants is told in its README.
#[test]
#[ignore = "needs Docker and the Semgrep image"]
fn the_other_sample_apps_give_nothing_false() {
    let mut wrong = Vec::new();
    for (name, real) in TRY {
        let stack = match name.starts_with("try-fastapi") {
            true => Stack::Fastapi,
            false => Stack::Express,
        };
        let scan = scan(name, stack);
        assert!(scan.skipped.is_empty(), "{name}: {:?}", scan.skipped);
        let found: BTreeSet<(&str, &str, u32)> = scan
            .findings
            .iter()
            .map(|f| {
                let file = f.file.as_deref().unwrap_or_default();
                (f.rule_id.as_str(), file, f.line.unwrap_or_default())
            })
            .collect();
        let real: BTreeSet<_> = real.iter().copied().collect();
        for (rule, file, line) in found.difference(&real) {
            wrong.push(format!("{name}: {rule} at {file}:{line}"));
        }
        for (rule, file, line) in real.difference(&found) {
            wrong.push(format!("{name}: {rule} at {file}:{line} is gone"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

type Real = &'static [(&'static str, &'static str, u32)];

/// Judged by hand against the source of each app.
const TRY: &[(&str, Real)] = &[
    ("try-crash", &[]),
    ("try-ejs", &[]),
    ("try-env", &[("static.env-exposed", "server.js", 13)]),
    ("try-esm", &[("static.command-injection", "server.js", 9)]),
    (
        "try-jwt",
        &[
            // The demo passwords and the signing secret are written in the source.
            ("static.secret.assignment", "server.js", 15),
            ("static.jwt-literal-secret", "server.js", 25),
            ("static.jwt-not-verified", "server.js", 43),
        ],
    ),
    ("try-fastapi-mongo", &[("static.nosqli", "main.py", 19)]),
    ("try-fastapi-mysql", &[("static.sqli", "main.py", 20)]),
    ("try-mongo", &[("static.nosqli", "server.js", 35)]),
    (
        "try-redirect",
        &[
            ("static.open-redirect", "server.js", 6),
            ("static.open-redirect", "server.js", 19),
        ],
    ),
    ("try-routers", &[]),
    ("try-slow-start", &[]),
    ("try-sqlite", &[]),
    ("try-ssrf", &[("static.ssrf", "server.js", 9)]),
    ("try-ts", &[]),
    ("try-upload", &[("static.path-traversal", "server.js", 59)]),
    (
        "try-values",
        &[
            ("static.open-redirect", "server.js", 12),
            ("static.xss", "server.js", 26),
        ],
    ),
];
