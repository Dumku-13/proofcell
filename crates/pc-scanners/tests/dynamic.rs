//! Every dynamic detector against both fixtures.
#![allow(clippy::unwrap_used)]

mod common;

use common::{DockerTarget, config, endpoint};
use pc_core::{
    AuthzMatrix, CheckOutcome, CheckResult, Endpoint, EventKind, Finding, MemorySink, Suite,
};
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
        endpoints: std::slice::from_ref(endpoint),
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
            .next_back(),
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
    pair(["vuln-express", "fixed-express"], endpoint, expected).await
}

async fn fastapi_twins(endpoint: Endpoint, expected: &[&str]) -> (Run, Run) {
    pair(["vuln-fastapi", "fixed-fastapi"], endpoint, expected).await
}

async fn pair(
    [vuln, fixed]: [&'static str; 2],
    endpoint: Endpoint,
    expected: &[&str],
) -> (Run, Run) {
    let (vuln, fixed) = tokio::join!(run(vuln, &endpoint), run(fixed, &endpoint));
    assert_eq!(vuln.rules(), expected, "vuln: {}", vuln.describe());
    assert!(fixed.findings.is_empty(), "fixed: {}", fixed.describe());
    (vuln, fixed)
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn sql_injection() {
    // The vulnerable twin's catch block returns err.stack in the JSON body;
    // the fixed twin logs server-side and answers a generic message.
    let (vuln, _) = twins(
        endpoint("GET", "/users/search", "routes/users.js", &[], &["query:q"]),
        &["sqli.error-based", "validation.stack-trace"],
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
    // requireAuth reads the sign-in header itself, so the analyzer reports
    // it as this endpoint's only input -- matching that here is what makes
    // this test exercise the credential-header exclusion in `establish`.
    twins(
        endpoint(
            "GET",
            "/admin/stats",
            "server.js",
            &["requireAuth"],
            &["header:authorization"],
        ),
        &["authz.role-bypass"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn command_injection_marker() {
    // A null byte in `host` also crashes `exec()` synchronously on the
    // vulnerable twin (uncaught, so Express's default handler leaks a stack
    // trace); the fixed twin's regex check rejects it before that call.
    twins(
        endpoint(
            "POST",
            "/tools/ping",
            "routes/tools.js",
            &[],
            &["body:host"],
        ),
        &["cmdi.marker", "validation.stack-trace"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn path_traversal_canary_file() {
    // The vulnerable twin's error branch (`res.status(404).send(err.message)`)
    // also reflects the filename unescaped into a default text/html
    // response, and a null byte crashes `fs.readFile` synchronously there
    // (uncaught, leaking Express's default stack trace); the fixed twin
    // rejects control characters before that call and sends a fixed,
    // explicit text/plain error message.
    twins(
        endpoint(
            "GET",
            "/tools/files",
            "routes/tools.js",
            &[],
            &["query:name"],
        ),
        &["path.traversal", "validation.stack-trace", "xss.reflected"],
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

#[tokio::test]
#[ignore = "needs Docker"]
async fn ssrf_via_callback() {
    twins(
        endpoint(
            "GET",
            "/tools/fetch",
            "routes/tools.js",
            &[],
            &["query:url"],
        ),
        &["ssrf.callback"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn open_redirect_to_an_invented_host() {
    twins(
        endpoint("GET", "/tools/go", "routes/tools.js", &[], &["query:to"]),
        &["redirect.open"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn header_injection_via_cookie() {
    // A null byte in `name` also crashes the vulnerable twin's raw
    // res.append synchronously (Node rejects it as an invalid header
    // character, uncaught, so Express's default handler leaks a stack
    // trace); the fixed twin's encodeURIComponent turns it into a safe,
    // printable %00 before that call.
    twins(
        endpoint(
            "GET",
            "/users/profile",
            "routes/users.js",
            &[],
            &["query:name"],
        ),
        &["header.injection", "validation.stack-trace"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn nosql_injection_bypasses_login() {
    twins(
        endpoint(
            "POST",
            "/users/login",
            "routes/users.js",
            &[],
            &["body:name", "body:pin"],
        ),
        &["nosqli.operator"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn template_injection_computed_result() {
    twins(
        endpoint(
            "GET",
            "/tools/render",
            "routes/tools.js",
            &[],
            &["query:name"],
        ),
        &["ssti.computed"],
    )
    .await;
}

/// FastAPI refuses JSON with 422 where it expects a form, so every request has to be one.
#[tokio::test]
#[ignore = "needs Docker"]
async fn a_fastapi_form_is_sent_as_a_form() {
    let endpoint = endpoint(
        "POST",
        "/v1/notes",
        "src/notes/routes.py",
        &[],
        &["form:title", "form:body"],
    );
    let run = run("engine-fastapi-src", &endpoint).await;
    assert!(run.findings.is_empty(), "{}", run.describe());
    let sql = run.checks.iter().find(|c| c.rule_id == "sqli.error-based");
    let sql = sql.unwrap();
    assert_eq!(sql.outcome, CheckOutcome::Passed, "{}", run.describe());
    assert_eq!(sql.covered, ["body", "title"], "{}", run.describe());
}

// The same flaws as in the Express pair, in the FastAPI one.
#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_sql_injection() {
    fastapi_twins(
        endpoint(
            "GET",
            "/users/search",
            "app/routers/users.py",
            &[],
            &["query:q"],
        ),
        &["sqli.error-based", "validation.stack-trace"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_another_users_order() {
    fastapi_twins(
        endpoint(
            "GET",
            "/orders/:id",
            "app/routers/orders.py",
            &["require_auth"],
            &["path:id"],
        ),
        &["authz.idor"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_admin_route_without_a_role_check() {
    fastapi_twins(
        endpoint(
            "GET",
            "/admin/stats",
            "app/routers/admin.py",
            &["require_auth"],
            &[],
        ),
        &["authz.role-bypass"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_command_injection() {
    fastapi_twins(
        endpoint(
            "POST",
            "/tools/ping",
            "app/routers/tools.py",
            &[],
            &["body:host"],
        ),
        &["cmdi.marker"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_path_traversal() {
    fastapi_twins(
        endpoint(
            "GET",
            "/tools/files",
            "app/routers/tools.py",
            &[],
            &["query:name"],
        ),
        &["path.traversal"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_reflected_xss() {
    fastapi_twins(
        endpoint(
            "GET",
            "/users/greet",
            "app/routers/users.py",
            &[],
            &["query:name"],
        ),
        &["xss.reflected"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_canary_leak_on_debug() {
    fastapi_twins(
        endpoint("GET", "/debug", "app/main.py", &[], &[]),
        &["canary.leak"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_ssrf() {
    fastapi_twins(
        endpoint(
            "GET",
            "/tools/fetch",
            "app/routers/tools.py",
            &[],
            &["query:url"],
        ),
        &["ssrf.callback"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_open_redirect() {
    fastapi_twins(
        endpoint(
            "GET",
            "/tools/go",
            "app/routers/tools.py",
            &[],
            &["query:to"],
        ),
        &["redirect.open"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_header_injection() {
    fastapi_twins(
        endpoint(
            "GET",
            "/users/profile",
            "app/routers/users.py",
            &[],
            &["query:name"],
        ),
        &["header.injection"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_nosql_injection() {
    fastapi_twins(
        endpoint(
            "POST",
            "/users/login",
            "app/routers/users.py",
            &[],
            &["body:name", "body:pin"],
        ),
        &["nosqli.operator"],
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn fastapi_template_injection() {
    fastapi_twins(
        endpoint(
            "GET",
            "/tools/render",
            "app/routers/tools.py",
            &[],
            &["query:name"],
        ),
        &["ssti.computed"],
    )
    .await;
}
