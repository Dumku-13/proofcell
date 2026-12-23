//! The whole dynamic engine against small apps written as closures. Fast, and needs no
//! Docker: for rules about judging answers. Real behaviour is tested in `dynamic.rs`.

#![allow(
    clippy::unwrap_used,
    reason = "a helper that fails should fail its test"
)]

mod common;

use async_trait::async_trait;
use common::endpoint;
use pc_core::{
    Callback, Canary, CheckOutcome, CheckResult, Endpoint, EventKind, Finding, HttpRequest,
    HttpResponse, MemorySink, ProjectConfig, Suite, Target, TargetError,
};
use pc_scanners::{DynamicContext, run_dynamic};
use serde_json::{Value, json};

type App = fn(&HttpRequest) -> (u16, Value);

struct FakeApp(App);

#[async_trait]
impl Target for FakeApp {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TargetError> {
        let (status, body) = (self.0)(request);
        Ok(HttpResponse {
            status,
            headers: [("content-type".into(), "application/json".into())].into(),
            body: body.to_string(),
            truncated: false,
            duration_ms: 1,
        })
    }
    async fn drain_logs(&self) -> Vec<String> {
        vec![]
    }
    fn canaries(&self) -> Vec<Canary> {
        vec![]
    }
    fn callback_url(&self) -> Option<String> {
        None
    }
    async fn drain_callbacks(&self) -> Vec<Callback> {
        vec![]
    }
}

struct Run {
    checks: Vec<CheckResult>,
    findings: Vec<Finding>,
}

impl Run {
    fn check(&self, rule: &str) -> &CheckResult {
        self.checks.iter().find(|c| c.rule_id == rule).unwrap()
    }
    fn found(&self, rule: &str) -> bool {
        self.findings.iter().any(|f| f.rule_id == rule)
    }
}

async fn run(app: App, endpoints: &[Endpoint], config: Value) -> Run {
    let config: ProjectConfig = serde_json::from_value(config).unwrap();
    let sink = MemorySink::default();
    let findings = run_dynamic(DynamicContext {
        project_id: uuid::Uuid::nil(),
        session_id: uuid::Uuid::nil(),
        endpoint: &endpoints[0],
        endpoints,
        config: &config,
        suites: &Suite::ALL,
        target: &FakeApp(app),
        sink: &sink,
    })
    .await
    .unwrap();
    let checks = sink.events().into_iter();
    let checks = checks.filter(|(kind, _)| *kind == EventKind::Check);
    Run {
        checks: checks
            .map(|(_, data)| serde_json::from_value(data).unwrap())
            .collect(),
        findings,
    }
}

/// The body as Express would parse it: only with the right content type.
fn body(request: &HttpRequest) -> Value {
    let kind = request.headers.get("content-type");
    let json = kind.is_some_and(|k| k == "application/json");
    let text = request.body.as_deref().filter(|_| json);
    text.and_then(|b| serde_json::from_str(b).ok())
        .unwrap_or_default()
}

fn login() -> [Endpoint; 1] {
    let params = ["body:email", "body:password", "header:Content-Type"];
    [endpoint("POST", "/login", "server.js", &[], &params)]
}

fn login_app(request: &HttpRequest) -> (u16, Value) {
    let body = body(request);
    match (body["email"].as_str(), body["password"].as_str()) {
        (Some("ann@example.com"), Some("right")) => (200, json!({ "welcome": "ann" })),
        _ => (401, json!({ "message": "Invalid email or password." })),
    }
}

#[tokio::test]
async fn an_injectable_login_is_found_even_without_a_working_password() {
    let app = |request: &HttpRequest| match body(request)["email"].as_str() {
        Some(email) if email.matches('\'').count() % 2 == 1 => (
            500,
            json!({ "error": "SQLITE_ERROR: unrecognized token: \"'''\"" }),
        ),
        _ => login_app(request),
    };
    let run = run(app, &login(), json!({})).await;
    assert!(run.found("sqli.error-based"), "{:?}", run.checks);
}

#[tokio::test]
async fn a_login_that_works_vouches_for_refused_inputs() {
    let sample = json!({ "email": "ann@example.com", "password": "right" });
    let config = json!({ "samples": { "POST /login": { "body": sample } } });
    let known = run(login_app, &login(), config).await;
    assert_eq!(
        known.check("sqli.error-based").outcome,
        CheckOutcome::Passed
    );
    assert!(known.findings.is_empty(), "{:?}", known.findings);

    // Without one, nothing shows that the input was ever looked at.
    let unknown = run(login_app, &login(), json!({})).await;
    let check = unknown.check("sqli.error-based");
    assert_eq!(check.outcome, CheckOutcome::Inconclusive);
    let baseline = unknown.check("baseline");
    assert!(baseline.note.as_deref().unwrap().contains("`samples`"));
}

#[tokio::test]
async fn elsewhere_a_refusal_proves_nothing() {
    let app = |request: &HttpRequest| match body(request)["note"].as_str() {
        Some("fine") => (200, json!({ "saved": true })),
        _ => (401, json!({ "message": "Please log in" })),
    };
    let endpoints = [endpoint("POST", "/notes", "server.js", &[], &["body:note"])];
    let config = json!({ "samples": { "POST /notes": { "body": { "note": "fine" } } } });
    let run = run(app, &endpoints, config).await;
    assert_eq!(
        run.check("sqli.error-based").outcome,
        CheckOutcome::Inconclusive
    );
}

#[tokio::test]
async fn a_public_page_behind_session_middleware_is_not_missing_a_sign_in() {
    let app = |_: &HttpRequest| (200, json!({ "products": ["apple juice", "banana juice"] }));
    let everywhere = ["session", "security.updateAuthenticatedUsers"];
    let endpoints = [
        endpoint("GET", "/products", "server.js", &everywhere, &["query:q"]),
        endpoint("POST", "/login", "server.js", &everywhere, &[]),
    ];
    let public = run(app, &endpoints, json!({})).await;
    assert!(!public.found("auth.missing"), "{:?}", public.findings);
    assert_eq!(public.check("auth.missing").outcome, CheckOutcome::Skipped);

    // The same middleware on this endpoint alone does promise a check.
    let guarded = run(app, &endpoints[..1], json!({})).await;
    assert!(guarded.found("auth.missing"));
}

/// Tokens are `<role>.<signature>`; `check` decides whether the signature counts.
fn admin_app(request: &HttpRequest, check: bool) -> (u16, Value) {
    let token = request.headers.get("authorization");
    let Some((role, signature)) = token.and_then(|t| t.strip_prefix("Bearer ")?.split_once('.'))
    else {
        return (401, json!({ "message": "Please log in" }));
    };
    match role {
        _ if check && signature != "goodsignature" => (401, json!({ "message": "Bad token" })),
        "admin" => (200, json!({ "users": ["ann", "bob"] })),
        _ => (403, json!({ "message": "Admins only" })),
    }
}

#[tokio::test]
async fn roles_mean_nothing_where_altered_tokens_are_accepted() {
    let endpoints = [endpoint("GET", "/admin/users", "server.js", &[], &[])];
    let who = |role: &str| {
        let token = format!("Bearer {role}.goodsignature");
        json!({ "role": role, "headers": { "Authorization": token } })
    };
    let config = json!({ "identities": [who("user"), who("admin")] });

    let flawed = run(|r| admin_app(r, false), &endpoints, config.clone()).await;
    assert!(flawed.found("auth.invalid-credentials"));
    let roles = flawed.check("authz.role-bypass");
    assert_eq!(roles.outcome, CheckOutcome::Inconclusive);

    let sound = run(|r| admin_app(r, true), &endpoints, config).await;
    assert!(sound.findings.is_empty(), "{:?}", sound.findings);
    for rule in ["auth.invalid-credentials", "authz.role-bypass"] {
        assert_eq!(sound.check(rule).outcome, CheckOutcome::Passed, "{rule}");
    }
}

/// Everything except the plain anonymous request, which needs no input to mean something.
fn claimed(run: &Run) -> Vec<&str> {
    let passed = run
        .checks
        .iter()
        .filter(|c| c.outcome == CheckOutcome::Passed);
    passed
        .map(|c| c.rule_id.as_str())
        .filter(|rule| *rule != "access.probe")
        .collect()
}

#[tokio::test]
async fn an_endpoint_that_always_fails_passes_nothing_and_blames_no_input() {
    let app = |_: &HttpRequest| {
        let trace = "Error: ENOENT: no such file or directory, open 'dist/en.json'\n    at read (/app/lib/read.js:3:9)\n    at next (/app/server.js:9:1)";
        (500, json!(trace))
    };
    let endpoints = [endpoint(
        "GET",
        "/languages",
        "server.js",
        &[],
        &["query:q"],
    )];
    let run = run(app, &endpoints, json!({})).await;
    assert_eq!(claimed(&run), Vec::<&str>::new());
    let baseline = run.check("baseline").note.as_deref().unwrap();
    assert!(baseline.contains("`dist/en.json`"), "{baseline}");
    // That it shows its insides is true; that `q` causes it is not.
    let found: Vec<_> = run
        .findings
        .iter()
        .map(|f| (f.rule_id.as_str(), f.param.as_deref()))
        .collect();
    assert_eq!(found, [("validation.stack-trace", None)]);
}

#[tokio::test]
async fn an_endpoint_that_only_turned_requests_away_passes_nothing() {
    let app = |request: &HttpRequest| match request.path.contains("known") {
        true => (200, json!({ "ok": true })),
        false => (406, json!({ "message": "Unrecognized target" })),
    };
    let endpoints = [endpoint("GET", "/go", "server.js", &[], &["query:to"])];
    let refused = run(app, &endpoints, json!({})).await;
    assert_eq!(claimed(&refused), Vec::<&str>::new());
    let check = refused.check("redirect.open");
    assert!(check.note.as_deref().unwrap().contains("status 406"));

    // With a request that works, the same refusals are the app doing its job.
    let config = json!({ "samples": { "GET /go": { "query": { "to": "known" } } } });
    let accepted = run(app, &endpoints, config).await;
    assert!(claimed(&accepted).contains(&"redirect.open"));
}
