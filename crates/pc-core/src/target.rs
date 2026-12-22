//! The only way to send test traffic. A request carries a path, never a host,
//! so scanners cannot aim at anything except the sandbox behind the `Target`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct HttpRequest {
    pub method: String,
    /// Path and query, already percent-encoded, starting with `/`.
    pub path: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct HttpResponse {
    pub status: u16,
    /// Lower-case names. Repeated headers are joined with `, ` (`set-cookie` with newlines).
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Cut at 256 KiB; `truncated` says so.
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub duration_ms: u64,
}

/// A fake secret the sandbox planted. Seeing `value` in a response, a log line or a
/// callback proves a leak, because it exists nowhere else.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct Canary {
    pub kind: CanaryKind,
    /// Env var name or absolute path inside the container.
    pub location: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CanaryKind {
    Env,
    File,
}

/// A request the application itself made to the sandbox's callback listener.
/// Proves server-side request forgery or command execution without guessing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct Callback {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

#[derive(Debug, thiserror::Error)]
pub enum TargetError {
    #[error("request timed out")]
    Timeout,
    #[error("sandbox is not reachable: {0}")]
    Unreachable(String),
    #[error(transparent)]
    Refused(#[from] crate::GuardError),
    #[error("{0}")]
    Other(String),
}

#[async_trait]
pub trait Target: Send + Sync {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TargetError>;

    /// Application log lines written since the previous call.
    async fn drain_logs(&self) -> Vec<String>;

    /// Fake secrets planted in this sandbox.
    fn canaries(&self) -> Vec<Canary>;

    /// Base URL of the callback listener as seen by the application, without a
    /// trailing slash, e.g. `http://callback.proofcell:9000`. `None` if unsupported.
    fn callback_url(&self) -> Option<String>;

    /// Callbacks received since the previous call.
    async fn drain_callbacks(&self) -> Vec<Callback>;
}
