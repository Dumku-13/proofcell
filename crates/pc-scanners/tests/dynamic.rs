//! Every dynamic detector against both fixtures.

mod common;

use common::{DockerTarget, config, endpoint};
use pc_core::{AuthzMatrix, CheckResult, Endpoint, EventKind, Finding, MemorySink, Suite};
use pc_scanners::{DynamicContext, run_dynamic};

struct Run {
    findings: Vec<Finding>,
    checks: Vec<CheckResult>,
    matrix: Option<AuthzMatrix>,
    requests: usize,
}

impl Run {
    fn rules(&self) -> Vec<&str> {
        let mut rules: Vec<&str> = self.findings.iter().map(|f| f.rule_id.as_str()).collect();
        rules.sort_unstable();
        rules
    }

    fn describe(&self) -> String {
        let checks: Vec<String> = self
            .checks
            .iter()
            .map(|c| {
                format!(
                    "{} {:?} ({}) {:?}",
                    c.rule_id, c.outcome, c.requests, c.note
                )
            })
            .collect();
        let findings: Vec<String> = self
            .findings
            .iter()
            .map(|f| {
                format!(
                    "{} {:?} {:?} {:?}",
                    f.rule_id, f.param, f.title, f.evidence.note
                )
            })
            .collect();
        format!(
            "checks:\n{}\nfindings:\n{}",
            checks.join("\n"),
            findings.join("\n")
        )
    }
}

async fn run(fixture: &'static str, endpoint: &Endpoint) -> Run {
    let config = config(fixture);
    let target = DockerTarget::start(fixture, &config).await;
    let sink = MemorySink::default();
    let findings = run_dynamic(DynamicContext {
        project_id: uuid::Uuid::new_v4(),
        session_id: uuid::Uuid::new_v4(),
        endpoint,
        config: &config,
        suites: &Suite::ALL,
        target: &target,
        sink: &sink,
    })
    .await
    .unwrap();
    let events = sink.events();
    let of = |kind: EventKind| {
        events
            .iter()
            .filter(move |(k, _)| *k == kind)
            .map(|(_, data)| data.clone())
    };
    let run = Run {
        findings,
        checks: of(EventKind::Check)
            .map(|d| serde_json::from_value(d).unwrap())
            .collect(),
        matrix: of(EventKind::Matrix)
            .map(|d| serde_json::from_value(d).unwrap())
            .last(),
        requests: of(EventKind::Request).count(),
    };
    println!(
        "== {fixture} {} ({} requests)\n{}",
        endpoint.id,
        run.requests,
        run.describe()
    );
    run
}

/// The vulnerable twin reports exactly `expected`; the fixed one nothing.
async fn twins(endpoint: Endpoint, expected: &[&str]) -> (Run, Run) {
    let (vuln, fixed) = tokio::join!(
        run("vuln-express", &endpoint),
        run("fixed-express", &endpoint)
    );
    assert_eq!(vuln.rules(), expected, "vuln: {}", vuln.describe());
    assert!(fixed.findings.is_empty(), "fixed: {}", fixed.describe());
    (vuln, fixed)
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn sql_injection() {
    let (vuln, _) = twins(
        endpoint("GET", "/users/search", "routes/users.js", &[], &["query:q"]),
        &["sqli.error-based"],
    )
    .await;
    let note = vuln.findings[0]
        .evidence
        .note
        .as_deref()
        .unwrap_or_default();
    assert!(
        note.contains("sqli.boolean"),
        "both proofs on one finding: {note}"
    );
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn another_users_order() {
    let (vuln, fixed) = twins(
        endpoint(
            "GET",
            "/orders/:id",
            "server.js",
            &["requireAuth"],
            &["path:id"],
        ),
        &["authz.idor"],
    )
    .await;
    assert!(vuln.matrix.unwrap().cells.iter().any(|c| c.violation));
    assert!(fixed.matrix.unwrap().cells.iter().all(|c| !c.violation));
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn admin_route_without_a_role_check() {
    twins(
        endpoint("GET", "/admin/stats", "server.js", &["requireAuth"], &[]),
        &["authz.role-bypass"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn command_injection_marker() {
    twins(
        endpoint(
            "POST",
            "/tools/ping",
            "routes/tools.js",
            &[],
            &["body:host"],
        ),
        &["cmdi.marker"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn path_traversal_canary_file() {
    // The vulnerable twin's error branch (`res.status(404).send(err.message)`)
    // also reflects the filename unescaped into a default text/html
    // response, so this endpoint genuinely has both flaws; the fixed twin's
    // error branch is a fixed message with an explicit text/plain type.
    twins(
        endpoint(
            "GET",
            "/tools/files",
            "routes/tools.js",
            &[],
            &["query:name"],
        ),
        &["path.traversal", "xss.reflected"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn reflected_xss_marker() {
    twins(
        endpoint(
            "GET",
            "/users/greet",
            "routes/users.js",
            &[],
            &["query:name"],
        ),
        &["xss.reflected"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn canary_leak_on_debug_endpoint() {
    // /debug on the vulnerable twin dumps process.env, which includes the
    // planted SERVICE_TOKEN canary; the fixed twin never echoes it back.
    twins(
        endpoint("GET", "/debug", "server.js", &[], &[]),
        &["canary.leak"],
    )
    .await;
}
