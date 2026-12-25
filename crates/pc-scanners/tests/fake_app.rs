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
use std::collections::BTreeMap;

type App = fn(&HttpRequest) -> (u16, Value);

/// Stands for a status when the app sends nothing back.
const NO_REPLY: u16 = 0;

struct FakeApp(App);

#[async_trait]
impl Target for FakeApp {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TargetError> {
        let (status, body) = (self.0)(request);
        if status == NO_REPLY {
            return Err(TargetError::Timeout);
        }
        let mut headers = BTreeMap::from([("content-type".into(), "application/json".into())]);
        if let Some(to) = body["location"].as_str() {
            headers.insert("location".into(), to.into());
        }
        Ok(HttpResponse {
            status,
            headers,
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
    // A crash says nothing about whether anyone is let in.
    let anonymous = run.check("access.probe");
    assert_eq!(anonymous.outcome, CheckOutcome::Inconclusive);
    let note = anonymous.note.as_deref().unwrap();
    assert!(note.contains("server error"), "{note}");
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

/// An app that answers its signed-in user, and gives everyone else `STATUS`.
fn signed_in_only<const STATUS: u16>(request: &HttpRequest) -> (u16, Value) {
    match request.headers.contains_key("authorization") {
        true => (200, json!({ "name": "ann" })),
        false => (STATUS, json!({ "message": "Try again later" })),
    }
}

async fn anonymous_request_against(app: App) {
    let endpoints = [endpoint("GET", "/me", "server.js", &[], &[])];
    let user = json!({ "role": "user", "headers": { "Authorization": "Bearer ann" } });
    let run = run(app, &endpoints, json!({ "identities": [user] })).await;
    assert_eq!(run.check("baseline").outcome, CheckOutcome::Passed);
    let anonymous = run.check("access.probe");
    assert_eq!(anonymous.outcome, CheckOutcome::Inconclusive);
    let note = anonymous.note.as_deref().unwrap();
    assert!(note.contains("a rate limit or no reply"), "{note}");
}

#[tokio::test]
async fn a_rate_limited_anonymous_request_passes_nothing() {
    anonymous_request_against(signed_in_only::<429>).await;
}

#[tokio::test]
async fn an_unanswered_anonymous_request_passes_nothing() {
    anonymous_request_against(signed_in_only::<NO_REPLY>).await;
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

#[tokio::test]
async fn a_refused_ordinary_request_is_tried_with_other_values() {
    // `test`, the made-up value, is refused; a path on the site is not.
    let app = |request: &HttpRequest| match request.path.contains("to=%2F") {
        true => (200, json!({ "ok": true })),
        false => (406, json!({ "message": "Unrecognized target" })),
    };
    let endpoints = [endpoint("GET", "/go", "server.js", &[], &["query:to"])];
    let run = run(app, &endpoints, json!({})).await;
    let baseline = run.check("baseline");
    assert_eq!(baseline.outcome, CheckOutcome::Passed, "{:?}", run.checks);
    let note = baseline.note.as_deref().unwrap();
    assert!(note.contains("`to` = `/`"), "{note}");
    assert!(note.contains("406"), "{note}");
    assert!(claimed(&run).contains(&"redirect.open"), "{:?}", run.checks);
}

#[tokio::test]
async fn a_value_given_for_the_same_name_elsewhere_is_tried() {
    let app = |request: &HttpRequest| match request.path.contains("owner=ann") {
        true => (200, json!({ "items": [] })),
        false => (404, json!({ "message": "No such owner" })),
    };
    let endpoints = [endpoint(
        "GET",
        "/items",
        "server.js",
        &[],
        &["query:owner"],
    )];
    let config = json!({ "samples": { "GET /other": { "query": { "owner": "ann" } } } });
    let run = run(app, &endpoints, config).await;
    let baseline = run.check("baseline");
    assert_eq!(baseline.outcome, CheckOutcome::Passed, "{:?}", run.checks);
}

/// Accepts `1` where the made-up value is something else.
fn takes_one(request: &HttpRequest) -> (u16, Value) {
    let body = body(request);
    let one = |name: &str| body[name].as_str() == Some("1");
    match one("password") || one("name") {
        true => (200, json!({ "ok": true })),
        false => (400, json!({ "message": "Refused" })),
    }
}

#[tokio::test]
async fn nothing_is_guessed_where_a_password_is_asked_for() {
    for (path, params) in [
        ("/session", ["body:name", "body:password"]),
        ("/users/login", ["body:name", "body:note"]),
    ] {
        let endpoints = [endpoint("POST", path, "server.js", &[], &params)];
        let run = run(takes_one, &endpoints, json!({})).await;
        let baseline = run.check("baseline");
        assert_eq!(baseline.outcome, CheckOutcome::Inconclusive, "{path}");
        assert!(!baseline.note.as_deref().unwrap().contains("other values"));
    }
}

#[tokio::test]
async fn a_value_the_user_gave_is_never_replaced() {
    let app = |request: &HttpRequest| match request.path.contains("q=1") {
        true => (200, json!({ "ok": true })),
        false => (400, json!({ "message": "Refused" })),
    };
    let endpoints = [endpoint("GET", "/find", "server.js", &[], &["query:q"])];
    let config = json!({ "samples": { "GET /find": { "query": { "q": "mine" } } } });
    let run = run(app, &endpoints, config).await;
    let baseline = run.check("baseline");
    assert_eq!(baseline.outcome, CheckOutcome::Inconclusive);
}

#[tokio::test]
async fn the_authorization_matrix_uses_the_value_that_got_through() {
    let app = |request: &HttpRequest| match admin_app(request, true) {
        (200, body) if request.path.contains("page=10") => (200, body),
        (200, _) => (400, json!({ "message": "Unknown page" })),
        refused => refused,
    };
    let endpoints = [endpoint(
        "GET",
        "/admin/users",
        "server.js",
        &[],
        &["query:page"],
    )];
    let who = |role: &str| {
        let token = format!("Bearer {role}.goodsignature");
        json!({ "role": role, "headers": { "Authorization": token } })
    };
    let config = json!({ "identities": [who("user"), who("admin")] });
    let run = run(app, &endpoints, config).await;
    let roles = run.check("authz.role-bypass");
    assert_eq!(roles.outcome, CheckOutcome::Passed, "{:?}", run.checks);
}

#[tokio::test]
async fn a_value_the_source_names_is_tried_first() {
    // Only the values the handler compares with get through.
    let app = |request: &HttpRequest| match request.path.contains("sort=newest")
        && request.path.contains("page=1")
    {
        true => (200, json!({ "items": [] })),
        false => (400, json!({ "message": "Refused" })),
    };
    let params = ["query:sort", "query:page"];
    let mut endpoints = [endpoint("GET", "/list", "server.js", &[], &params)];
    endpoints[0].params[0].examples = vec!["newest".into(), "oldest".into()];
    // The made-up value of `page` is already the right one, and the source says so.
    endpoints[0].params[1].examples = vec!["1".into()];
    let run = run(app, &endpoints, json!({})).await;
    let baseline = run.check("baseline");
    assert_eq!(baseline.outcome, CheckOutcome::Passed, "{:?}", run.checks);
    let note = baseline.note.as_deref().unwrap();
    assert!(note.ends_with("with `sort` = `newest`"), "{note}");
    // The made-up try, then the first set of examples.
    assert_eq!(baseline.requests, 3, "one retry and the repeat: {note}");
}

/// What a handler that writes and then redirects does, with and without a working guard.
fn redirecting_app(request: &HttpRequest, guarded: bool) -> (u16, Value) {
    let token = request.headers.get("authorization");
    match guarded && token.is_none_or(|t| t != "Bearer good.token") {
        true => (302, json!({ "location": "/signin?next=/items" })),
        false => (302, json!({ "location": "/items/17" })),
    }
}

#[tokio::test]
async fn a_redirect_like_the_signed_in_one_never_passes_an_access_check() {
    let endpoints = [endpoint(
        "POST",
        "/items",
        "server.js",
        &["requireAuth"],
        &[],
    )];
    let config = json!({
        "identities": [{ "role": "user", "headers": { "Authorization": "Bearer good.token" } }]
    });
    let rules = ["auth.missing", "auth.invalid-credentials"];

    let open = run(|r| redirecting_app(r, false), &endpoints, config.clone()).await;
    for rule in rules {
        let check = open.check(rule);
        assert_eq!(
            check.outcome,
            CheckOutcome::Inconclusive,
            "{:?}",
            open.checks
        );
    }

    let sound = run(|r| redirecting_app(r, true), &endpoints, config).await;
    assert!(sound.findings.is_empty(), "{:?}", sound.findings);
    for rule in rules {
        let check = sound.check(rule);
        assert_eq!(check.outcome, CheckOutcome::Passed, "{:?}", sound.checks);
    }
}

#[tokio::test]
async fn a_public_redirect_leaves_no_role_to_get_past() {
    let endpoints = [endpoint("GET", "/go", "server.js", &[], &["query:to"])];
    let config = json!({
        "identities": [{ "role": "user", "headers": { "Authorization": "Bearer good.token" } }],
        "access": { "GET /go": "anonymous" }
    });
    let run = run(|_| (302, json!({ "location": "/" })), &endpoints, config).await;
    let roles = run.check("authz.role-bypass");
    assert_eq!(roles.outcome, CheckOutcome::Passed, "{:?}", run.checks);
}

fn crash(error: &str) -> (u16, Value) {
    (500, json!({ "stack": error }))
}

fn search() -> [Endpoint; 1] {
    [endpoint("GET", "/search", "server.js", &[], &["query:q"])]
}

/// Whether the request's `q` was changed by a probe or left out.
fn probed(request: &HttpRequest) -> bool {
    request.path != "/search?q=test"
}

/// What an app says when it needs a host, a service, a package or a file that the sandbox
/// does not have. With them it might have answered the same input in the ordinary way.
const SANDBOX_FAILURES: [App; 5] = [
    |r| match probed(r) {
        true => crash("Error: getaddrinfo ENOTFOUND api.example.com\n    at x (/app/a.js:1:1)"),
        false => (200, json!([])),
    },
    |r| match probed(r) {
        true => crash("Error: connect ECONNREFUSED 127.0.0.1:6379\n    at x (/app/a.js:1:1)"),
        false => (200, json!([])),
    },
    |r| match probed(r) {
        true => crash("Error: Cannot find module 'sharp'\n    at x (/app/a.js:1:1)"),
        false => (200, json!([])),
    },
    |r| match probed(r) {
        true => crash(
            "Traceback (most recent call last):\n  File \"/app/a.py\", line 1, in f\nModuleNotFoundError: No module named 'magic'",
        ),
        false => (200, json!([])),
    },
    |r| match probed(r) {
        true => crash(
            "Traceback (most recent call last):\n  File \"/app/a.py\", line 1, in f\nFileNotFoundError: [Errno 2] No such file or directory: '/app/dist/en.json'",
        ),
        false => (200, json!([])),
    },
];

#[tokio::test]
async fn a_failure_of_the_sandbox_is_not_blamed_on_an_input() {
    for app in SANDBOX_FAILURES {
        let run = run(app, &search(), json!({})).await;
        let said = |rule| run.check(rule).note.clone().unwrap_or_default();
        assert!(run.findings.is_empty(), "{:?}", run.findings);
        for rule in ["validation.stack-trace", "validation.missing-field"] {
            assert_eq!(
                run.check(rule).outcome,
                CheckOutcome::Inconclusive,
                "{rule}"
            );
            assert!(said(rule).contains("sandbox"), "{}", said(rule));
        }
    }
}

/// A file or package that the input itself names is the input's doing.
#[tokio::test]
async fn a_failure_the_input_names_is_still_its_own() {
    let file: App = |r| match probed(r) {
        true => crash(
            "Error: ENOENT: no such file or directory, open 'notes/test'x'\n    at x (/app/a.js:1:1)",
        ),
        false => (200, json!([])),
    };
    let module: App = |r| match probed(r) {
        true => crash("Error: Cannot find module './plugins/test'\n    at x (/app/a.js:1:1)"),
        false => (200, json!([])),
    };
    let other: App = |r| match probed(r) {
        true => crash("TypeError: x is not a function\n    at x (/app/a.js:1:1)"),
        false => (200, json!([])),
    };
    for app in [file, module, other] {
        let run = run(app, &search(), json!({})).await;
        assert!(run.found("validation.stack-trace"), "{:?}", run.checks);
    }
}
