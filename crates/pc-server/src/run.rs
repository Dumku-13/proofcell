//! The life of one session: analyze, build, test, tear down. Whatever happens in
//! between, the sandbox is destroyed and the session reaches a final status.

use crate::engine::{DynamicRun, SandboxRequest};
use crate::semgrep::{Gap, Scanned, scan_in_run};
use crate::state::{ActiveRun, Shared};
use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use pc_core::{
    CheckCounts, CheckOutcome, CheckResult, EventKind, EventSink, Finding, HttpRequest,
    HttpResponse, Project, SandboxState, Session, SessionEvent, SessionStatus, SeverityCounts,
    Suite,
};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{OwnedRwLockReadGuard, mpsc, watch};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const MAX_LOG_LINES: u32 = 5_000;
const MAX_LOG_CHARS: usize = 4_000;
/// Findings keep full evidence; the event log keeps enough to read along.
const MAX_EVENT_BODY: usize = 16 * 1024;

/// Numbers events and hands them to the writer task.
struct SessionSink {
    session_id: Uuid,
    log_lines: AtomicU32,
    /// The image is built and the app is being started.
    starting: watch::Sender<bool>,
    inner: Mutex<Queue>,
}

struct Queue {
    last_seq: u64,
    counts: SeverityCounts,
    outcomes: CheckCounts,
    /// Suites that reported at least one check.
    checked: Vec<Suite>,
    /// Why part of the results is not in the database, if that happened.
    lost: Option<String>,
    /// `None` once the session is over; later events are dropped.
    sender: Option<mpsc::UnboundedSender<SessionEvent>>,
}

impl SessionSink {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn push(&self, kind: EventKind, data: Value) {
        // Number and queue under one lock, so events are stored in order.
        let mut queue = self.queue();
        queue.last_seq += 1;
        if kind == EventKind::Finding
            && let Ok(severity) = serde_json::from_value(data["severity"].clone())
        {
            queue.counts.add(severity);
        }
        if kind == EventKind::Check
            && let Ok(suite) = serde_json::from_value(data["suite"].clone())
        {
            queue.checked.push(suite);
        }
        if kind == EventKind::Check
            && let Ok(outcome) = serde_json::from_value(data["outcome"].clone())
        {
            queue.outcomes.add(outcome);
        }
        let event = SessionEvent {
            seq: queue.last_seq,
            session_id: self.session_id,
            ts: Utc::now(),
            kind,
            data,
        };
        if let Some(sender) = &queue.sender {
            let _ = sender.send(event);
        }
    }
}

fn clip(text: &str, max: usize) -> Option<&str> {
    (text.len() > max).then(|| &text[..text.floor_char_boundary(max)])
}

impl EventSink for SessionSink {
    fn emit(&self, kind: EventKind, mut data: Value) {
        match kind {
            EventKind::Log => {
                match self.log_lines.fetch_add(1, Ordering::Relaxed) {
                    n if n < MAX_LOG_LINES => {}
                    MAX_LOG_LINES => {
                        let line = format!("Log cut after {MAX_LOG_LINES} lines");
                        return self.push(kind, json!({ "stream": "system", "line": line }));
                    }
                    _ => return,
                }
                if let Some(cut) = data["line"].as_str().and_then(|l| clip(l, MAX_LOG_CHARS)) {
                    data["line"] = format!("{cut}…").into();
                }
            }
            EventKind::Response => {
                let body = data["response"]["body"].as_str();
                if let Some(cut) = body
                    .and_then(|b| clip(b, MAX_EVENT_BODY))
                    .map(str::to_owned)
                {
                    data["response"]["body"] = cut.into();
                    data["response"]["truncated"] = true.into();
                }
            }
            EventKind::Sandbox if data["state"] == json!(SandboxState::Starting) => {
                self.starting.send_replace(true);
            }
            _ => {}
        }
        self.push(kind, data);
    }
}

/// Stores events in batches, and findings in their own table as they arrive, so a
/// cancelled run keeps what it already proved.
async fn write_events(
    state: Shared,
    sink: Arc<SessionSink>,
    mut queue: mpsc::UnboundedReceiver<SessionEvent>,
    stored: watch::Sender<u64>,
) {
    let mut batch = Vec::new();
    while queue.recv_many(&mut batch, 256).await > 0 {
        let findings: serde_json::Result<Vec<Finding>> = batch
            .iter()
            .filter(|e| e.kind == EventKind::Finding)
            .map(|e| serde_json::from_value(e.data.clone()))
            .collect();
        let findings = match findings {
            Ok(list) => retry(|| state.store.add_findings(&list)).await,
            Err(e) => Err(e.into()),
        };
        let events = retry(|| state.store.add_events(&batch)).await;
        if let Err(e) = findings.and(events) {
            tracing::error!("could not store results: {e:#}");
            sink.queue().lost.get_or_insert(format!("{e:#}"));
        }
        if let Some(last) = batch.last() {
            stored.send_replace(last.seq);
        }
        batch.clear();
    }
}

/// The database may be locked or the disk full for a moment.
async fn retry<F: Future<Output = Result<()>>>(save: impl Fn() -> F) -> Result<()> {
    for _ in 0..2 {
        if save().await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    save().await
}

/// Queues a session and returns at once.
pub async fn start(
    state: &Shared,
    session: Session,
    project: Project,
    hold: OwnedRwLockReadGuard<()>,
) -> Result<()> {
    state.store.save_session(&session).await?;
    let (tx, rx) = mpsc::unbounded_channel();
    let (stored_tx, stored) = watch::channel(0);
    let cancel = CancellationToken::new();
    state.add_run(
        session.id,
        ActiveRun {
            hold,
            cancel: cancel.clone(),
            stored: stored.clone(),
        },
    );
    let sink = Arc::new(SessionSink {
        session_id: session.id,
        log_lines: AtomicU32::new(0),
        starting: watch::Sender::new(false),
        inner: Mutex::new(Queue {
            last_seq: 0,
            counts: SeverityCounts::default(),
            outcomes: CheckCounts::default(),
            checked: Vec::new(),
            lost: None,
            sender: Some(tx),
        }),
    });
    let writer = tokio::spawn(write_events(state.clone(), sink.clone(), rx, stored_tx));
    tokio::spawn(supervise(
        state.clone(),
        session,
        project,
        cancel,
        sink,
        stored,
        writer,
    ));
    Ok(())
}

async fn supervise(
    state: Shared,
    mut session: Session,
    project: Project,
    cancel: CancellationToken,
    sink: Arc<SessionSink>,
    mut stored: watch::Receiver<u64>,
    writer: tokio::task::JoinHandle<()>,
) {
    let id = session.id.to_string();
    sink.push(
        EventKind::Status,
        json!({ "status": SessionStatus::Queued }),
    );

    let slot = tokio::select! {
        slot = state.slots.acquire() => slot.ok(),
        () = cancel.cancelled() => None,
    };
    let mut left_behind = None;
    let result = if slot.is_some() {
        // A task of its own: a panic in analysis or a scanner must not skip cleanup.
        let mut work = tokio::spawn(work(state.clone(), session.clone(), project, sink.clone()));
        let result = tokio::select! {
            done = &mut work => done.unwrap_or_else(|e| Err(anyhow!("internal error: {e}"))),
            () = cancel.cancelled() => Err(anyhow!("cancelled")),
            () = tokio::time::sleep(state.run_timeout) => {
                Err(anyhow!("stopped after the {} minute limit", state.run_timeout.as_secs() / 60))
            }
        };
        stop(work).await;
        set_status(
            &state,
            &mut session,
            &sink,
            SessionStatus::Cleaning,
            json!({}),
        )
        .await;
        if let Err(e) = destroy(&state, &id).await {
            let message = format!("{e:#}");
            sink.emit(EventKind::Error, json!({ "message": message }));
            left_behind = Some(message);
        }
        result
    } else {
        Err(anyhow!("cancelled"))
    };
    drop(slot);

    // The verdict depends on whether everything so far is in the database.
    let last = sink.queue().last_seq;
    let _ = stored.wait_for(|seq| *seq >= last).await;
    let lost = sink.queue().lost.clone();

    session.finished_at = Some(Utc::now());
    let (status, stopped) = match result {
        _ if cancel.is_cancelled() => {
            let killed = state.guard.is_killed();
            let why = killed.then(|| "Stopped by the kill switch".to_owned());
            (SessionStatus::Cancelled, why)
        }
        Err(e) => (SessionStatus::Failed, Some(format!("{e:#}"))),
        Ok(()) if left_behind.is_some() || lost.is_some() => (SessionStatus::Failed, None),
        Ok(()) => (SessionStatus::Completed, None),
    };
    let lost = lost.map(|e| format!("part of the results could not be saved: {e}"));
    session.warnings = [left_behind, lost].into_iter().flatten().collect();
    session.error = stopped.or_else(|| {
        (status == SessionStatus::Failed)
            .then(|| "The tests ended, but the run was not closed properly".into())
    });
    session.status = status;
    session.counts = sink.queue().counts;
    session.checks = Some(sink.queue().outcomes);
    // Saved before the final event goes out: clients reload the session when they see it.
    if let Err(e) = state.store.save_session(&session).await {
        tracing::error!("could not store session {id}: {e:#}");
    }
    if status == SessionStatus::Completed
        && let Err(e) = close_findings(&state, &session).await
    {
        // They stay open, which is the safe side.
        tracing::error!("could not close findings after {id}: {e:#}");
    }
    sink.push(
        EventKind::Status,
        json!({ "status": status, "error": session.error, "warnings": session.warnings }),
    );
    // Close the queue even if some task still holds the sink, then wait for the rest.
    sink.queue().sender = None;
    let _ = writer.await;
    state.remove_run(session.id);
}

/// Closes the earlier findings that this run proves gone.
async fn close_findings(state: &Shared, session: &Session) -> Result<()> {
    let checks: Vec<CheckResult> = state
        .store
        .events_of_kind(session.id, EventKind::Check)
        .await?
        .into_iter()
        .map(|e| serde_json::from_value(e.data))
        .collect::<Result<_, _>>()?;
    state.store.resolve(session, &checks).await
}

/// Waits until an aborted task is really gone, or it could still create containers after
/// the cleanup.
pub(crate) async fn stop<T>(work: tokio::task::JoinHandle<T>) {
    if !work.is_finished() {
        work.abort();
        let _ = work.await;
    }
}

pub(crate) async fn destroy(state: &Shared, id: &str) -> Result<()> {
    state.guard.close(id);
    let mut last = None;
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        match state.engine.destroy(id).await {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("unknown"))).context("the sandbox could not be removed")
}

async fn set_status(
    state: &Shared,
    session: &mut Session,
    sink: &SessionSink,
    status: SessionStatus,
    mut data: Value,
) {
    session.status = status;
    if let Err(e) = state.store.save_session(session).await {
        tracing::error!("could not store session: {e:#}");
    }
    data["status"] = json!(status);
    sink.push(EventKind::Status, data);
}

async fn work(
    state: Shared,
    mut session: Session,
    project: Project,
    sink: Arc<SessionSink>,
) -> Result<()> {
    let root = PathBuf::from(&project.workspace_path);
    let endpoints = state.endpoints(&project).await?;
    let endpoint = endpoints
        .iter()
        .find(|e| e.id == session.endpoint_id)
        .cloned()
        .with_context(|| format!("{} is no longer in this project", session.endpoint_id))?;
    let about = json!({ "endpoint": endpoint });
    set_status(&state, &mut session, &sink, SessionStatus::Analyzing, about).await;

    let (engine, dir, ep) = (state.engine.clone(), root.clone(), endpoint.clone());
    let (graph, config, plan) = tokio::task::spawn_blocking(move || {
        anyhow::Ok((
            engine.trace(&dir, &ep)?,
            engine.config(&dir)?,
            engine.plan(&dir, &ep)?,
        ))
    })
    .await??;
    sink.emit(EventKind::Graph, serde_json::to_value(&graph)?);

    if session.suites.contains(&Suite::Static) {
        scan_files(&state, &session, &sink, &project, &endpoint.id, &graph).await?;
    }
    let dynamic: Vec<Suite> = session
        .suites
        .iter()
        .copied()
        .filter(|s| *s != Suite::Static)
        .collect();
    if dynamic.is_empty() {
        return Ok(());
    }
    if state.engine.docker_version().await.is_none() {
        bail!("Docker is not running. Start Docker Desktop and run this again.");
    }

    set_status(
        &state,
        &mut session,
        &sink,
        SessionStatus::Building,
        json!({}),
    )
    .await;
    let request = SandboxRequest {
        id: session.id.to_string(),
        project_id: project.id,
        root,
        config: config.clone(),
        plan,
    };
    let mut start = state
        .engine
        .start(request, state.guard.clone(), sink.clone());
    // An app that fails to start did not fail to build.
    let mut starting = sink.starting.subscribe();
    let early = tokio::select! {
        biased;
        target = &mut start => Some(target),
        _ = starting.wait_for(|starting| *starting) => None,
    };
    if *sink.starting.borrow() || early.as_ref().is_some_and(Result::is_ok) {
        let running = SessionStatus::Running;
        set_status(&state, &mut session, &sink, running, json!({})).await;
    }
    let target = match early {
        Some(target) => target?,
        None => start.await?,
    };
    set_status(
        &state,
        &mut session,
        &sink,
        SessionStatus::Testing,
        json!({}),
    )
    .await;
    state
        .engine
        .test(DynamicRun {
            project_id: project.id,
            session_id: session.id,
            endpoint: &endpoint,
            endpoints: &endpoints,
            config: &config,
            suites: &dynamic,
            target: target.as_ref(),
            sink: sink.as_ref(),
        })
        .await?;
    // A suite that says nothing must not look like one that found nothing.
    let checked = sink.queue().checked.clone();
    for suite in dynamic.into_iter().filter(|s| !checked.contains(s)) {
        let check = CheckResult {
            rule_id: serde_json::to_value(suite)?
                .as_str()
                .unwrap_or_default()
                .into(),
            title: "This suite".into(),
            suite,
            outcome: CheckOutcome::Skipped,
            requests: 0,
            note: Some("no check of this suite ran, so nothing was tested".into()),
            covered: vec![],
        };
        sink.emit(EventKind::Check, serde_json::to_value(&check)?);
    }
    Ok(())
}

const UNSURE: &str = "This file is loaded by code the endpoint uses, but no use of it by the endpoint was found, so the problem may belong to other routes.";

/// The white-box suite, limited to files this endpoint uses.
async fn scan_files(
    state: &Shared,
    session: &Session,
    sink: &Arc<SessionSink>,
    project: &Project,
    endpoint_id: &str,
    graph: &pc_core::DependencyGraph,
) -> Result<()> {
    let real = |n: &&pc_core::GraphNode| n.status == pc_core::NodeStatus::Real;
    // A file the app only loads in order to start serves other routes.
    let (others, own): (Vec<_>, Vec<_>) = graph
        .nodes
        .iter()
        .filter(real)
        .filter(|n| n.file.is_some())
        .partition(|n| n.used_by_endpoint == Some(false));
    let files: Vec<&str> = own.iter().filter_map(|n| n.file.as_deref()).collect();
    // Shown all the same, since a use can be missed, but not as if it were certain.
    let unsure: Vec<&str> = own
        .iter()
        .filter(|n| n.use_uncertain)
        .filter_map(|n| n.file.as_deref())
        .collect();
    let Scanned { scan, gap } = scan_in_run(state, project, session.id, sink.clone()).await?;
    // Informational notes are not failures.
    let (mut found, mut problems, mut maybe) = (0, 0, 0);
    // Files with a finding that is left out here, so this run cannot speak for them.
    let mut elsewhere = std::collections::HashSet::new();
    for mut finding in scan.findings {
        // A file can hold several routes. The scanner names the one a finding belongs to
        // when it knows.
        let ours = finding
            .endpoint_id
            .as_deref()
            .is_none_or(|e| e == endpoint_id);
        if ours && finding.file.as_deref().is_some_and(|f| files.contains(&f)) {
            finding.session_id = Some(session.id);
            finding
                .endpoint_id
                .get_or_insert_with(|| endpoint_id.to_owned());
            let problem = u32::from(finding.severity > pc_core::Severity::Info);
            if finding.file.as_deref().is_some_and(|f| unsure.contains(&f)) {
                finding.confidence = pc_core::Confidence::Low;
                let note = finding.evidence.note.get_or_insert_default();
                if !note.is_empty() {
                    note.push(' ');
                }
                note.push_str(UNSURE);
                maybe += problem;
            } else {
                problems += problem;
            }
            sink.emit(EventKind::Finding, serde_json::to_value(&finding)?);
            found += 1;
        } else {
            elsewhere.extend(finding.file);
        }
    }
    let used: std::collections::BTreeSet<&str> = files.iter().copied().collect();
    // Each once, also if both analyses read it.
    let read: std::collections::BTreeSet<&String> = scan
        .files_read
        .iter()
        .filter(|f| used.contains(f.as_str()))
        .collect();
    // A file that was left out, wherever it is, may be where bad input comes from.
    let mut covered = Vec::new();
    if scan.skipped.is_empty() {
        covered.extend(read.iter().map(|f| (*f).clone()));
        covered.retain(|f| !elsewhere.contains(f));
    }
    let read = read.len();
    // Skipped, only partly read, or never in the scanned set.
    let missed: Vec<String> = used
        .iter()
        .filter_map(|f| {
            let skipped = scan.skipped.iter().find(|(path, _)| path == f);
            let read = scan.files_read.iter().any(|r| r == f);
            match skipped {
                Some((_, reason)) => Some(format!("{f} ({reason})")),
                // Not every kind of data file is scanned, only those that can hold secrets.
                None if !read && !f.ends_with(".json") => {
                    Some(format!("{f} (not among the scanned files)"))
                }
                None => None,
            }
        })
        .collect();
    let check = |rule_id: &str, title: &str, outcome, note| CheckResult {
        rule_id: rule_id.into(),
        title: title.into(),
        suite: Suite::Static,
        outcome,
        requests: 0,
        note: Some(note),
        covered: vec![],
    };
    let doubt = match maybe {
        0 => String::new(),
        n => format!(", {n} of them in files the endpoint may not use"),
    };
    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let mut summary = format!(
        "{} read, {}{doubt}",
        count(read, "file"),
        count(found, "finding")
    );
    if found > 0 && problems == 0 && maybe == 0 {
        summary.push_str(", for information only");
    }
    let mut checks = vec![check(
        "static",
        "Source analysis of the files this endpoint uses",
        if problems > 0 {
            CheckOutcome::Failed
        } else if read == 0 || maybe > 0 {
            CheckOutcome::Inconclusive
        } else {
            CheckOutcome::Passed
        },
        match others.len() {
            0 => summary,
            n => format!(
                "{summary}. The app loads {n} more {} that this \
                 endpoint does not use; the source scan of the project covers the whole app",
                if n == 1 { "file" } else { "files" }
            ),
        },
    )];
    checks[0].covered = covered;
    if !missed.is_empty() {
        // Nothing found in a file that was not read proves nothing.
        checks.push(check(
            "static.coverage",
            "Files that could not be fully analyzed",
            CheckOutcome::Inconclusive,
            missed.join(", "),
        ));
    }
    if let Some(gap) = gap {
        checks.push(check(
            pc_core::SEMGREP_CHECK,
            "Second source analysis, by Semgrep",
            match gap {
                Gap::NotRun(_) => CheckOutcome::Skipped,
                Gap::Failed(_) => CheckOutcome::Inconclusive,
            },
            format!("Semgrep did not check these files: {}", gap.why()),
        ));
    }
    for check in checks {
        sink.emit(EventKind::Check, serde_json::to_value(&check)?);
    }
    Ok(())
}

#[derive(serde::Serialize)]
pub struct Replay {
    pub request: HttpRequest,
    pub response: HttpResponse,
    pub reproduced: Option<bool>,
}

/// Sends a finding's request again to a fresh sandbox. Runs as its own task, so a
/// client that hangs up cannot leave a sandbox behind.
pub async fn replay(
    state: Shared,
    project: Project,
    finding: Finding,
    hold: OwnedRwLockReadGuard<()>,
) -> Result<Replay> {
    let request = finding
        .evidence
        .request
        .clone()
        .context("This finding has no request to replay")?;
    let endpoint_id = finding
        .endpoint_id
        .clone()
        .context("This finding has no endpoint")?;
    let id = Uuid::new_v4();
    let cancel = CancellationToken::new();
    let (_keep, stored) = watch::channel(0);
    state.add_run(
        id,
        ActiveRun {
            hold,
            cancel: cancel.clone(),
            stored,
        },
    );
    tokio::spawn(async move {
        let inner = state.clone();
        // A task of its own, so that a panic cannot skip the cleanup below.
        let mut work = tokio::spawn(async move {
            let _slot = inner.slots.acquire().await?;
            let root = PathBuf::from(&project.workspace_path);
            let endpoints = inner.endpoints(&project).await?;
            let endpoint = endpoints
                .iter()
                .find(|e| e.id == endpoint_id)
                .cloned()
                .with_context(|| format!("{endpoint_id} is no longer in this project"))?;
            let (config, plan) = (
                inner.engine.config(&root)?,
                inner.engine.plan(&root, &endpoint)?,
            );
            let spec = SandboxRequest {
                id: id.to_string(),
                project_id: project.id,
                root,
                config,
                plan,
            };
            let sink = Arc::new(pc_core::NullSink);
            let target = inner.engine.start(spec, inner.guard.clone(), sink).await?;
            let response = target.send(&request).await?;
            let reproduced = inner.engine.reproduces(&finding, &response);
            anyhow::Ok(Replay {
                request,
                response,
                reproduced,
            })
        });
        let result = tokio::select! {
            done = &mut work => done.unwrap_or_else(|e| Err(anyhow!("internal error: {e}"))),
            () = cancel.cancelled() => Err(anyhow!("cancelled")),
            () = tokio::time::sleep(state.run_timeout) => Err(anyhow!("the replay took too long")),
        };
        stop(work).await;
        let cleaned = destroy(&state, &id.to_string()).await;
        state.remove_run(id);
        cleaned.and(result)
    })
    .await?
}
