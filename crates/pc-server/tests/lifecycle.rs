//! The server with a fake engine: every way a run can end must clean up and tell the truth.

#![allow(clippy::unwrap_used)]

use anyhow::{Result, bail};
use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use pc_core::*;
use pc_server::engine::{DynamicRun, Engine, SandboxRequest, ToolRun};
use pc_server::state::{AppState, Shared};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;
use uuid::Uuid;

#[derive(Default)]
struct Fake {
    /// Endpoints are read from this file name, so `sync` has something to pick up.
    no_docker: AtomicBool,
    hang: AtomicBool,
    panic: AtomicBool,
    destroy_fails: AtomicBool,
    clean: AtomicBool,
    replay_panics: AtomicBool,
    build_fails: AtomicBool,
    app_crashes: AtomicBool,
    unreadable_file: AtomicBool,
    /// The app has a file for `/x` and one that only another route uses, both flawed.
    two_files: AtomicBool,
    unsure_file: AtomicBool,
    no_semgrep: AtomicBool,
    /// Semgrep finds a flaw in the file for `/x`.
    semgrep_finds: AtomicBool,
    semgrep_fails: AtomicBool,
    semgrep_runs: AtomicUsize,
    /// The download waits for this, or for ever.
    may_install: tokio::sync::Notify,
    install_fails: AtomicBool,
    started: Mutex<Vec<String>>,
    destroyed: Mutex<Vec<String>>,
    sweeps: AtomicUsize,
    traces: AtomicUsize,
}

struct FakeTarget(Guard, String);

#[async_trait]
impl Target for FakeTarget {
    async fn send(&self, r: &HttpRequest) -> Result<HttpResponse, TargetError> {
        self.0.check(&self.1, &format!("{} {}", r.method, r.path))?;
        Ok(HttpResponse {
            status: 200,
            body: "<script>alert(1)</script>".into(),
            ..Default::default()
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

fn finding(run: &DynamicRun<'_>, request: HttpRequest, response: HttpResponse) -> Finding {
    Finding {
        id: Uuid::new_v4(),
        project_id: run.project_id,
        session_id: Some(run.session_id),
        source: FindingSource::Dynamic,
        tool: None,
        rule_id: "sqli.error-based".into(),
        title: "SQL injection".into(),
        severity: Severity::Critical,
        confidence: Confidence::High,
        cwe: "CWE-89".into(),
        file: None,
        line: None,
        endpoint_id: Some(run.endpoint.id.clone()),
        param: Some("q".into()),
        fingerprint: "sqli-q".into(),
        description: "d".into(),
        evidence: Evidence {
            request: Some(request),
            response: Some(response),
            ..Default::default()
        },
        recommendation: "r".into(),
    }
}

#[async_trait]
impl Engine for Fake {
    fn endpoints(&self, root: &Path) -> Result<Vec<Endpoint>> {
        let text = std::fs::read_to_string(root.join("routes.txt"))?;
        // As the real one does.
        if let Ok(settings) = std::fs::read_to_string(root.join("proofcell.json")) {
            serde_json::from_str::<ProjectConfig>(&settings)?;
        }
        Ok(text
            .lines()
            .map(|path| Endpoint {
                id: format!("GET {path}"),
                method: "GET".into(),
                path: path.into(),
                file: "server.js".into(),
                line: 1,
                handler: None,
                handler_file: None,
                handler_line: None,
                middlewares: vec![],
                params: vec![],
            })
            .collect())
    }
    fn trace(&self, _: &Path, _: &Endpoint) -> Result<DependencyGraph> {
        self.traces.fetch_add(1, SeqCst);
        let mut graph = DependencyGraph::default();
        if self.two_files.load(SeqCst) {
            graph.nodes = [("own.js", true), ("other.js", false)]
                .map(|(file, used)| GraphNode {
                    id: format!("file:{file}"),
                    kind: NodeKind::File,
                    label: file.into(),
                    status: NodeStatus::Real,
                    file: Some(file.into()),
                    note: None,
                    used_by_endpoint: Some(used),
                    use_uncertain: used && self.unsure_file.load(SeqCst),
                })
                .into();
        }
        Ok(graph)
    }
    fn config(&self, _: &Path) -> Result<ProjectConfig> {
        Ok(ProjectConfig::default())
    }
    fn plan(&self, _: &Path, _: &Endpoint) -> Result<BuildPlan> {
        Ok(BuildPlan::default())
    }
    fn scan(&self, _: &Path, project_id: Uuid) -> Result<pc_scanners::StaticScan> {
        let files: &[&str] = if self.two_files.load(SeqCst) {
            &["own.js", "other.js"]
        } else {
            &[]
        };
        let flaw = |file: &&str| Finding {
            id: Uuid::new_v4(),
            project_id,
            session_id: None,
            source: FindingSource::Static,
            tool: None,
            rule_id: "static.sqli".into(),
            title: "SQL injection".into(),
            severity: Severity::Critical,
            confidence: Confidence::High,
            cwe: "CWE-89".into(),
            file: Some((*file).into()),
            line: Some(1),
            endpoint_id: None,
            param: None,
            fingerprint: format!("sqli-{file}"),
            description: "d".into(),
            evidence: Evidence::default(),
            recommendation: "r".into(),
        };
        Ok(pc_scanners::StaticScan {
            findings: files.iter().map(flaw).collect(),
            files_read: files.iter().map(|f| (*f).to_owned()).collect(),
            skipped: if self.unreadable_file.load(SeqCst) {
                vec![("big.js".into(), "too deep".into())]
            } else {
                vec![]
            },
        })
    }
    fn reproduces(&self, _: &Finding, _: &HttpResponse) -> Option<bool> {
        assert!(!self.replay_panics.load(SeqCst), "replay bug");
        Some(true)
    }
    async fn semgrep_ready(&self) -> Result<bool> {
        if self.no_docker.load(SeqCst) {
            bail!("no answer");
        }
        Ok(!self.no_semgrep.load(SeqCst))
    }
    async fn install_semgrep(&self, _: Guard) -> Result<()> {
        self.may_install.notified().await;
        if self.install_fails.load(SeqCst) {
            bail!("no space left");
        }
        self.no_semgrep.store(false, SeqCst);
        Ok(())
    }
    async fn semgrep(
        &self,
        run: ToolRun,
        guard: Guard,
        _: Arc<dyn EventSink>,
    ) -> Result<pc_scanners::StaticScan> {
        guard.open(&run.id)?;
        self.started.lock().unwrap().push(run.id);
        self.semgrep_runs.fetch_add(1, SeqCst);
        if self.hang.load(SeqCst) {
            std::future::pending::<()>().await;
        }
        if self.semgrep_fails.load(SeqCst) {
            bail!("out of memory");
        }
        let mut scan = pc_scanners::StaticScan {
            findings: vec![],
            files_read: vec!["own.js".into()],
            skipped: vec![],
        };
        if self.semgrep_finds.load(SeqCst) {
            let two_files = self.two_files.swap(true, SeqCst);
            let mut found = self.scan(&run.root, run.project_id)?.findings.remove(0);
            self.two_files.store(two_files, SeqCst);
            found.tool = Some("semgrep".into());
            found.rule_id = "static.semgrep-only".into();
            found.fingerprint = "semgrep-own.js".into();
            scan.findings.push(found);
        }
        Ok(scan)
    }
    async fn docker_version(&self) -> Option<String> {
        (!self.no_docker.load(SeqCst)).then(|| "fake".into())
    }
    async fn start(
        &self,
        r: SandboxRequest,
        guard: Guard,
        sink: Arc<dyn EventSink>,
    ) -> Result<Box<dyn Target>> {
        guard.open(&r.id)?;
        self.started.lock().unwrap().push(r.id.clone());
        if self.build_fails.load(SeqCst) {
            bail!("npm said no");
        }
        let info = json!({
            "id": r.id, "state": "starting", "image": "i", "network": "n", "internet_access": false,
            "user": "node", "memory_limit_bytes": 1, "cpu_limit": 1.0, "pids_limit": 1,
            "read_only_root": true, "containers": [], "files_included": 1, "files_excluded": 0,
            "stubbed": [],
        });
        sink.emit(EventKind::Sandbox, info);
        if self.app_crashes.load(SeqCst) {
            bail!("app stopped while starting");
        }
        Ok(Box::new(FakeTarget(guard, r.id)))
    }
    async fn destroy(&self, id: &str) -> Result<()> {
        self.destroyed.lock().unwrap().push(id.into());
        if self.destroy_fails.load(SeqCst) {
            bail!("docker said no");
        }
        Ok(())
    }
    async fn cleanup_orphans(&self) -> Result<usize> {
        self.sweeps.fetch_add(1, SeqCst);
        Ok(0)
    }
    async fn remove_images(&self, _: Uuid) -> Result<usize> {
        Ok(0)
    }
    async fn test(&self, run: DynamicRun<'_>) -> Result<()> {
        let request = HttpRequest {
            method: "GET".into(),
            path: "/x".into(),
            ..Default::default()
        };
        run.sink
            .emit(EventKind::Request, json!({ "n": 1, "request": request }));
        let response = run.target.send(&request).await?;
        let clean = self.clean.load(SeqCst);
        if !clean {
            let f = finding(&run, request, response);
            run.sink.emit(EventKind::Finding, serde_json::to_value(f)?);
        }
        assert!(!self.panic.load(SeqCst), "scanner bug");
        if self.hang.load(SeqCst) {
            std::future::pending::<()>().await;
        }
        let mut check = CheckResult {
            rule_id: "sqli".into(),
            title: "SQL injection".into(),
            suite: Suite::Injection,
            outcome: if clean {
                CheckOutcome::Passed
            } else {
                CheckOutcome::Failed
            },
            requests: 1,
            note: None,
            covered: vec!["q".into()],
        };
        run.sink
            .emit(EventKind::Check, serde_json::to_value(&check)?);
        check.rule_id = "baseline".into();
        check.outcome = CheckOutcome::Passed;
        run.sink
            .emit(EventKind::Check, serde_json::to_value(check)?);
        Ok(())
    }
}

struct App {
    dir: tempfile::TempDir,
    fake: Arc<Fake>,
    state: Shared,
    router: Router,
}

impl App {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        for (name, text) in [
            ("package.json", "{}"),
            ("routes.txt", "/x"),
            (".env", "SECRET=1"),
        ] {
            std::fs::write(src.join(name), text).unwrap();
        }
        let fake = Arc::new(Fake::default());
        let state = AppState::new(dir.path().join("data"), 7878, fake.clone())
            .await
            .unwrap();
        let router = pc_server::api::router(state.clone(), None);
        Self {
            dir,
            fake,
            state,
            router,
        }
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, String) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "127.0.0.1:7878")
            .header("authorization", format!("Bearer {}", self.state.token));
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
        let response = self
            .router
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    async fn json(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, text) = self.call(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {text}");
        serde_json::from_str(&text).unwrap()
    }

    async fn import(&self) -> String {
        let path = self.dir.path().join("src");
        let p = self
            .json("POST", "/api/projects", Some(json!({ "path": path })))
            .await;
        p["id"].as_str().unwrap().to_owned()
    }

    async fn run(&self, project: &str) -> String {
        self.run_suites(project, &["injection"]).await
    }

    async fn run_suites(&self, project: &str, suites: &[&str]) -> String {
        let body = json!({ "project_id": project, "endpoint_id": "GET /x", "suites": suites });
        let s = self.json("POST", "/api/sessions", Some(body)).await;
        s["id"].as_str().unwrap().to_owned()
    }

    /// Every status the run went through, in order.
    async fn statuses(&self, session: &str) -> String {
        let path = format!("/api/sessions/{session}/events");
        let events = self.json("GET", &path, None).await;
        let status = |e: &Value| Some(e["data"]["status"].as_str()?.to_owned());
        let of_status = events.as_array().unwrap().iter();
        let of_status = of_status.filter(|e| e["kind"] == "status");
        of_status.filter_map(status).collect::<Vec<_>>().join(",")
    }

    async fn finish(&self, session: &str) -> Value {
        for _ in 0..200 {
            let s = self
                .json("GET", &format!("/api/sessions/{session}"), None)
                .await;
            if ["completed", "failed", "cancelled"].contains(&s["status"].as_str().unwrap())
                && !self.state.has_runs()
            {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the run never ended");
    }

    async fn semgrep_started(&self, times: usize) {
        for _ in 0..200 {
            if self.fake.semgrep_runs.load(SeqCst) == times {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("Semgrep never started");
    }

    async fn wait_for(&self, session: &str, status: &str) {
        for _ in 0..200 {
            let s = self
                .json("GET", &format!("/api/sessions/{session}"), None)
                .await;
            if s["status"] == status {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("never reached {status}");
    }

    fn assert_cleaned(&self) {
        let started = self.fake.started.lock().unwrap().clone();
        let destroyed = self.fake.destroyed.lock().unwrap().clone();
        for id in started {
            assert!(destroyed.contains(&id), "sandbox {id} was left running");
            assert!(
                self.state.guard.check(&id, "send").is_err(),
                "{id} is still in scope"
            );
        }
    }
}

#[tokio::test]
async fn a_run_completes_streams_and_reports() {
    let app = App::new().await;
    let project = app.import().await;
    let id = app.run(&project).await;
    // Reading the stream to its end also proves that it ends.
    let (_, stream) = app
        .call("GET", &format!("/api/sessions/{id}/stream"), None)
        .await;
    let events: Vec<Value> = stream
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let seqs: Vec<u64> = events.iter().map(|e| e["seq"].as_u64().unwrap()).collect();
    assert_eq!(
        seqs,
        (1..=seqs.len() as u64).collect::<Vec<_>>(),
        "no gaps, no repeats"
    );
    let last = events.last().unwrap();
    assert_eq!(
        (last["kind"].as_str(), last["data"]["status"].as_str()),
        (Some("status"), Some("completed"))
    );

    let session = app.finish(&id).await;
    assert_eq!(session["status"], "completed");
    assert_eq!(session["counts"]["critical"], 1);
    app.assert_cleaned();

    let result = app
        .json("GET", &format!("/api/sessions/{id}/result"), None)
        .await;
    assert_eq!(result["endpoint"]["path"], "/x");
    assert_eq!(result["request_count"], 1);
    assert_eq!(result["findings"].as_array().unwrap().len(), 1);

    let (_, html) = app
        .call(
            "GET",
            &format!("/api/sessions/{id}/report?format=html"),
            None,
        )
        .await;
    assert!(html.contains("&lt;script&gt;alert(1)") && !html.contains("<script"));
    let (_, md) = app
        .call("GET", &format!("/api/sessions/{id}/report?format=md"), None)
        .await;
    assert!(md.contains("### 1. Critical: SQL injection"));

    let f = result["findings"][0]["id"].as_str().unwrap();
    let replay = app
        .json("POST", &format!("/api/findings/{f}/replay"), None)
        .await;
    assert_eq!(replay["reproduced"], true);
    assert_eq!(app.fake.started.lock().unwrap().len(), 2);
    app.assert_cleaned();
}

#[tokio::test]
async fn cancel_cleans_up_and_keeps_findings() {
    let app = App::new().await;
    app.fake.hang.store(true, SeqCst);
    let project = app.import().await;
    let id = app.run(&project).await;
    app.wait_for(&id, "testing").await;
    let (status, _) = app
        .call("DELETE", &format!("/api/projects/{project}"), None)
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "a project in use cannot be deleted"
    );
    app.json("POST", &format!("/api/sessions/{id}/cancel"), None)
        .await;
    let session = app.finish(&id).await;
    assert_eq!(session["status"], "cancelled");
    app.assert_cleaned();
    let (status, _) = app
        .call("POST", &format!("/api/sessions/{id}/cancel"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn kill_switch_stops_runs_blocks_new_ones_and_survives_restart() {
    let app = App::new().await;
    app.fake.hang.store(true, SeqCst);
    let project = app.import().await;
    let (running, queued) = (app.run(&project).await, app.run(&project).await);
    app.wait_for(&running, "testing").await;
    app.json("POST", "/api/kill", Some(json!({ "engaged": true })))
        .await;
    for id in [&running, &queued] {
        let s = app.finish(id).await;
        assert_eq!(s["status"], "cancelled");
        assert_eq!(s["error"], "Stopped by the kill switch");
    }
    assert_eq!(app.fake.sweeps.load(SeqCst), 1);
    app.assert_cleaned();

    let body = json!({ "project_id": project, "endpoint_id": "GET /x", "suites": ["injection"] });
    let (status, _) = app.call("POST", "/api/sessions", Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let again = AppState::new(app.dir.path().join("data"), 7878, app.fake.clone())
        .await
        .unwrap();
    assert!(again.guard.is_killed(), "still engaged after a restart");

    let audit = app.json("GET", "/api/audit", None).await;
    for action in ["kill_switch.engage", "sandbox.create"] {
        assert!(
            audit
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["action"] == action),
            "{action}"
        );
    }
    assert!(
        audit
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["action"] == "sandbox.create")
    );
}

#[tokio::test]
async fn a_crashing_scanner_fails_the_run_and_still_cleans_up() {
    let app = App::new().await;
    app.fake.panic.store(true, SeqCst);
    let project = app.import().await;
    let id = app.run(&project).await;
    let session = app.finish(&id).await;
    assert_eq!(session["status"], "failed");
    assert_eq!(
        session["counts"]["critical"], 1,
        "what was proven before the crash stays"
    );
    app.assert_cleaned();
}

#[tokio::test]
async fn a_failed_start_is_told_apart_from_a_failed_build() {
    let app = App::new().await;
    let project = app.import().await;
    for (build, crash, reached) in [
        (true, false, "analyzing,building,cleaning,failed"),
        (false, true, "analyzing,building,running,cleaning,failed"),
        (
            false,
            false,
            "analyzing,building,running,testing,cleaning,completed",
        ),
    ] {
        app.fake.build_fails.store(build, SeqCst);
        app.fake.app_crashes.store(crash, SeqCst);
        let id = app.run(&project).await;
        app.finish(&id).await;
        assert_eq!(app.statuses(&id).await, format!("queued,{reached}"));
    }
}

#[tokio::test]
async fn failures_are_never_reported_as_success() {
    let app = App::new().await;
    let project = app.import().await;
    app.fake.no_docker.store(true, SeqCst);
    let id = app.run(&project).await;
    let session = app.finish(&id).await;
    assert_eq!(session["status"], "failed");
    assert!(
        session["error"]
            .as_str()
            .unwrap()
            .contains("Docker is not running")
    );

    app.fake.no_docker.store(false, SeqCst);
    app.fake.destroy_fails.store(true, SeqCst);
    let id = app.run(&project).await;
    let session = app.finish(&id).await;
    assert_eq!(session["status"], "failed");
    assert!(session["error"].is_string());
    assert!(
        session["warnings"][0]
            .as_str()
            .unwrap()
            .contains("could not be removed")
    );
}

#[tokio::test]
async fn sync_picks_up_a_fix_and_diff_proves_it() {
    let app = App::new().await;
    let project = app.import().await;
    let before = app.run(&project).await;
    app.finish(&before).await;
    let old_copy = app
        .json("GET", &format!("/api/projects/{project}"), None)
        .await;

    std::fs::write(app.dir.path().join("src/routes.txt"), "/x\n/y").unwrap();
    let synced = app
        .json("POST", &format!("/api/projects/{project}/sync"), None)
        .await;
    assert_eq!(synced["endpoint_count"], 2);
    assert!(!Path::new(old_copy["workspace_path"].as_str().unwrap()).exists());
    assert!(synced["notes"][0].as_str().unwrap().contains(".env"));

    app.fake.clean.store(true, SeqCst);
    let after = app.run(&project).await;
    app.finish(&after).await;
    let diff = app
        .json("GET", &format!("/api/sessions/{after}/diff"), None)
        .await;
    assert_eq!(diff["fixed"].as_array().unwrap().len(), 1);
    assert_eq!(diff["unverified"].as_array().unwrap().len(), 0);
    assert_eq!(
        app.json("GET", "/api/stats", None).await["findings"]["critical"],
        0
    );
}

#[tokio::test]
async fn other_sites_and_other_files_stay_out() {
    let app = App::new().await;
    let project = app.import().await;
    for (name, value) in [
        ("host", "evil.test"),
        ("origin", "https://evil.test"),
        ("sec-fetch-site", "cross-site"),
    ] {
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/kill")
            .header("authorization", format!("Bearer {}", app.state.token));
        if name != "host" {
            request = request.header("host", "127.0.0.1:7878");
        }
        let request = request
            .header(name, value)
            .header("content-type", "application/json")
            .body(Body::from(r#"{"engaged":true}"#))
            .unwrap();
        let response = app.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{name}: {value}");
    }
    assert!(!app.state.guard.is_killed());
    for path in [
        "../../proofcell.db",
        "/etc/passwd",
        "C:/Windows/win.ini",
        "..%5C..%5Cproofcell.db",
        "",
    ] {
        let (status, _) = app
            .call(
                "GET",
                &format!("/api/projects/{project}/file?path={path}"),
                None,
            )
            .await;
        assert!(status.is_client_error(), "{path} gave {status}");
    }
    let ok = app
        .json(
            "GET",
            &format!("/api/projects/{project}/file?path=routes.txt"),
            None,
        )
        .await;
    assert_eq!(ok["content"], "/x");
}

#[tokio::test]
async fn the_api_needs_the_token_and_the_start_link_sets_a_cookie() {
    let app = App::new().await;
    let get = |host: &str, uri: String, cookie: Option<String>| {
        let mut r = Request::builder()
            .uri(uri)
            .header("host", format!("{host}:7878"));
        if let Some(c) = cookie {
            r = r.header("cookie", c);
        }
        app.router.clone().oneshot(r.body(Body::empty()).unwrap())
    };
    let own = "proofcell.localhost";
    let api = "/api/projects".to_owned();
    let token = &app.state.token;
    // Neither a guess, nor the token as a cookie, nor the token in an API address will do.
    for (uri, cookie) in [
        (api.clone(), None),
        (api.clone(), Some("proofcell=nope".to_owned())),
        (api.clone(), Some(format!("proofcell={token}"))),
        (format!("{api}?token={token}"), None),
    ] {
        let response = get(own, uri, cookie).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    let response = get("127.0.0.1", format!("/?token={token}"), None)
        .await
        .unwrap();
    assert!(
        !response.headers().contains_key("set-cookie"),
        "other local apps would see it"
    );
    let to = response.headers()["location"].to_str().unwrap();
    assert!(to.starts_with("http://proofcell.localhost:7878/"));

    let response = get(own, format!("/?token={token}"), None).await.unwrap();
    assert_eq!(response.headers()["location"], "/");
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    let cookie = cookie.split(';').next().unwrap().to_owned();
    assert_eq!(
        get(own, api, Some(cookie)).await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_crashing_replay_cleans_up() {
    let app = App::new().await;
    let project = app.import().await;
    let id = app.run(&project).await;
    app.finish(&id).await;
    let found = app.json("GET", "/api/findings", None).await;
    let f = found[0]["id"].as_str().unwrap();
    app.fake.replay_panics.store(true, SeqCst);
    let (status, _) = app
        .call("POST", &format!("/api/findings/{f}/replay"), None)
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!app.state.has_runs());
    assert_eq!(app.fake.started.lock().unwrap().len(), 2);
    app.assert_cleaned();
}

#[tokio::test]
async fn untested_is_never_shown_as_clean() {
    let app = App::new().await;
    let project = app.import().await;
    app.finish(&app.run(&project).await).await;
    let open = async || app.json("GET", "/api/findings", None).await;
    assert_eq!(open().await.as_array().unwrap().len(), 1);

    // The fake engine has checks for one suite only.
    app.fake.clean.store(true, SeqCst);
    let id = app.run_suites(&project, &["injection", "validation"]).await;
    app.finish(&id).await;
    let result = app
        .json("GET", &format!("/api/sessions/{id}/result"), None)
        .await;
    let silent = result["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["suite"] == "validation")
        .expect("a suite without checks is reported");
    assert_eq!(silent["outcome"], "skipped");
    // The list of runs says how the checks ended, without loading each result.
    let count = |outcome: &str| {
        let checks = result["checks"].as_array().unwrap().iter();
        checks.filter(|c| c["outcome"] == outcome).count()
    };
    let runs = app.json("GET", "/api/sessions", None).await;
    let listed = runs.as_array().unwrap().iter().find(|s| s["id"] == *id);
    let checks = &listed.expect("the run is listed")["checks"];
    assert!(count("skipped") > 0);
    for outcome in ["passed", "failed", "inconclusive", "skipped"] {
        assert_eq!(checks[outcome], count(outcome), "{outcome}");
    }
    assert_eq!(open().await, json!([]), "this run did test it again");

    // A file that could not be read shows up in the scan's own results.
    app.fake.unreadable_file.store(true, SeqCst);
    let scan = app
        .json("POST", &format!("/api/projects/{project}/scan"), None)
        .await;
    assert_eq!(scan[0]["rule_id"], "static.coverage");
    assert_eq!(
        (&scan[0]["file"], scan.as_array().unwrap().len()),
        (&json!("big.js"), 1)
    );
    app.fake.unreadable_file.store(false, SeqCst);
    let scan = app
        .json("POST", &format!("/api/projects/{project}/scan"), None)
        .await;
    assert_eq!(scan, json!([]));
}

#[tokio::test]
async fn a_run_reports_source_findings_only_of_files_its_endpoint_uses() {
    let app = App::new().await;
    app.fake.two_files.store(true, SeqCst);
    let project = app.import().await;
    let run = json!({ "project_id": project, "endpoint_id": "GET /x", "suites": ["static"] });
    let session = app.json("POST", "/api/sessions", Some(run)).await;
    let id = session["id"].as_str().unwrap();
    app.finish(id).await;
    let result = app
        .json("GET", &format!("/api/sessions/{id}/result"), None)
        .await;
    let files: Vec<_> = result["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["own.js"]);
    let check = &result["checks"][0];
    assert_eq!(check["covered"], json!(["own.js"]));
    assert!(
        check["note"]
            .as_str()
            .unwrap()
            .contains("loads 1 more file"),
        "{check}"
    );
}

#[tokio::test]
async fn semgrep_reads_each_copy_once_and_its_absence_is_said() {
    let app = App::new().await;
    app.fake.two_files.store(true, SeqCst);
    app.fake.semgrep_finds.store(true, SeqCst);
    let project = app.import().await;
    let scan_path = format!("/api/projects/{project}/scan");
    let rules = |list: &Value| -> Vec<String> {
        let mut rules: Vec<String> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["rule_id"].as_str().unwrap().to_owned())
            .collect();
        rules.sort();
        rules
    };
    // The result is used again, and stored again each time.
    for _ in 0..2 {
        let id = app.run_suites(&project, &["static"]).await;
        assert_eq!(app.finish(&id).await["status"], "completed");
        let result = app
            .json("GET", &format!("/api/sessions/{id}/result"), None)
            .await;
        assert_eq!(
            rules(&result["findings"]),
            ["static.semgrep-only", "static.sqli"]
        );
        assert_eq!(rules(&result["checks"]), ["static"]);
        let scan = app.json("POST", &scan_path, None).await;
        assert_eq!(
            rules(&scan),
            ["static.semgrep-only", "static.sqli", "static.sqli"]
        );
    }
    assert_eq!(app.fake.semgrep_runs.load(SeqCst), 1);
    app.assert_cleaned();

    // A new copy that Semgrep cannot read: what it found before stays, and the gap is shown.
    app.fake.two_files.store(false, SeqCst);
    app.json("POST", &format!("/api/projects/{project}/sync"), None)
        .await;
    for (missing, fails, outcome) in [(true, false, "skipped"), (false, true, "inconclusive")] {
        app.fake.no_semgrep.store(missing, SeqCst);
        app.fake.semgrep_fails.store(fails, SeqCst);
        let scan = app.json("POST", &scan_path, None).await;
        assert_eq!(rules(&scan), ["static.coverage", "static.semgrep-only"]);
        let gap = scan
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["rule_id"] == "static.coverage")
            .unwrap();
        assert_eq!(
            (&gap["file"], &gap["severity"]),
            (&Value::Null, &json!("info"))
        );
        let id = app.run_suites(&project, &["static"]).await;
        assert_eq!(app.finish(&id).await["status"], "completed");
        let result = app
            .json("GET", &format!("/api/sessions/{id}/result"), None)
            .await;
        let checks = result["checks"].as_array().unwrap();
        let semgrep = checks.iter().find(|c| c["rule_id"] == "static.semgrep");
        assert_eq!(semgrep.unwrap()["outcome"], outcome);
        let open = app.json("GET", "/api/findings", None).await;
        assert!(rules(&open).contains(&"static.semgrep-only".to_owned()));
    }
    // It looks again and finds nothing: now they are gone.
    app.fake.semgrep_fails.store(false, SeqCst);
    app.fake.semgrep_finds.store(false, SeqCst);
    assert_eq!(app.json("POST", &scan_path, None).await, json!([]));
    assert_eq!(app.json("GET", "/api/findings", None).await, json!([]));
    app.assert_cleaned();
}

#[tokio::test]
async fn the_kill_switch_and_cancelling_end_semgrep() {
    let app = App::new().await;
    app.fake.hang.store(true, SeqCst);
    let project = app.import().await;
    let id = app.run_suites(&project, &["static"]).await;
    app.semgrep_started(1).await;
    app.json("POST", &format!("/api/sessions/{id}/cancel"), None)
        .await;
    assert_eq!(app.finish(&id).await["status"], "cancelled");
    app.assert_cleaned();

    let path = format!("/api/projects/{project}/scan");
    let scan = app.json("POST", &path, None);
    let kill = async {
        app.semgrep_started(2).await;
        app.json("POST", "/api/kill", Some(json!({ "engaged": true })))
            .await
    };
    let (scan, _) = tokio::join!(scan, kill);
    assert_eq!(scan[0]["rule_id"], "static.coverage");
    assert!(!app.state.has_runs());
    app.assert_cleaned();
}

#[tokio::test]
async fn semgrep_is_downloaded_once_and_only_on_the_users_word() {
    let app = App::new().await;
    let state = async || app.json("GET", "/api/semgrep", None).await;
    let install = async |body: Value| app.call("POST", "/api/semgrep/install", Some(body)).await.0;
    let yes = || json!({ "allow_network": true });
    let settled = async || {
        for _ in 0..100 {
            let now = state().await;
            if now["state"] != "installing" {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("it never ended");
    };
    assert_eq!(state().await["state"], "ready");
    app.fake.no_semgrep.store(true, SeqCst);
    assert_eq!(state().await["state"], "missing");
    app.fake.no_docker.store(true, SeqCst);
    assert_eq!(state().await["state"], "unavailable");
    assert_eq!(install(yes()).await, StatusCode::CONFLICT);
    app.fake.no_docker.store(false, SeqCst);
    for no in [json!({}), json!({ "allow_network": false })] {
        assert_eq!(install(no).await, StatusCode::BAD_REQUEST);
    }
    let audit = || std::fs::read_to_string(&app.state.audit_path).unwrap_or_default();
    let asked = || audit().matches("network.semgrep_image").count();
    assert_eq!(asked(), 0);

    // Stopped by the kill switch, which also refuses a new one.
    assert_eq!(install(yes()).await, StatusCode::OK);
    assert_eq!(install(yes()).await, StatusCode::OK);
    assert_eq!(
        (state().await["state"].clone(), asked()),
        (json!("installing"), 1)
    );
    app.state.guard.engage_kill_switch();
    let now = settled().await;
    assert_eq!(now["state"], "missing");
    assert_eq!(now["error"], "stopped by the kill switch");
    assert_eq!(install(yes()).await, StatusCode::CONFLICT);
    app.state.guard.release_kill_switch().unwrap();

    for fails in [true, false] {
        app.fake.install_fails.store(fails, SeqCst);
        assert_eq!(install(yes()).await, StatusCode::OK);
        app.fake.may_install.notify_one();
        let now = settled().await;
        let (state, error) = if fails {
            ("missing", json!("no space left"))
        } else {
            ("ready", Value::Null)
        };
        assert_eq!((&now["state"], &now["error"]), (&json!(state), &error));
    }
    assert_eq!(asked(), 3);
}

#[tokio::test]
async fn a_graph_is_traced_once_for_each_copy() {
    let app = App::new().await;
    let project = app.import().await;
    let graph = format!("/api/projects/{project}/graph?endpoint=GET%20/x");
    for (copies, traces) in [(0, 1), (0, 1), (1, 2)] {
        for _ in 0..copies {
            app.json("POST", &format!("/api/projects/{project}/sync"), None)
                .await;
        }
        app.json("GET", &graph, None).await;
        assert_eq!(app.fake.traces.load(SeqCst), traces);
    }
}

#[tokio::test]
async fn a_copy_in_use_is_not_replaced() {
    let app = App::new().await;
    let project = app.import().await;
    let id: Uuid = project.parse().unwrap();
    let sync = format!("/api/projects/{project}/sync");
    let run = json!({ "project_id": project, "endpoint_id": "GET /x", "suites": ["injection"] });

    let reading = app.state.use_project(id).unwrap();
    assert_eq!(app.call("POST", &sync, None).await.0, StatusCode::CONFLICT);
    let path = format!("/api/projects/{project}");
    assert_eq!(
        app.call("DELETE", &path, None).await.0,
        StatusCode::CONFLICT
    );
    drop(reading);

    let copying = app.state.change_project(id).unwrap();
    for (path, body) in [
        ("/api/sessions".to_owned(), Some(run)),
        (format!("/api/projects/{project}/scan"), None),
        (sync.clone(), None),
    ] {
        let (status, _) = app.call("POST", &path, body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}");
    }
    drop(copying);
    assert_eq!(app.call("POST", &sync, None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_cancelled_run_still_reports_what_was_left_behind() {
    let app = App::new().await;
    let project = app.import().await;
    app.fake.hang.store(true, SeqCst);
    app.fake.destroy_fails.store(true, SeqCst);
    let id = app.run(&project).await;
    app.wait_for(&id, "testing").await;
    app.json("POST", &format!("/api/sessions/{id}/cancel"), None)
        .await;
    let session = app.finish(&id).await;
    assert_eq!(session["status"], "cancelled");
    assert_eq!(session["error"], Value::Null, "cancelling is no error");
    let warning = session["warnings"][0].as_str().unwrap();
    assert!(warning.contains("could not be removed"), "{warning}");
    for format in ["md", "html"] {
        let at = format!("/api/sessions/{id}/report?format={format}");
        assert!(
            app.call("GET", &at, None)
                .await
                .1
                .contains("could not be removed")
        );
    }
}

#[tokio::test]
async fn saved_settings_replace_the_projects_own_and_never_touch_the_original() {
    let app = App::new().await;
    let src = app.dir.path().join("src");
    std::fs::write(src.join("proofcell.json"), r#"{"port":1}"#).unwrap();
    let project = app.import().await;
    let base = format!("/api/projects/{project}");
    let at = format!("{base}/settings");
    let now = async || app.json("GET", &at, None).await;
    assert_eq!(
        now().await,
        json!({ "text": r#"{"port":1}"#, "saved": false })
    );
    let notes = app.json("GET", &base, None).await["notes"].clone();
    assert!(notes[0].as_str().unwrap().contains(".env"));

    // Saving does not pick up what else changed in the original.
    std::fs::write(src.join("routes.txt"), "/x\n/y").unwrap();
    let mine = json!({ "text": r#"{"port":2}"#, "saved": true });
    let saved = app
        .json("PUT", &at, Some(json!({ "text": r#"{"port":2}"# })))
        .await;
    assert_eq!(
        (&saved["endpoint_count"], &saved["notes"]),
        (&json!(1), &notes)
    );
    assert_eq!(now().await, mine);

    let copied = |p: &Value| p["copied_at"].as_str().unwrap().to_owned();
    let imported = copied(&app.json("GET", &base, None).await);
    assert_eq!(copied(&saved), imported, "the code is still the same");

    // Refused settings change nothing and leave no copy behind.
    for bad in ["{", r#"{"port":"high"}"#] {
        let (status, _) = app.call("PUT", &at, Some(json!({ "text": bad }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let huge = format!("{{}}{}", " ".repeat(256 * 1024));
    let (status, _) = app.call("PUT", &at, Some(json!({ "text": huge }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(now().await, mine);
    let copies = || {
        std::fs::read_dir(app.dir.path().join("data/workspaces"))
            .unwrap()
            .count()
    };
    assert_eq!(copies(), 1);

    // They outlive a new copy, until they are given up.
    let synced = app.json("POST", &format!("{base}/sync"), None).await;
    assert_eq!(synced["endpoint_count"], 2);
    assert!(copied(&synced) > imported);
    assert_eq!(now().await, mine);
    app.json("DELETE", &at, None).await;
    assert_eq!(
        now().await,
        json!({ "text": r#"{"port":1}"#, "saved": false })
    );
    assert_eq!(copies(), 1);
    let original = std::fs::read_to_string(src.join("proofcell.json")).unwrap();
    assert_eq!(original, r#"{"port":1}"#);
}

#[tokio::test]
async fn settings_wait_for_a_run_and_go_with_the_project() {
    let app = App::new().await;
    let project = app.import().await;
    let at = format!("/api/projects/{project}/settings");
    let body = || Some(json!({ "text": "{}" }));
    app.fake.hang.store(true, SeqCst);
    let run = app.run(&project).await;
    app.wait_for(&run, "testing").await;
    assert_eq!(app.call("PUT", &at, body()).await.0, StatusCode::CONFLICT);
    app.json("POST", &format!("/api/sessions/{run}/cancel"), None)
        .await;
    app.finish(&run).await;

    app.json("PUT", &at, body()).await;
    let key = format!("project_settings:{project}");
    assert!(app.state.store.get(&key).await.unwrap().is_some());
    app.call("DELETE", &format!("/api/projects/{project}"), None)
        .await;
    assert!(app.state.store.get(&key).await.unwrap().is_none());
}

#[tokio::test]
async fn a_sample_is_kept_in_the_settings_and_noted_without_its_values() {
    let app = App::new().await;
    let src = app.dir.path().join("src");
    let own = r#"{ "port": 1,  "env": {"B":"2","A":"1"} }"#;
    std::fs::write(src.join("proofcell.json"), own).unwrap();
    let project = app.import().await;
    let base = format!("/api/projects/{project}");
    let at = format!("{base}/samples?endpoint=GET%20%2Fx");
    let settings = async || app.json("GET", &format!("{base}/settings"), None).await;
    let none = json!({ "sample": null });
    assert_eq!(app.json("GET", &at, None).await, none);
    let (status, _) = app.call("DELETE", &at, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Only what is given has to be named; the project is answered, as for the settings.
    let headers = json!({ "authorization": "Bearer hush" });
    let given = json!({ "query": { "q": "book" }, "headers": headers });
    let answer = app.json("PUT", &at, Some(given)).await;
    assert_eq!(answer["id"], project.as_str());
    let query = json!({ "q": "book" });
    let kept = json!({ "params": {}, "query": query, "headers": headers, "body": null });
    let kept = json!({ "sample": kept });
    assert_eq!(app.json("GET", &at, None).await, kept);
    let now = settings().await;
    assert_eq!(now["saved"], true);
    let text = now["text"].as_str().unwrap();
    assert!(text.starts_with(own.trim_end_matches(" }")), "{text}");

    // It outlives a new copy; the original folder stays as it was.
    app.json("POST", &format!("{base}/sync"), None).await;
    assert_eq!(app.json("GET", &at, None).await, kept);
    let original = std::fs::read_to_string(src.join("proofcell.json")).unwrap();
    assert_eq!(original, own);

    // Refused ones change nothing and are not noted.
    let unknown = format!("{base}/samples?endpoint=GET%20%2Fnone");
    let long = json!({ "body": "x".repeat(256 * 1024) });
    for (at, body, expected) in [
        (&unknown, json!({}), StatusCode::NOT_FOUND),
        (&at, json!({ "query": 5 }), StatusCode::UNPROCESSABLE_ENTITY),
        (&at, long, StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(app.call("PUT", at, Some(body)).await.0, expected);
    }
    assert_eq!(settings().await, now);

    app.json("DELETE", &at, None).await;
    assert_eq!(app.json("GET", &at, None).await, none);
    let audit = std::fs::read_to_string(&app.state.audit_path).unwrap();
    assert!(!audit.contains("hush") && !audit.contains("book"));
    let noted = |action: &str| audit.matches(action).count();
    assert_eq!((noted("sample.save"), noted("sample.remove")), (1, 1));
    assert!(audit.contains("GET /x of src"), "{audit}");
}

#[tokio::test]
async fn a_sample_waits_for_a_run() {
    let app = App::new().await;
    let project = app.import().await;
    let at = format!("/api/projects/{project}/samples?endpoint=GET%20%2Fx");
    app.fake.hang.store(true, SeqCst);
    let run = app.run(&project).await;
    app.wait_for(&run, "testing").await;
    let (status, _) = app.call("PUT", &at, Some(json!({}))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    app.json("POST", &format!("/api/sessions/{run}/cancel"), None)
        .await;
    app.finish(&run).await;
    app.json("PUT", &at, Some(json!({}))).await;
}

#[tokio::test]
async fn findings_in_files_it_may_not_use_are_shown_as_unsure() {
    let app = App::new().await;
    app.fake.two_files.store(true, SeqCst);
    app.fake.unsure_file.store(true, SeqCst);
    let project = app.import().await;
    let id = app.run_suites(&project, &["static"]).await;
    app.finish(&id).await;
    let at = format!("/api/sessions/{id}/result");
    let result = app.json("GET", &at, None).await;
    let finding = &result["findings"][0];
    assert_eq!(
        (&finding["file"], &finding["confidence"]),
        (&json!("own.js"), &json!("low"))
    );
    assert!(
        finding["evidence"]["note"]
            .as_str()
            .unwrap()
            .contains("other routes")
    );
    let check = &result["checks"][0];
    assert_eq!(check["outcome"], "inconclusive");
    assert!(
        check["note"].as_str().unwrap().contains("1 of them"),
        "{check}"
    );
}
