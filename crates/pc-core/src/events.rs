use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

/// What happened in a session. The comment on each kind is the shape of `data`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum EventKind {
    /// `{ "status": SessionStatus }` (server)
    Status,
    /// `{ "stream": "build"|"app"|"system", "line": string }`
    Log,
    /// `DependencyGraph` (server, after analysis)
    Graph,
    /// `SandboxInfo`, sent again whenever it changes (sandbox)
    Sandbox,
    /// `SandboxMetrics`, about every two seconds while the app runs (sandbox)
    Metrics,
    /// `{ "n": number, "suite": Suite, "rule_id": string, "identity": Role|null, "request": HttpRequest }`
    Request,
    /// `{ "n": number, "response": HttpResponse }` or `{ "n": number, "error": string }`
    Response,
    /// `CheckResult` (scanners, one per check when it finishes)
    Check,
    /// `AuthzMatrix` (scanners)
    Matrix,
    /// `Finding`
    Finding,
    /// `{ "message": string }`
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionEvent {
    pub seq: u64,
    pub session_id: Uuid,
    pub ts: DateTime<Utc>,
    pub kind: EventKind,
    #[ts(type = "any")]
    pub data: serde_json::Value,
}

/// Where the sandbox and scanners report progress. The server adds `seq` and `ts`.
/// `emit` must not block: implementations queue.
pub trait EventSink: Send + Sync {
    fn emit(&self, kind: EventKind, data: serde_json::Value);

    fn log(&self, stream: &str, line: &str) {
        self.emit(
            EventKind::Log,
            serde_json::json!({ "stream": stream, "line": line }),
        );
    }
}

pub struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _: EventKind, _: serde_json::Value) {}
}

/// Keeps every event in memory. For tests.
#[derive(Default)]
pub struct MemorySink(std::sync::Mutex<Vec<(EventKind, serde_json::Value)>>);

impl MemorySink {
    pub fn events(&self) -> Vec<(EventKind, serde_json::Value)> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl EventSink for MemorySink {
    fn emit(&self, kind: EventKind, data: serde_json::Value) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((kind, data));
    }
}
