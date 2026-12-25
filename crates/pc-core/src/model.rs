use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;
use uuid::Uuid;

/// What a project is written with. It decides how the project is read, built and scanned.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Stack {
    /// Node with Express, in JavaScript or TypeScript.
    #[default]
    Express,
    /// Python with FastAPI.
    Fastapi,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    /// The user's original folder. Read only; never modified.
    pub source_path: String,
    /// Our private copy that analysis and sandboxes use.
    pub workspace_path: String,
    pub created_at: DateTime<Utc>,
    /// When the code was last copied from the original folder. Older results are about older
    /// code. `None` if that was before Proofcell recorded it.
    #[serde(default)]
    pub copied_at: Option<DateTime<Utc>>,
    /// Found when the code is copied, so it can change when the project is copied again.
    #[serde(default)]
    pub stack: Stack,
    pub endpoint_count: u32,
    /// What the import left out or could not do, in plain words for the user.
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct Endpoint {
    /// Stable across re-analysis: `"<METHOD> <path>"`.
    pub id: String,
    /// Upper-case HTTP method.
    pub method: String,
    /// Full mounted path with Express params, e.g. `/api/orders/:id`. The same for every
    /// stack: FastAPI's `/orders/{id}` is `/orders/:id`, and `{rest:path}` is `*rest`.
    pub path: String,
    /// Path relative to the project root, forward slashes.
    pub file: String,
    pub line: u32,
    /// Handler name if it has one.
    pub handler: Option<String>,
    /// Where the handler is written, when that is known. `file` and `line` are where
    /// the route is registered, often another file.
    #[serde(default)]
    pub handler_file: Option<String>,
    #[serde(default)]
    pub handler_line: Option<u32>,
    /// Middleware names applied to this route, outermost first.
    pub middlewares: Vec<String>,
    /// Inputs the handler reads, as far as analysis can tell.
    #[serde(default)]
    pub params: Vec<Param>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ParamLocation {
    Path,
    Query,
    Body,
    Header,
    Cookie,
    /// A file in a `multipart/form-data` upload. The value is the name the client gives it.
    File,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct Param {
    /// For nested body fields, dotted: `address.city`.
    pub name: String,
    pub location: ParamLocation,
    pub file: String,
    pub line: u32,
    /// A few values the source says the endpoint accepts, best first, e.g. from a comparison, a
    /// list or a validator. For forming an ordinary request; never a secret. Empty if unknown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub examples: Vec<String>,
    /// A body field that the endpoint takes from a form and not from JSON (FastAPI's `Form`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub form: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum NodeKind {
    Endpoint,
    File,
    Package,
    Env,
    Database,
    Service,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum NodeStatus {
    /// Runs in the sandbox as it is in the source.
    Real,
    /// Replaced by a stand-in or fake value.
    Mocked,
    /// Needed but could not be provided.
    Missing,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GraphNode {
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    pub status: NodeStatus,
    pub file: Option<String>,
    /// Why it has this status, shown to the user.
    pub note: Option<String>,
    /// Whether this endpoint uses it, through its handler or the middleware in front of
    /// it. `false` means the app only loads it in order to start. Absent where that is
    /// not told apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub used_by_endpoint: Option<bool>,
    /// Counted as used only because it is loaded by a file the endpoint uses: no use of it by
    /// name was found. Such a use can be missed, so its findings are shown, marked as unsure.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub use_uncertain: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
    /// `imports`, `reads`, `queries`, `handles`
    pub kind: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DependencyGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

/// Optional `proofcell.json` in an imported repository. Everything has a default.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct ProjectConfig {
    /// Entry file relative to the root, e.g. `server.js`. For FastAPI also the form uvicorn
    /// takes: `app.main:app`.
    pub entry: Option<String>,
    /// Port the app listens on inside the sandbox (default 3000, FastAPI 8000).
    pub port: Option<u16>,
    /// Fake values only.
    pub env: BTreeMap<String, String>,
    /// Identities for the authorization matrix.
    pub identities: Vec<Identity>,
    /// Least-privileged role that should reach an endpoint, by endpoint id. Overrides guessing.
    pub access: BTreeMap<String, Role>,
    /// A valid example request per endpoint id, so tests get past input checks.
    pub samples: BTreeMap<String, Sample>,
    /// Databases to run next to the app. Detected from the code when empty.
    pub services: Vec<ServiceSpec>,
    /// Files the app checks for but that a project without a build does not have. Each is
    /// created empty in the sandbox, unless the project has the real one: then that is copied.
    pub placeholders: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Sample {
    /// Route params by name.
    pub params: BTreeMap<String, String>,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    #[ts(type = "any")]
    pub body: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ServiceKind {
    Postgres,
    Mysql,
    Mongo,
    Redis,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ServiceSpec {
    pub kind: ServiceKind,
    /// Env var that receives the connection URL, e.g. `DATABASE_URL`.
    pub env: String,
    /// SQL or JS file with fake data, relative to the root.
    #[serde(default)]
    pub seed: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Role {
    Anonymous,
    User,
    Other,
    Admin,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Identity {
    pub role: Role,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Resource ids this identity owns, by route param name, e.g. `{"id": "1"}`.
    #[serde(default)]
    pub owns: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Suite {
    Injection,
    Validation,
    Authentication,
    Authorization,
    Canary,
    Static,
}

impl Suite {
    pub const ALL: [Suite; 6] = [
        Suite::Injection,
        Suite::Validation,
        Suite::Authentication,
        Suite::Authorization,
        Suite::Canary,
        Suite::Static,
    ];
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SessionStatus {
    Queued,
    Analyzing,
    Building,
    Running,
    Testing,
    Cleaning,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Session {
    pub id: Uuid,
    pub project_id: Uuid,
    pub endpoint_id: String,
    pub status: SessionStatus,
    pub suites: Vec<Suite>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    /// Why the run itself stopped.
    pub error: Option<String>,
    /// What else went wrong and needs attention whatever the status is, such as a sandbox
    /// that could not be removed.
    #[serde(default)]
    pub warnings: Vec<String>,
    pub counts: SeverityCounts,
    /// How the checks ended, set when the run is over. Missing for a run that is still going,
    /// was interrupted, or is from before this was kept: then nothing is known of them.
    #[serde(default)]
    pub checks: Option<CheckCounts>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct CheckCounts {
    pub passed: u32,
    pub failed: u32,
    pub inconclusive: u32,
    pub skipped: u32,
}

impl CheckCounts {
    pub fn add(&mut self, outcome: CheckOutcome) {
        match outcome {
            CheckOutcome::Passed => self.passed += 1,
            CheckOutcome::Failed => self.failed += 1,
            CheckOutcome::Inconclusive => self.inconclusive += 1,
            CheckOutcome::Skipped => self.skipped += 1,
        }
    }

    /// Most of the checks that ran could not tell, so the run is no clean result.
    pub fn mostly_unproven(&self) -> bool {
        self.inconclusive > self.passed + self.failed
    }
}

impl SessionStatus {
    pub fn is_final(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct SeverityCounts {
    pub critical: u32,
    pub high: u32,
    pub medium: u32,
    pub low: u32,
    pub info: u32,
}

impl SeverityCounts {
    pub fn add(&mut self, severity: Severity) {
        match severity {
            Severity::Critical => self.critical += 1,
            Severity::High => self.high += 1,
            Severity::Medium => self.medium += 1,
            Severity::Low => self.low += 1,
            Severity::Info => self.info += 1,
        }
    }
}

/// What a sandbox must contain for one endpoint. Made by the analyzer, used by the sandbox.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuildPlan {
    #[serde(default)]
    pub stack: Stack,
    /// The file that starts the app, relative to the root.
    pub entry: String,
    /// FastAPI: what uvicorn is told to serve, `module:variable`, e.g. `app.main:app`.
    #[serde(default)]
    pub asgi: Option<String>,
    /// Project files to copy in, relative to the root.
    pub files: Vec<String>,
    /// How many project files are left out.
    pub excluded: u32,
    /// Sibling route modules to replace with an empty router.
    pub stub_modules: Vec<String>,
    /// Files to create empty, because the project has none and `proofcell.json` asks for them.
    #[serde(default)]
    pub placeholders: Vec<String>,
    /// npm or PyPI packages the kept files need, by the name they are installed under.
    pub packages: Vec<String>,
    /// Packages the kept files import that are left out on purpose, each with why. The app
    /// may behave differently without them, so the sandbox says so in `mocked`.
    #[serde(default)]
    pub not_installed: BTreeMap<String, String>,
    /// Fake values for every variable the kept files read.
    pub env: BTreeMap<String, String>,
    pub services: Vec<ServiceSpec>,
}

/// How the sandbox was put together, for display and for the report.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SandboxInfo {
    pub id: String,
    pub state: SandboxState,
    pub image: String,
    pub network: String,
    /// Read back from Docker after creation, never assumed.
    pub internet_access: bool,
    pub user: String,
    pub memory_limit_bytes: u64,
    pub cpu_limit: f64,
    pub pids_limit: u32,
    pub read_only_root: bool,
    pub containers: Vec<SandboxContainer>,
    /// Source files copied in, and how many of the project's files were left out.
    pub files_included: u32,
    pub files_excluded: u32,
    /// Sibling route modules replaced by an empty router.
    pub stubbed: Vec<String>,
    /// Packages replaced by a stand-in and files created empty, each with why. They are not
    /// the originals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mocked: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SandboxState {
    Building,
    Starting,
    Ready,
    Destroyed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SandboxContainer {
    pub name: String,
    /// `app`, `gateway` or a service kind.
    pub role: String,
    pub image: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SandboxMetrics {
    pub cpu_percent: f64,
    pub memory_bytes: u64,
    pub pids: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CheckOutcome {
    /// Ran properly and found nothing.
    Passed,
    /// Produced at least one finding.
    Failed,
    /// Ran, but the result proves nothing either way. Never shown as a pass.
    Inconclusive,
    /// Did not run; `note` says why.
    Skipped,
}

/// An installed package, as the lockfile pins it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct Dependency {
    pub name: String,
    pub version: String,
    /// Named by the project itself (`package.json`, `requirements.txt`, `pyproject.toml`), not
    /// only pulled in by another package.
    pub direct: bool,
    /// Needed for development only.
    pub dev: bool,
    pub license: Option<String>,
}

/// A published vulnerability in one installed package.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Advisory {
    /// `GHSA-…` or `CVE-…`.
    pub id: String,
    pub aliases: Vec<String>,
    pub package: String,
    pub version: String,
    pub summary: String,
    /// `None` when the source gives no rating.
    pub severity: Option<Severity>,
    pub fixed_in: Vec<String>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DependencyReport {
    /// The file the list comes from; `None` if the project has no lockfile, so the exact
    /// versions are unknown and nothing can be checked.
    pub lockfile: Option<String>,
    pub packages: Vec<Dependency>,
    /// When the packages were last looked up; `None` means never, not "no problems".
    pub checked_at: Option<DateTime<Utc>>,
    /// Packages that could not be looked up, with the reason.
    pub not_checked: Vec<(String, String)>,
    pub advisories: Vec<Advisory>,
}

/// The outcome of one detector, so a report says what was tested, not only what was found.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CheckResult {
    pub rule_id: String,
    pub title: String,
    pub suite: Suite,
    pub outcome: CheckOutcome,
    pub requests: u32,
    pub note: Option<String>,
    /// What was really examined: input names, or files for source analysis. Only this can
    /// be called fixed when nothing is found.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub covered: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Access {
    Allow,
    Deny,
    Unknown,
}

/// One identity trying one resource.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MatrixCell {
    pub identity: Role,
    /// Whose resource was requested; `None` when the route has no owner param.
    pub resource_owner: Option<Role>,
    pub expected: Access,
    pub actual: Access,
    pub status: Option<u16>,
    /// `expected` is deny and `actual` is allow.
    pub violation: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuthzMatrix {
    pub endpoint_id: String,
    pub cells: Vec<MatrixCell>,
    /// Where the expectations came from, e.g. `proofcell.json` or `guessed from the path`.
    pub basis: String,
}

/// Everything a finished (or running) session has produced.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionResult {
    pub session: Session,
    pub project_name: String,
    pub endpoint: Option<Endpoint>,
    pub graph: Option<DependencyGraph>,
    pub sandbox: Option<SandboxInfo>,
    pub checks: Vec<CheckResult>,
    pub matrix: Option<AuthzMatrix>,
    pub findings: Vec<Finding>,
    pub request_count: u32,
}

/// Findings of `after` compared with `before`, matched by fingerprint.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionDiff {
    pub before: Session,
    pub after: Session,
    pub fixed: Vec<Finding>,
    pub new: Vec<Finding>,
    pub remaining: Vec<Finding>,
    /// Gone, but the check that found them did not pass in `after`, so not proven fixed.
    pub unverified: Vec<Finding>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Severity {
    Info,
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum FindingSource {
    Dynamic,
    Static,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Confidence {
    Low,
    Medium,
    High,
}

/// One step on a source-to-sink path.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TraceStep {
    pub file: String,
    pub line: u32,
    pub code: String,
    pub note: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Evidence {
    pub request: Option<crate::HttpRequest>,
    pub response: Option<crate::HttpResponse>,
    #[serde(default)]
    pub trace: Vec<TraceStep>,
    /// Exact substrings of the response that prove the finding.
    #[serde(default)]
    pub highlights: Vec<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Finding {
    pub id: Uuid,
    pub project_id: Uuid,
    /// `None` for a project-wide static scan.
    pub session_id: Option<Uuid>,
    pub source: FindingSource,
    /// The program that found it, if it is not one of Proofcell's own checks: `semgrep`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tool: Option<String>,
    /// Stable detector id, e.g. `sqli.error-based`.
    pub rule_id: String,
    pub title: String,
    pub severity: Severity,
    pub confidence: Confidence,
    /// CWE id such as `CWE-89`.
    pub cwe: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub endpoint_id: Option<String>,
    /// The input that triggers it, if one does.
    pub param: Option<String>,
    /// Same problem in a later run gives the same value. See `Finding::fingerprint_of`.
    pub fingerprint: String,
    pub description: String,
    pub evidence: Evidence,
    pub recommendation: String,
}

impl Finding {
    /// Joins the parts that identify a problem. Leave out anything that moves when
    /// unrelated code changes, such as line numbers.
    pub fn fingerprint_of(parts: &[&str]) -> String {
        // FNV-1a: stable across Rust versions, unlike the std hasher.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in parts.join("\u{1f}").bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{hash:016x}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_is_unproven_when_most_checks_that_ran_could_not_tell() {
        let of = |passed, failed, inconclusive| CheckCounts {
            passed,
            failed,
            inconclusive,
            skipped: 9,
        };
        assert!(of(2, 0, 13).mostly_unproven());
        assert!(!of(2, 1, 3).mostly_unproven());
        assert!(!of(0, 0, 0).mostly_unproven());
    }

    #[test]
    fn fingerprint_is_stable_and_separates_parts() {
        assert_eq!(
            Finding::fingerprint_of(&["a", "b"]),
            Finding::fingerprint_of(&["a", "b"])
        );
        assert_ne!(
            Finding::fingerprint_of(&["ab", "c"]),
            Finding::fingerprint_of(&["a", "bc"])
        );
    }

    #[test]
    fn empty_config_is_valid() {
        let config: ProjectConfig = serde_json::from_str("{}").unwrap();
        assert!(config.identities.is_empty() && config.services.is_empty());
    }
}
