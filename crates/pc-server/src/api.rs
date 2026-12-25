use crate::semgrep::{Gap, Scanned, scan_alone};
use crate::state::{KILL_SETTING, Shared};
use crate::{import, report, run};
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use futures_util::Stream;
use pc_core::{
    AuthzMatrix, CheckResult, Endpoint, EventKind, Finding, FindingSource, Project, Session,
    SessionDiff, SessionResult, SessionStatus, SeverityCounts, Stack, Suite,
};
use pc_scanners::StaticScan;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::convert::Infallible;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

/// `Finding::tool` of what Semgrep found.
const SEMGREP: &str = "semgrep";

/// Browsers resolve every name below `localhost` to this machine.
pub const UI_HOST: &str = "proofcell.localhost";

pub struct ApiError(StatusCode, String);
pub(crate) type ApiResult<T> = Result<T, ApiError>;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!("{e:#}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
    }
}

pub(crate) fn bad(e: impl std::fmt::Display) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, format!("{e:#}"))
}

fn conflict(message: &str) -> ApiError {
    ApiError(StatusCode::CONFLICT, message.into())
}

pub(crate) fn missing(what: &str) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, format!("{what} not found"))
}

pub fn router(state: Shared, ui: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/stats", get(stats))
        .route("/fs", get(browse))
        .route("/projects", get(projects).post(add_project))
        .route("/projects/{id}", get(project).delete(delete_project))
        .route("/projects/{id}/sync", post(sync_project))
        .route("/projects/{id}/tree", get(tree))
        .route("/projects/{id}/file", get(file))
        .route("/projects/{id}/config", get(config))
        .route(
            "/projects/{id}/settings",
            get(settings).put(save_settings).delete(drop_settings),
        )
        .route("/projects/{id}/endpoints", get(endpoints))
        .route("/projects/{id}/graph", get(graph))
        .route("/projects/{id}/scan", post(scan))
        .route("/sessions", get(sessions).post(add_session))
        .route("/sessions/{id}", get(session))
        .route("/sessions/{id}/result", get(result))
        .route("/sessions/{id}/diff", get(diff))
        .route("/sessions/{id}/cancel", post(cancel))
        .route("/sessions/{id}/events", get(events))
        .route("/sessions/{id}/stream", get(stream))
        .route("/sessions/{id}/report", get(export))
        .route("/findings", get(findings))
        .route("/findings/{id}/replay", post(replay))
        .route("/audit", get(audit))
        .route("/kill", post(kill))
        .merge(crate::deps::routes())
        .merge(crate::samples::routes())
        .merge(crate::semgrep::routes())
        .fallback(|| async { missing("API route") })
        .with_state(state.clone());
    let mut app = Router::new().nest("/api", api);
    if let Some(dir) = ui {
        let index = ServeFile::new(dir.join("index.html"));
        app = app.fallback_service(ServeDir::new(dir).fallback(index));
    }
    app.layer(middleware::from_fn_with_state(state, protect))
}

/// Keeps other web pages out: DNS rebinding shows up in `Host`, cross-site requests in
/// `Origin` or `Sec-Fetch-Site`. Opening the UI from a link elsewhere is fine.
fn is_ours(request: &Request, port: u16) -> bool {
    let ours = |host: &str| {
        ["127.0.0.1", "localhost", "[::1]", UI_HOST]
            .iter()
            .any(|h| host == format!("{h}:{port}"))
    };
    let text = |name: HeaderName| {
        request
            .headers()
            .get(name)
            .map(|v: &HeaderValue| v.to_str().unwrap_or("?"))
    };
    text(header::HOST).is_some_and(ours)
        && text(header::ORIGIN).is_none_or(|o| o.strip_prefix("http://").is_some_and(ours))
        && !(is_api(request)
            && text(HeaderName::from_static("sec-fetch-site")) == Some("cross-site"))
}

fn is_api(request: &Request) -> bool {
    request.uri().path().starts_with("/api")
}

/// Compares every byte, so timing tells nothing about the token.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// The cookie of the browser that opened the start link, or a bearer token for scripts.
fn is_known(headers: &HeaderMap, state: &Shared) -> bool {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let mut cookies = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split("; "))
        .filter_map(|c| c.strip_prefix("proofcell="));
    bearer.is_some_and(|t| same(t, &state.token)) || cookies.any(|c| same(c, &state.cookie))
}

#[derive(Deserialize)]
struct Login {
    token: String,
}

async fn protect(State(state): State<Shared>, request: Request, next: Next) -> Response {
    if !is_ours(&request, state.port) {
        return ApiError(
            StatusCode::FORBIDDEN,
            "Requests from other sites are refused".into(),
        )
        .into_response();
    }
    if !is_api(&request)
        && let Ok(Query(login)) = Query::<Login>::try_from_uri(request.uri())
        && same(&login.token, &state.token)
    {
        // Browsers share cookies between all ports of a host, so on `localhost` every other
        // local app would see ours. A host name of our own keeps it private.
        let own_host = format!("{UI_HOST}:{}", state.port);
        if request
            .headers()
            .get(header::HOST)
            .is_none_or(|h| h != own_host.as_str())
        {
            return Redirect::to(&format!("http://{own_host}/?token={}", login.token))
                .into_response();
        }
        // Back to the start without the token, so it stays out of the history.
        let cookie = format!(
            "proofcell={}; HttpOnly; SameSite=Strict; Path=/",
            state.cookie
        );
        return ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response();
    }
    if is_api(&request) && !is_known(request.headers(), &state) {
        let message = "Open Proofcell with the link it printed when it started";
        return ApiError(StatusCode::UNAUTHORIZED, message.into()).into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.entry(header::CONTENT_SECURITY_POLICY).or_insert(HeaderValue::from_static(
        "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; worker-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
    ));
    response
}

async fn health(State(s): State<Shared>) -> Json<Value> {
    let docker = s.engine.docker_version().await;
    Json(json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "docker": docker.is_some(),
        "docker_version": docker,
        "kill_switch": s.guard.is_killed(),
    }))
}

async fn stats(State(s): State<Shared>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({
        "projects": s.store.projects().await?.len(),
        "sessions": s.store.session_count().await?,
        "findings": s.store.open_counts().await?,
        "recent_sessions": s.store.sessions(None, 8).await?,
    })))
}

#[derive(Deserialize)]
struct PathQuery {
    path: Option<String>,
}

#[derive(Serialize)]
struct Dir {
    name: String,
    path: String,
    is_project: bool,
}

async fn browse(Query(q): Query<PathQuery>) -> ApiResult<Json<Value>> {
    let path = match q.path.filter(|p| !p.trim().is_empty()) {
        Some(p) => import::local_path(&p).map_err(bad)?,
        None => std::env::home_dir().ok_or_else(|| missing("Home folder"))?,
    };
    let listed = tokio::task::spawn_blocking(move || {
        let mut dirs: Vec<Dir> = std::fs::read_dir(&path)
            .map_err(|e| bad(format!("Cannot open {}: {e}", path.display())))?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let hidden = name.starts_with(['.', '$']) || name == "node_modules";
                (!hidden).then(|| Dir {
                    is_project: import::looks_like_a_project(&e.path()),
                    path: e.path().to_string_lossy().into_owned(),
                    name,
                })
            })
            .collect();
        dirs.sort_by_key(|d| d.name.to_lowercase());
        let roots: Vec<String> = if cfg!(windows) {
            ('A'..='Z')
                .map(|c| format!("{c}:\\"))
                .filter(|r| Path::new(r).is_dir())
                .collect()
        } else {
            vec!["/".into()]
        };
        Ok::<_, ApiError>(json!({
            "path": path.to_string_lossy(),
            "parent": path.parent().map(|p| p.to_string_lossy()),
            "roots": roots,
            "dirs": dirs,
        }))
    });
    Ok(Json(listed.await.map_err(bad)??))
}

pub(crate) async fn find_project(s: &Shared, id: Uuid) -> ApiResult<Project> {
    s.store.project(id).await?.ok_or_else(|| missing("Project"))
}

async fn find_session(s: &Shared, id: Uuid) -> ApiResult<Session> {
    s.store.session(id).await?.ok_or_else(|| missing("Session"))
}

async fn projects(State(s): State<Shared>) -> ApiResult<Json<Vec<Project>>> {
    Ok(Json(s.store.projects().await?))
}

async fn project(State(s): State<Shared>, UrlPath(id): UrlPath<Uuid>) -> ApiResult<Json<Project>> {
    Ok(Json(find_project(&s, id).await?))
}

#[derive(Deserialize)]
struct NewProject {
    path: String,
    name: Option<String>,
}

const SETTINGS_FILE: &str = "proofcell.json";
const MAX_SETTINGS: usize = 256 * 1024;

/// Where the settings a user saved in Proofcell are kept. They take the place of the
/// project's own `proofcell.json` in every copy, so the original needs no change.
fn settings_key(project: Uuid) -> String {
    format!("project_settings:{project}")
}

/// Copies `source` into a new workspace.
async fn load(
    s: &Shared,
    source: PathBuf,
    mut project: Project,
    settings: Option<String>,
) -> ApiResult<Project> {
    project.copied_at = Some(Utc::now());
    let data = s.data_dir.clone();
    let copy = move |to: &Path| import::copy(&source, to, &data);
    load_with(s, project, settings, copy).await
}

/// Fills and analyzes a new workspace folder. Leaves nothing behind on failure.
async fn load_with(
    s: &Shared,
    mut project: Project,
    settings: Option<String>,
    copy: impl FnOnce(&Path) -> anyhow::Result<Vec<String>> + Send + 'static,
) -> ApiResult<Project> {
    let dest = s
        .data_dir
        .join("workspaces")
        .join(Uuid::new_v4().to_string());
    project.workspace_path = dest.to_string_lossy().into_owned();
    let to = dest.clone();
    let copied = tokio::task::spawn_blocking(move || {
        let notes = copy(&to)?;
        if let Some(text) = settings {
            std::fs::write(to.join(SETTINGS_FILE), text)?;
        }
        anyhow::Ok(notes)
    })
    .await;
    let loaded = async {
        project.notes = copied.map_err(bad)?.map_err(bad)?;
        let copy = dest.clone();
        let stack = tokio::task::spawn_blocking(move || pc_analyzer::stack(&copy)).await;
        project.stack = stack.map_err(bad)?.unwrap_or_default();
        let found = s.endpoints(&project).await.map_err(bad)?;
        project.endpoint_count = u32::try_from(found.len()).unwrap_or(u32::MAX);
        s.store.save_project(&project).await?;
        Ok(())
    };
    if let Err(e) = loaded.await {
        let _ = tokio::fs::remove_dir_all(&dest).await;
        return Err(e);
    }
    Ok(project)
}

async fn add_project(
    State(s): State<Shared>,
    Json(body): Json<NewProject>,
) -> ApiResult<Json<Project>> {
    let source = import::check_source(&body.path, &s.data_dir).map_err(bad)?;
    let folder = source.file_name().map(|n| n.to_string_lossy().into_owned());
    let name = body
        .name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .or(folder);
    let project = Project {
        id: Uuid::new_v4(),
        name: name.unwrap_or_else(|| "project".into()),
        source_path: source.to_string_lossy().into_owned(),
        workspace_path: String::new(),
        created_at: Utc::now(),
        copied_at: None,
        stack: Default::default(),
        endpoint_count: 0,
        notes: vec![],
    };
    Ok(Json(load(&s, source, project, None).await?))
}

async fn sync_project(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
) -> ApiResult<Json<Project>> {
    copy_again(s, id, true).await
}

async fn copy_again(s: Shared, id: Uuid, keep_settings: bool) -> ApiResult<Json<Project>> {
    // A task of its own: a client that hangs up must not end this halfway.
    tokio::spawn(async move {
        let _change = s.change_project(id).ok_or_else(in_use)?;
        let project = find_project(&s, id).await?;
        let source = import::check_source(&project.source_path, &s.data_dir).map_err(bad)?;
        let old = project.workspace_path.clone();
        let settings = match keep_settings {
            true => s.store.get(&settings_key(id)).await?,
            false => None,
        };
        let project = load(&s, source, project, settings).await?;
        if !keep_settings {
            s.store.unset(&settings_key(id)).await?;
        }
        drop_workspace(&s, &old).await;
        Ok(Json(project))
    })
    .await
    .map_err(bad)?
}

async fn settings(State(s): State<Shared>, UrlPath(id): UrlPath<Uuid>) -> ApiResult<Json<Value>> {
    let _hold = s.use_project(id).ok_or_else(in_use)?;
    let project = find_project(&s, id).await?;
    let saved = s.store.get(&settings_key(id)).await?;
    let text = settings_text(&project).await?;
    Ok(Json(json!({ "text": text, "saved": saved.is_some() })))
}

/// The `proofcell.json` in use. The caller holds the project.
pub(crate) async fn settings_text(project: &Project) -> ApiResult<Option<String>> {
    let file = Path::new(&project.workspace_path).join(SETTINGS_FILE);
    match tokio::fs::read_to_string(&file).await {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(bad(format!("Cannot read {SETTINGS_FILE}: {e}"))),
    }
}

#[derive(Deserialize)]
struct NewSettings {
    text: String,
}

async fn save_settings(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    Json(NewSettings { text }): Json<NewSettings>,
) -> ApiResult<Json<Project>> {
    check_size(&text)?;
    tokio::spawn(async move {
        let _change = s.change_project(id).ok_or_else(in_use)?;
        let project = find_project(&s, id).await?;
        Ok(Json(change_settings(&s, project, text).await?))
    })
    .await
    .map_err(bad)?
}

/// Before anything is changed or noted.
pub(crate) fn check_size(settings: &str) -> ApiResult<()> {
    match settings.len() > MAX_SETTINGS {
        true => Err(bad("These settings are over 256 KB")),
        false => Ok(()),
    }
}

/// Uses `text` for this and every later copy of the project, or changes nothing if it is not
/// valid. The caller has the project to itself.
pub(crate) async fn change_settings(
    s: &Shared,
    project: Project,
    text: String,
) -> ApiResult<Project> {
    let old = project.workspace_path.clone();
    // From our own copy: saving settings must not pick up other changes to the project.
    let (from, notes) = (PathBuf::from(&old), project.notes.clone());
    let copy = move |to: &Path| import::copy_workspace(&from, to).map(|()| notes);
    let project = load_with(s, project, Some(text.clone()), copy).await?;
    s.store.set(&settings_key(project.id), &text).await?;
    drop_workspace(s, &old).await;
    Ok(project)
}

/// Back to the project's own file, which only the original folder still has.
async fn drop_settings(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
) -> ApiResult<Json<Project>> {
    copy_again(s, id, false).await
}

pub(crate) fn in_use() -> ApiError {
    conflict(
        "This project is in use by a run, replay, scan or copy. Wait for it or cancel it first.",
    )
}

/// Deletes one of our own copies, and refuses any other path.
async fn drop_workspace(s: &Shared, path: &str) {
    s.forget_workspace(path);
    let path = Path::new(path);
    if path.parent() == Some(&s.data_dir.join("workspaces"))
        && let Err(e) = tokio::fs::remove_dir_all(path).await
    {
        tracing::warn!("could not remove {}: {e}", path.display());
    }
}

async fn delete_project(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
) -> ApiResult<StatusCode> {
    let _change = s.change_project(id).ok_or_else(in_use)?;
    let project = find_project(&s, id).await?;
    s.store.delete_project(id).await?;
    s.store.unset(&settings_key(id)).await?;
    drop_workspace(&s, &project.workspace_path).await;
    if s.engine.docker_version().await.is_some() {
        match s.engine.remove_images(id).await {
            Ok(n) => tracing::info!("removed {n} images of project {id}"),
            Err(e) => tracing::warn!("could not remove the images of project {id}: {e:#}"),
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn tree(State(s): State<Shared>, UrlPath(id): UrlPath<Uuid>) -> ApiResult<Json<Vec<Value>>> {
    let root = PathBuf::from(find_project(&s, id).await?.workspace_path);
    let list = tokio::task::spawn_blocking(move || {
        ignore::WalkBuilder::new(&root)
            .standard_filters(false)
            .sort_by_file_name(std::cmp::Ord::cmp)
            .build()
            .flatten()
            .filter(|e| e.depth() > 0)
            .map(|e| {
                let rel = e.path().strip_prefix(&root).unwrap_or(e.path());
                json!({
                    "path": rel.to_string_lossy().replace('\\', "/"),
                    "dir": e.file_type().is_some_and(|t| t.is_dir()),
                    "size": e.metadata().map_or(0, |m| m.len()),
                })
            })
            .collect()
    });
    Ok(Json(list.await.map_err(bad)?))
}

async fn file(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    Query(q): Query<PathQuery>,
) -> ApiResult<Json<Value>> {
    let root = PathBuf::from(find_project(&s, id).await?.workspace_path);
    let path = q.path.unwrap_or_default();
    // Only plain names below the workspace: no `..`, no drive, no root.
    let plain = Path::new(&path)
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    if path.is_empty() || !plain || path.contains(':') {
        return Err(bad("That is not a path inside the project"));
    }
    let full = root.join(&path);
    let meta = tokio::fs::symlink_metadata(&full)
        .await
        .map_err(|_| missing("File"))?;
    if !meta.is_file() {
        return Err(missing("File"));
    }
    if meta.len() > 1024 * 1024 {
        return Err(ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            "This file is over 1 MB".into(),
        ));
    }
    let bytes = tokio::fs::read(&full).await.map_err(bad)?;
    let content = String::from_utf8(bytes).map_err(|_| {
        ApiError(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "This is not a text file".into(),
        )
    })?;
    Ok(Json(json!({ "path": path, "content": content })))
}

async fn config(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
) -> ApiResult<Json<pc_core::ProjectConfig>> {
    let project = find_project(&s, id).await?;
    Ok(Json(
        s.engine
            .config(Path::new(&project.workspace_path))
            .map_err(bad)?,
    ))
}

async fn endpoints(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
) -> ApiResult<Json<Vec<Endpoint>>> {
    let project = find_project(&s, id).await?;
    Ok(Json(s.endpoints(&project).await?.to_vec()))
}

#[derive(Deserialize)]
struct GraphQuery {
    endpoint: String,
}

async fn graph(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    Query(q): Query<GraphQuery>,
) -> ApiResult<Json<pc_core::DependencyGraph>> {
    let project = find_project(&s, id).await?;
    let endpoint = s
        .endpoints(&project)
        .await?
        .iter()
        .find(|e| e.id == q.endpoint)
        .cloned()
        .ok_or_else(|| missing("Endpoint"))?;
    let graph = s.graph(&project, endpoint).await?;
    Ok(Json(graph.as_ref().clone()))
}

async fn scan(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
) -> ApiResult<Json<Vec<Finding>>> {
    let hold = s.use_project(id).ok_or_else(in_use)?;
    let _until_saved = s.use_project(id).ok_or_else(in_use)?;
    let project = find_project(&s, id).await?;
    let stack = project.stack;
    let Scanned { mut scan, gap } = scan_alone(&s, project, hold).await?;
    let previous = if gap.is_some() || !scan.skipped.is_empty() {
        s.store.findings(Some(id), None).await?
    } else {
        vec![]
    };
    let is_new = |scan: &StaticScan, finding: &Finding| {
        let same = |f: &Finding| f.fingerprint == finding.fingerprint;
        !scan.findings.iter().any(same)
    };
    if let Some(gap) = &gap {
        // Nobody looked for these again, so they stay.
        for old in &previous {
            if old.session_id.is_none()
                && old.tool.as_deref() == Some(SEMGREP)
                && is_new(&scan, old)
            {
                scan.findings.push(old.clone());
            }
        }
        scan.findings.push(without_semgrep(id, stack, gap));
    }
    let complete = scan.skipped.is_empty();
    if !complete {
        // A file this scan could not (fully) read must not read as clean: do
        // not wipe out whatever a previous, complete scan found there.
        tracing::warn!(
            project = %id,
            skipped = ?scan.skipped,
            "static scan did not fully cover every file; keeping prior findings for those files",
        );
        let skipped_files: HashSet<&str> = scan.skipped.iter().map(|(f, _)| f.as_str()).collect();
        for old in previous {
            if old.session_id.is_none()
                && old
                    .file
                    .as_deref()
                    .is_some_and(|f| skipped_files.contains(f))
                && is_new(&scan, &old)
            {
                scan.findings.push(old);
            }
        }
        // Said where the results are, not only in the server's log.
        let gaps = scan.skipped.iter().map(|(f, why)| not_analyzed(id, f, why));
        let gaps: Vec<Finding> = gaps.filter(|gap| is_new(&scan, gap)).collect();
        scan.findings.extend(gaps);
    }
    s.store
        .replace_scan(id, &scan.findings, complete, gap.is_none())
        .await?;
    // Read back, so the order is the same as everywhere else.
    let all = s.store.findings(Some(id), None).await?;
    Ok(Json(
        all.into_iter().filter(|f| f.session_id.is_none()).collect(),
    ))
}

/// A gap in the scan, shown among its results: "nothing found" must never mean "not read".
fn not_analyzed(project_id: Uuid, file: &str, why: &str) -> Finding {
    let rule = "static.coverage";
    Finding {
        id: Uuid::new_v4(),
        project_id,
        session_id: None,
        source: FindingSource::Static,
        tool: None,
        rule_id: rule.into(),
        title: "This file could not be fully analyzed".into(),
        severity: pc_core::Severity::Info,
        confidence: pc_core::Confidence::High,
        cwe: "CWE-1059".into(),
        file: Some(file.into()),
        line: None,
        endpoint_id: None,
        param: None,
        fingerprint: Finding::fingerprint_of(&[rule, file]),
        description: format!("Not fully analyzed: {why}. Problems in this file can go unnoticed."),
        evidence: pc_core::Evidence::default(),
        recommendation: "Review this file by hand, or split it up and scan again.".into(),
    }
}

/// The same for a scan that Semgrep had no part in.
fn without_semgrep(project_id: Uuid, stack: Stack, gap: &Gap) -> Finding {
    let base = not_analyzed(project_id, "", gap.why());
    Finding {
        title: "Semgrep did not check this project".into(),
        file: None,
        fingerprint: Finding::fingerprint_of(&[&base.rule_id, SEMGREP]),
        description: format!(
            "Semgrep had no part in this scan: {}. {}",
            gap.why(),
            match stack {
                Stack::Express => {
                    "The findings are those of Proofcell's own analysis; what only Semgrep would \
                     find is missing."
                }
                Stack::Fastapi => {
                    "Python code is read by Semgrep alone, so the source of this project was not \
                     checked."
                }
            }
        ),
        recommendation: match gap {
            Gap::NotRun(_) => "Start Docker Desktop, install Semgrep in Proofcell and scan again.",
            Gap::Failed(_) => "Scan again. If it keeps failing, review the source by hand.",
        }
        .into(),
        ..base
    }
}

#[derive(Deserialize)]
struct Scope {
    project: Option<Uuid>,
    session: Option<Uuid>,
}

async fn sessions(
    State(s): State<Shared>,
    Query(q): Query<Scope>,
) -> ApiResult<Json<Vec<Session>>> {
    Ok(Json(s.store.sessions(q.project, 500).await?))
}

#[derive(Deserialize)]
struct NewSession {
    project_id: Uuid,
    endpoint_id: String,
    suites: Vec<Suite>,
}

async fn add_session(
    State(s): State<Shared>,
    Json(body): Json<NewSession>,
) -> ApiResult<Json<Session>> {
    if s.guard.is_killed() {
        return Err(conflict(
            "The kill switch is on. Turn it off to start a run.",
        ));
    }
    let hold = s.use_project(body.project_id).ok_or_else(in_use)?;
    let project = find_project(&s, body.project_id).await?;
    if !s
        .endpoints(&project)
        .await?
        .iter()
        .any(|e| e.id == body.endpoint_id)
    {
        return Err(missing("Endpoint"));
    }
    let suites: Vec<Suite> = Suite::ALL
        .into_iter()
        .filter(|suite| body.suites.contains(suite))
        .collect();
    if suites.is_empty() {
        return Err(bad("Pick at least one test suite"));
    }
    let session = Session {
        id: Uuid::new_v4(),
        project_id: project.id,
        endpoint_id: body.endpoint_id,
        status: SessionStatus::Queued,
        suites,
        created_at: Utc::now(),
        finished_at: None,
        error: None,
        warnings: vec![],
        counts: SeverityCounts::default(),
        checks: None,
    };
    run::start(&s, session.clone(), project, hold).await?;
    Ok(Json(session))
}

async fn session(State(s): State<Shared>, UrlPath(id): UrlPath<Uuid>) -> ApiResult<Json<Session>> {
    Ok(Json(find_session(&s, id).await?))
}

async fn cancel(State(s): State<Shared>, UrlPath(id): UrlPath<Uuid>) -> ApiResult<Json<Session>> {
    let session = find_session(&s, id).await?;
    if !s.cancel_run(id) {
        return Err(conflict("This run has already ended"));
    }
    Ok(Json(session))
}

/// The data of every event of one kind, parsed.
async fn data<T: DeserializeOwned>(s: &Shared, id: Uuid, kind: EventKind) -> ApiResult<Vec<T>> {
    s.store
        .events_of_kind(id, kind)
        .await?
        .into_iter()
        .map(|e| serde_json::from_value(e.data).map_err(|e| ApiError::from(anyhow::Error::from(e))))
        .collect()
}

async fn build_result(s: &Shared, id: Uuid) -> ApiResult<SessionResult> {
    let session = find_session(s, id).await?;
    let project = find_project(s, session.project_id).await?;
    let statuses: Vec<Value> = data(s, id, EventKind::Status).await?;
    let endpoint = statuses
        .iter()
        .find_map(|d| d.get("endpoint").cloned())
        .and_then(|e| serde_json::from_value(e).ok());
    let matrix: Vec<AuthzMatrix> = data(s, id, EventKind::Matrix).await?;
    let checks: Vec<CheckResult> = data(s, id, EventKind::Check).await?;
    Ok(SessionResult {
        project_name: project.name,
        endpoint,
        graph: data(s, id, EventKind::Graph).await?.pop(),
        sandbox: data(s, id, EventKind::Sandbox).await?.pop(),
        checks,
        matrix: matrix.into_iter().next_back(),
        findings: s.store.findings(None, Some(id)).await?,
        request_count: s.store.event_count(id, EventKind::Request).await?,
        session,
    })
}

async fn result(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
) -> ApiResult<Json<SessionResult>> {
    Ok(Json(build_result(&s, id).await?))
}

#[derive(Deserialize)]
struct DiffQuery {
    before: Option<Uuid>,
}

async fn diff(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    Query(q): Query<DiffQuery>,
) -> ApiResult<Json<SessionDiff>> {
    let after = build_result(&s, id).await?;
    let before = match q.before {
        Some(other) => find_session(&s, other).await?,
        None => s
            .store
            .previous_session(&after.session)
            .await?
            .ok_or_else(|| missing("An earlier completed run of this endpoint"))?,
    };
    let same = before.project_id == after.session.project_id
        && before.endpoint_id == after.session.endpoint_id;
    if !same {
        return Err(bad("Only two runs of the same endpoint can be compared"));
    }
    let old = s.store.findings(None, Some(before.id)).await?;
    Ok(Json(compare(before, old, after)))
}

fn compare(before: Session, old: Vec<Finding>, after: SessionResult) -> SessionDiff {
    let prints = |list: &[Finding]| -> HashSet<String> {
        list.iter().map(|f| f.fingerprint.clone()).collect()
    };
    let (old_prints, new_prints) = (prints(&old), prints(&after.findings));
    let (remaining, new) = after
        .findings
        .into_iter()
        .partition(|f| old_prints.contains(&f.fingerprint));
    let (fixed, unverified) = old
        .into_iter()
        .filter(|f| !new_prints.contains(&f.fingerprint))
        .partition(|f| {
            after.session.status == SessionStatus::Completed
                && f.proven_gone(&before.suites, &after.session.suites, &after.checks)
        });
    SessionDiff {
        before,
        after: after.session,
        fixed,
        new,
        remaining,
        unverified,
    }
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: u64,
}

async fn events(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    Query(q): Query<After>,
) -> ApiResult<Json<Vec<pc_core::SessionEvent>>> {
    find_session(&s, id).await?;
    Ok(Json(s.store.events(id, q.after).await?))
}

/// Reads from the database and waits for more. The run only signals how far it has
/// stored, so a slow client can never miss or reorder events.
async fn stream(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    headers: HeaderMap,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    find_session(&s, id).await?;
    let last: u64 = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let watch = s.watch_run(id);
    let batches = futures_util::stream::unfold(
        (s, last, watch, false),
        move |(s, mut last, mut watch, over)| async move {
            if over {
                return None;
            }
            loop {
                if let Some(w) = watch.as_mut() {
                    w.borrow_and_update();
                }
                let batch = match s.store.events(id, last).await {
                    Ok(batch) => batch,
                    Err(e) => {
                        tracing::error!("event stream: {e:#}");
                        return None;
                    }
                };
                if let Some(newest) = batch.last() {
                    last = newest.seq;
                    let out: Vec<_> = batch
                        .iter()
                        .filter_map(|e| {
                            Event::default()
                                .id(e.seq.to_string())
                                .json_data(e)
                                .ok()
                                .map(Ok)
                        })
                        .collect();
                    return Some((futures_util::stream::iter(out), (s, last, watch, false)));
                }
                // Nothing new: wait, or stop if nothing can come any more.
                match watch.as_mut() {
                    Some(w) => {
                        if w.changed().await.is_err() {
                            watch = None;
                        }
                    }
                    None => return None,
                }
            }
        },
    );
    let stream = futures_util::StreamExt::flatten(batches);
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

#[derive(Deserialize)]
struct ReportQuery {
    #[serde(default)]
    format: Format,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum Format {
    #[default]
    Json,
    Md,
    Html,
}

async fn export(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    Query(q): Query<ReportQuery>,
) -> ApiResult<Response> {
    let result = build_result(&s, id).await?;
    let (kind, ext, body) = match q.format {
        Format::Json => {
            let text = serde_json::to_string_pretty(&result).map_err(anyhow::Error::from)?;
            ("application/json", "json", text)
        }
        Format::Md => (
            "text/markdown; charset=utf-8",
            "md",
            report::markdown(&result),
        ),
        Format::Html => ("text/html; charset=utf-8", "html", report::html(&result)),
    };
    let short = &id.to_string()[..8];
    let name = format!("attachment; filename=\"proofcell-{short}.{ext}\"");
    Ok((
        [
            (header::CONTENT_TYPE, kind.to_owned()),
            (header::CONTENT_DISPOSITION, name),
            // The report quotes hostile responses. Even if escaping failed, nothing could run.
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'unsafe-inline'".into(),
            ),
        ],
        body,
    )
        .into_response())
}

async fn findings(
    State(s): State<Shared>,
    Query(q): Query<Scope>,
) -> ApiResult<Json<Vec<Finding>>> {
    Ok(Json(match q.session {
        Some(session) => s.store.findings(q.project, Some(session)).await?,
        None => s.store.open_findings(q.project).await?,
    }))
}

async fn replay(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
) -> ApiResult<Json<run::Replay>> {
    if s.guard.is_killed() {
        return Err(conflict(
            "The kill switch is on. Turn it off to replay a finding.",
        ));
    }
    let finding = s
        .store
        .finding(id)
        .await?
        .ok_or_else(|| missing("Finding"))?;
    if finding.evidence.request.is_none() {
        return Err(bad("This finding has no request to replay"));
    }
    let hold = s.use_project(finding.project_id).ok_or_else(in_use)?;
    let project = find_project(&s, finding.project_id).await?;
    Ok(Json(run::replay(s, project, finding, hold).await?))
}

#[derive(Deserialize)]
struct Limit {
    limit: Option<usize>,
}

async fn audit(State(s): State<Shared>, Query(q): Query<Limit>) -> ApiResult<Json<Vec<Value>>> {
    let limit = q.limit.unwrap_or(200).min(5_000);
    let path = s.audit_path.clone();
    let lines = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<Value>> {
        let Ok(mut file) = std::fs::File::open(path) else {
            return Ok(vec![]);
        };
        // The log only grows, so read just its end.
        let start = file.metadata()?.len().saturating_sub(4 * 1024 * 1024);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        Ok(text
            .lines()
            .rev()
            .filter_map(|l| serde_json::from_str(l).ok())
            .take(limit)
            .collect())
    });
    Ok(Json(lines.await.map_err(bad)?.map_err(bad)?))
}

#[derive(Deserialize)]
struct Kill {
    engaged: bool,
}

async fn kill(State(s): State<Shared>, Json(body): Json<Kill>) -> ApiResult<Json<Value>> {
    if body.engaged {
        // Stop first, remember second: a database error must not keep things running.
        s.guard.engage_kill_switch();
        s.cancel_all();
        s.store.set(KILL_SETTING, "on").await?;
        // Every run removes its own sandbox. Give them a moment, then sweep.
        for _ in 0..60 {
            if !s.has_runs() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if s.engine.docker_version().await.is_some() {
            s.engine.cleanup_orphans().await?;
        }
    } else {
        s.guard.release_kill_switch().map_err(anyhow::Error::from)?;
        s.store.set(KILL_SETTING, "off").await?;
    }
    Ok(Json(json!({ "kill_switch": s.guard.is_killed() })))
}
