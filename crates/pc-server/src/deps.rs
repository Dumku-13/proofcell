//! The dependency list, the vulnerability check and the SBOM of a project. The check is
//! the only thing in the server that goes on the network, and only when the request says
//! `allow_network`.

use crate::state::Shared;
use axum::extract::{Extension, Path as UrlPath, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use pc_analyzer::npm::{Inventory, inventory, inventory_from};
use pc_core::guard::GuardError;
use pc_core::{Advisory, DependencyReport, Project, Stack};
use pc_deps::{Component, Ecosystem, MAX_PACKAGES, Osv, PackageVersion, sbom};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;
use uuid::Uuid;

/// The result of a finished check, kept with the copy it was made from.
#[derive(Serialize, Deserialize)]
struct Checked {
    at: DateTime<Utc>,
    advisories: Vec<Advisory>,
}

// Until `pc_analyzer::pypi` is merged.
mod pypi {
    pub fn inventory(_: &std::path::Path) -> Result<super::Inventory, String> {
        Err("Python packages cannot be listed yet".into())
    }
}

type Reply<T> = Result<T, Response>;

fn fail(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

fn internal(e: impl std::fmt::Display) -> Response {
    tracing::error!("{e:#}");
    fail(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
}

pub fn routes() -> Router<Shared> {
    routes_asking(Osv::default())
}

fn routes_asking(osv: Osv) -> Router<Shared> {
    Router::new()
        .route("/projects/{id}/dependencies", get(dependencies))
        .route("/projects/{id}/dependencies/check", post(check))
        .route("/projects/{id}/sbom", get(bill_of_materials))
        .layer(Extension(osv))
}

/// The project and what its copy has installed, read while the copy is held in place.
async fn read(s: &Shared, id: Uuid) -> Reply<(Project, Inventory)> {
    let _hold = s.use_project(id).ok_or_else(|| {
        fail(
            StatusCode::CONFLICT,
            "This project is being copied or deleted. Try again in a moment.",
        )
    })?;
    let project = s
        .store
        .project(id)
        .await
        .map_err(internal)?
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "Project not found"))?;
    let root = PathBuf::from(&project.workspace_path);
    let stack = project.stack;
    let listed = tokio::task::spawn_blocking(move || {
        if stack == Stack::Fastapi {
            return pypi::inventory(&root);
        }
        // Written by the import. A copy without it cannot say what is private.
        if root.join(".npmrc").is_file() {
            inventory_from(&root, &root)
        } else {
            inventory(&root)
        }
    })
    .await
    .map_err(internal)?
    .map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    Ok((project, listed))
}

fn ecosystem(project: &Project) -> Ecosystem {
    match project.stack {
        Stack::Express => Ecosystem::Npm,
        Stack::Fastapi => Ecosystem::PyPi,
    }
}

/// A new copy of a project has a new path, so it starts unchecked.
fn setting(project: &Project) -> String {
    format!("dependencies:{}", project.workspace_path)
}

async fn last_check(s: &Shared, project: &Project) -> Reply<Option<Checked>> {
    let stored = s.store.get(&setting(project)).await.map_err(internal)?;
    Ok(stored.and_then(|text| {
        serde_json::from_str(&text)
            .inspect_err(|e| tracing::warn!("a stored dependency check cannot be read: {e}"))
            .ok()
    }))
}

fn report(listed: Inventory, checked: Option<Checked>) -> DependencyReport {
    let mut not_checked: Vec<(String, String)> = listed.unreadable.into_iter().collect();
    not_checked.extend(listed.unlisted);
    for package in &listed.packages {
        if let Some(reason) = package.unknown_source {
            let d = &package.dependency;
            let name = if d.version.is_empty() {
                d.name.clone()
            } else {
                format!("{}@{}", d.name, d.version)
            };
            not_checked.push((name, reason.to_owned()));
        }
    }
    let (checked_at, advisories) = match checked {
        Some(c) => (Some(c.at), c.advisories),
        None => (None, Vec::new()),
    };
    DependencyReport {
        lockfile: listed.lockfile,
        packages: listed.packages.into_iter().map(|p| p.dependency).collect(),
        checked_at,
        not_checked,
        advisories,
    }
}

async fn dependencies(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
) -> Reply<Json<DependencyReport>> {
    let (project, listed) = read(&s, id).await?;
    let checked = last_check(&s, &project).await?;
    Ok(Json(report(listed, checked)))
}

#[derive(Deserialize)]
struct Consent {
    #[serde(default)]
    allow_network: bool,
}

/// Returns when the kill switch is engaged.
async fn killed(s: &Shared) {
    while !s.guard.is_killed() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn kill_switch() -> Response {
    fail(StatusCode::CONFLICT, "The kill switch is engaged")
}

async fn check(
    State(s): State<Shared>,
    Extension(osv): Extension<Osv>,
    UrlPath(id): UrlPath<Uuid>,
    Json(consent): Json<Consent>,
) -> Reply<Json<DependencyReport>> {
    if !consent.allow_network {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "This sends package names and versions to api.osv.dev. Set allow_network to true.",
        ));
    }
    let (project, listed) = read(&s, id).await?;
    let public: BTreeSet<PackageVersion> = listed
        .packages
        .iter()
        .filter(|p| p.unknown_source.is_none())
        .map(|p| PackageVersion {
            ecosystem: ecosystem(&project),
            name: p.dependency.name.clone(),
            version: p.dependency.version.clone(),
        })
        .collect();
    // Said before the audit log says that anything is sent.
    if public.len() > MAX_PACKAGES {
        return Err(fail(
            StatusCode::CONFLICT,
            format!("More than {MAX_PACKAGES} packages are too many to check"),
        ));
    }
    // With nothing to send, only a list that really is empty counts as checked.
    let nothing_installed =
        listed.lockfile.is_some() && listed.packages.is_empty() && listed.unlisted.is_empty();
    if public.is_empty() && !nothing_installed {
        let checked = last_check(&s, &project).await?;
        return Ok(Json(report(listed, checked)));
    }
    let advisories = if public.is_empty() {
        Vec::new()
    } else {
        let what = format!(
            "Names and versions of {} {} packages of {} sent to api.osv.dev",
            public.len(),
            match project.stack {
                Stack::Express => "npm",
                Stack::Fastapi => "PyPI",
            },
            project.name
        );
        s.guard
            .check_network("network.vulnerability_lookup", &what)
            .map_err(|e| match e {
                GuardError::Killed => kill_switch(),
                other => internal(other),
            })?;
        let public: Vec<PackageVersion> = public.into_iter().collect();
        tokio::select! {
            found = osv.lookup(&public) => found.map_err(|e| {
                fail(StatusCode::BAD_GATEWAY, format!("The check did not finish: {e:#}"))
            })?,
            () = killed(&s) => return Err(kill_switch()),
        }
    };
    let checked = Checked {
        at: Utc::now(),
        advisories,
    };
    let text = serde_json::to_string(&checked).map_err(internal)?;
    s.store
        .set(&setting(&project), &text)
        .await
        .map_err(internal)?;
    Ok(Json(report(listed, Some(checked))))
}

async fn bill_of_materials(State(s): State<Shared>, UrlPath(id): UrlPath<Uuid>) -> Reply<Response> {
    let (project, listed) = read(&s, id).await?;
    // An empty list would read as a project without dependencies.
    if listed.packages.is_empty() && !listed.unlisted.is_empty() {
        return Err(fail(
            StatusCode::CONFLICT,
            "The exact versions of what this project asks for are not listed anywhere, so the \
             installed versions are unknown",
        ));
    }
    if listed.lockfile.is_none() {
        let why = listed
            .unreadable
            .map(|(file, why)| format!(" ({file}: {why})"))
            .unwrap_or_default();
        return Err(fail(
            StatusCode::CONFLICT,
            format!("There is no usable lockfile, so the installed versions are unknown{why}"),
        ));
    }
    let components: Vec<Component> = listed
        .packages
        .iter()
        .map(|p| Component {
            dependency: &p.dependency,
            from_registry: p.unknown_source.is_none(),
        })
        .collect();
    let document = sbom(&project.name, ecosystem(&project), &components, Utc::now());
    let body = serde_json::to_string_pretty(&document).map_err(internal)?;
    let short = &project.id.simple().to_string()[..8];
    let file = format!("attachment; filename=\"proofcell-{short}.cdx.json\"");
    Ok((
        [
            (
                header::CONTENT_TYPE,
                "application/vnd.cyclonedx+json".to_owned(),
            ),
            (header::CONTENT_DISPOSITION, file),
        ],
        body,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::real::RealEngine;
    use crate::state::AppState;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use serde_json::Value;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use tower::ServiceExt;

    const LOCK: &str = r#"{"lockfileVersion":3,"packages":{
        "node_modules/ms":{"version":"0.7.0",
            "resolved":"https://registry.npmjs.org/ms/-/ms-0.7.0.tgz"},
        "node_modules/@corp/ui":{"version":"1.0.0",
            "resolved":"https://npm.corp.invalid/ui.tgz"}}}"#;

    struct Fixture {
        app: Router,
        state: Shared,
        project: Project,
        /// Everything the fake service was sent.
        sent: Arc<std::sync::Mutex<Vec<Value>>>,
        _dirs: (tempfile::TempDir, tempfile::TempDir),
    }

    /// The routes on a project with `lock`, asking a fake service that answers `status`.
    async fn fixture(lock: Option<&str>, status: StatusCode) -> Fixture {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let asked = sent.clone();
        let count = Arc::new(AtomicUsize::new(0));
        let service = Router::new()
            .route(
                "/v1/querybatch",
                post(move |Json(body): Json<Value>| async move {
                    let queries = body["queries"].as_array().unwrap().len();
                    asked.lock().unwrap().push(body);
                    count.fetch_add(1, SeqCst);
                    let results = vec![json!({ "vulns": [{ "id": "GHSA-test" }] }); queries];
                    (status, Json(json!({ "results": results })))
                }),
            )
            .route(
                "/v1/vulns/{id}",
                get(|| async { Json(json!({ "summary": "Slow" })) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, service).await });

        let (data, copy) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(copy.path().join("package.json"), "{}").unwrap();
        if let Some(lock) = lock {
            std::fs::write(copy.path().join("package-lock.json"), lock).unwrap();
        }
        let engine = Arc::new(RealEngine::new("test".into()));
        let state = AppState::new(data.path().to_owned(), 0, engine)
            .await
            .unwrap();
        let project = Project {
            id: Uuid::new_v4(),
            name: "demo".into(),
            source_path: String::new(),
            workspace_path: copy.path().to_string_lossy().into_owned(),
            created_at: Utc::now(),
            copied_at: None,
            stack: Default::default(),
            endpoint_count: 0,
            notes: vec![],
        };
        state.store.save_project(&project).await.unwrap();
        let osv = Osv::at(&format!("http://{address}")).unwrap();
        Fixture {
            app: routes_asking(osv).with_state(state.clone()),
            state,
            project,
            sent,
            _dirs: (data, copy),
        }
    }

    impl Fixture {
        async fn call(&self, path: &str, body: Option<&str>) -> (StatusCode, Value) {
            let uri = format!("/projects/{}/{path}", self.project.id);
            let request = match body {
                Some(body) => Request::post(uri)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_owned())),
                None => Request::get(uri).body(Body::empty()),
            };
            let response = self.app.clone().oneshot(request.unwrap()).await.unwrap();
            let status = response.status();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            (
                status,
                serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            )
        }

        async fn check(&self) -> (StatusCode, Value) {
            self.call("dependencies/check", Some(r#"{"allow_network":true}"#))
                .await
        }
    }

    #[tokio::test]
    async fn nothing_is_sent_without_permission_and_only_public_packages_with_it() {
        let f = fixture(Some(LOCK), StatusCode::OK).await;
        let (status, listed) = f.call("dependencies", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["lockfile"], "package-lock.json");
        assert_eq!(listed["packages"].as_array().unwrap().len(), 2);
        assert_eq!(listed["checked_at"], Value::Null);
        assert_eq!(listed["not_checked"][0][0], "@corp/ui@1.0.0");
        for refused in ["{}", r#"{"allow_network":false}"#] {
            let (status, _) = f.call("dependencies/check", Some(refused)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        }
        assert!(f.sent.lock().unwrap().is_empty());
        let audit = f._dirs.0.path().join("audit.jsonl");
        assert!(!audit.exists());

        let (status, checked) = f.check().await;
        assert_eq!(status, StatusCode::OK, "{checked}");
        assert!(checked["checked_at"].is_string());
        assert_eq!(checked["advisories"][0]["package"], "ms");
        let sent = f.sent.lock().unwrap().clone();
        assert_eq!(
            sent,
            [json!({ "queries": [
                { "package": { "name": "ms", "ecosystem": "npm" }, "version": "0.7.0" }
            ]})]
        );
        let audit = std::fs::read_to_string(audit).unwrap();
        assert!(
            audit.contains("Names and versions of 1 npm packages of demo sent to api.osv.dev"),
            "{audit}"
        );
        // Remembered, without asking again.
        let (_, again) = f.call("dependencies", None).await;
        assert_eq!(again["checked_at"], checked["checked_at"]);
        assert_eq!(again["advisories"], checked["advisories"]);
        assert_eq!(f.sent.lock().unwrap().len(), 1);

        // A new copy of the project starts unchecked.
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("package-lock.json"), LOCK).unwrap();
        let mut moved = f.project.clone();
        moved.workspace_path = other.path().to_string_lossy().into_owned();
        f.state.store.save_project(&moved).await.unwrap();
        let (_, fresh) = f.call("dependencies", None).await;
        assert_eq!(fresh["checked_at"], Value::Null);
        assert_eq!(fresh["advisories"], json!([]));
    }

    #[tokio::test]
    async fn a_check_that_did_not_finish_is_not_recorded() {
        let f = fixture(Some(LOCK), StatusCode::INTERNAL_SERVER_ERROR).await;
        let (status, body) = f.check().await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
        let (_, listed) = f.call("dependencies", None).await;
        assert_eq!(listed["checked_at"], Value::Null);
    }

    #[tokio::test]
    async fn the_kill_switch_stops_the_check() {
        let f = fixture(Some(LOCK), StatusCode::OK).await;
        f.state.guard.engage_kill_switch();
        let (status, _) = f.check().await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(f.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn without_a_lockfile_nothing_counts_as_checked() {
        let f = fixture(None, StatusCode::OK).await;
        let (status, report) = f.check().await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(report["lockfile"], Value::Null);
        assert_eq!(report["checked_at"], Value::Null);
        assert!(f.sent.lock().unwrap().is_empty());
        let (status, body) = f.call("sbom", None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
    }

    #[tokio::test]
    async fn a_lockfile_behind_package_json_does_not_count_as_checked() {
        let empty = r#"{"lockfileVersion":3,"packages":{}}"#;
        let f = fixture(Some(empty), StatusCode::OK).await;
        std::fs::write(
            std::path::Path::new(&f.project.workspace_path).join("package.json"),
            r#"{"dependencies":{"lodash":"4.17.4"}}"#,
        )
        .unwrap();
        let (status, report) = f.check().await;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["checked_at"], Value::Null);
        assert_eq!(report["not_checked"][0][0], "lodash");
        assert!(f.sent.lock().unwrap().is_empty());
        let (status, body) = f.call("sbom", None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
    }

    #[tokio::test]
    async fn too_many_packages_are_refused_before_anything_is_sent() {
        let entries: Vec<String> = (0..=MAX_PACKAGES)
            .map(|n| {
                format!(
                    r#""node_modules/p{n}":{{"version":"1.0.0",
                    "resolved":"https://registry.npmjs.org/p{n}/-/p{n}-1.0.0.tgz"}}"#
                )
            })
            .collect();
        let lock = format!(
            r#"{{"lockfileVersion":3,"packages":{{{}}}}}"#,
            entries.join(",")
        );
        let f = fixture(Some(&lock), StatusCode::OK).await;
        let (status, body) = f.check().await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(f.sent.lock().unwrap().is_empty());
        assert!(!f._dirs.0.path().join("audit.jsonl").exists());
    }

    #[tokio::test]
    async fn the_sbom_is_a_download() {
        let f = fixture(Some(LOCK), StatusCode::OK).await;
        let (status, bom) = f.call("sbom", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bom["specVersion"], "1.6");
        assert_eq!(bom["components"].as_array().unwrap().len(), 2);
        assert!(f.sent.lock().unwrap().is_empty());
    }
}
