# Contracts

Types live in `crates/pc-core`; `cargo test -p pc-core` regenerates their TypeScript twins in
`ui/src/api/generated` (never edit those by hand). JSON uses the Rust field names (snake_case).
The lead owns this file, `pc-core`, `pc-js`, `pc-store` and `pc-server`. Need a change? Message the
lead; add, do not rename.

## HTTP API

Server on `127.0.0.1:7878`. JSON in and out. Errors are `{ "error": string }` with a 4xx/5xx status.
Requests with a foreign `Host` or `Origin` are refused with 403, and bodies must be
`application/json`, so a web page the user visits cannot drive the API. Every `/api` request also needs
the session token: the start link
`http://proofcell.localhost:7878/?token=…` swaps it for an HttpOnly cookie, scripts and
the dev proxy send `Authorization: Bearer …`. Without it the answer is 401, and the UI should tell the
user to open the link that Proofcell printed at start. The token is new at every start.

| Method and path | Body | Returns |
|---|---|---|
| GET `/api/health` | | `{ ok, version, docker: bool, docker_version: string\|null, kill_switch: bool }` |
| GET `/api/stats` | | `{ projects, sessions, findings: SeverityCounts, recent_sessions: Session[] }` |
| GET `/api/fs?path=` | | `{ path, parent: string\|null, roots: string[], dirs: { name, path, is_project: bool }[] }` for the folder picker; no `path` means the home folder; `roots` are drives |
| GET `/api/projects` | | `Project[]` |
| POST `/api/projects` | `{ path, name? }` | `Project` (copies the folder, analyzes it) |
| GET `/api/projects/{id}` | | `Project` |
| DELETE `/api/projects/{id}` | | `204` (removes our copy, results and images, never the original). The installed npm packages stay in Docker as a cache without project code: at most 4 unused sets and 3 GB |
| POST `/api/projects/{id}/sync` | | `Project`, with a new `copied_at` (`null` for a project last copied before this was recorded). Copies the original folder again, so a fix can be tested and compared (409 while a run is active) |
| GET `/api/projects/{id}/tree` | | `{ path, dir: bool, size }[]` |
| GET `/api/projects/{id}/file?path=` | | `{ path, content }` |
| GET `/api/projects/{id}/config` | | `ProjectConfig` as the server understands it, with what it detected itself |
| GET `/api/projects/{id}/settings` | | `{ text: string\|null, saved: bool }`: the `proofcell.json` in use, `null` if there is none. `saved` means it was saved in Proofcell and replaces the project's own |
| PUT `/api/projects/{id}/settings` | `{ text }` | `Project`. Keeps the text in Proofcell and uses it for this and every later copy; the original folder is not changed. 400 with the reason if it is not valid, and then nothing changes; 409 while the project is in use |
| DELETE `/api/projects/{id}/settings` | | `Project`. Back to the project's own file. Copies the original folder again, like `sync` |
| GET `/api/projects/{id}/samples?endpoint=` | | `{ sample: Sample\|null }`: the example request in use for this endpoint, from the project's own file or saved in Proofcell |
| PUT `/api/projects/{id}/samples?endpoint=` | `Sample`; fields left out are empty | `Project`. Writes it under `samples` into the settings Proofcell keeps; the rest of that text stays as it is, character for character. From then on those settings replace the project's own file, as after PUT `settings`, and the same rules hold: 400 if over 256 KB, 409 while the project is in use. 404 for an endpoint the project does not have. The audit log notes the endpoint (`sample.save`), never the values. The values are kept as plain text: made-up credentials only |
| DELETE `/api/projects/{id}/samples?endpoint=` | | `Project`. Takes only this sample out (`sample.remove`), also one of an endpoint that is gone; 404 if there is none |
| GET `/api/projects/{id}/endpoints` | | `Endpoint[]` |
| GET `/api/projects/{id}/graph?endpoint=` | | `DependencyGraph` |
| POST `/api/projects/{id}/scan` | | `Finding[]` (white-box, whole project; replaces the previous scan). A file that could not be fully read is an `info` finding `static.coverage` |
| GET `/api/projects/{id}/dependencies` | | `DependencyReport` from the lockfile, plus the result of the last check of this same copy. Never uses the network |
| POST `/api/projects/{id}/dependencies/check` | `{ allow_network: true }` | `DependencyReport`. Sends package names and versions, nothing else, to `api.osv.dev`. Written to the audit log first. A restricted (private) package published on registry.npmjs.org looks like a public one in a lockfile, so its name is sent too. An entry without an address counts as public if the project's `.npmrc` sets up no other registry for it; settings outside the project are not read. 400 unless `allow_network` is true; 409 while the kill switch is engaged or with more than 20,000 packages; 502 if the service cannot be reached or answers with more than can be reported |
| GET `/api/projects/{id}/sbom` | | CycloneDX 1.6 JSON file |
| GET `/api/sessions?project=` | | `Session[]`, newest first |
| POST `/api/sessions` | `{ project_id, endpoint_id, suites: Suite[] }` | `Session` |
| GET `/api/sessions/{id}` | | `Session`. `checks` says how its checks ended once it is over; without it, or with mostly inconclusive ones, a run without findings is not a clean one |
| GET `/api/sessions/{id}/result` | | `SessionResult` (works while running too) |
| GET `/api/sessions/{id}/diff?before=` | | `SessionDiff`; without `before`, the previous completed run of the same endpoint (404 if none) |
| POST `/api/sessions/{id}/cancel` | | `Session` |
| GET `/api/sessions/{id}/events?after=` | | `SessionEvent[]` with `seq` greater than `after` |
| GET `/api/sessions/{id}/stream` | | SSE. Each message: `id` = `seq`, `data` = one `SessionEvent`. Replays from the start, or from `Last-Event-ID`. The server closes it after the final `status` event |
| GET `/api/sessions/{id}/report?format=json\|md\|html` | | report file |
| GET `/api/findings?project=&session=` | | `Finding[]`, most severe first. With `session`, that run's findings. Without it, what is open: each problem once, until a later run or scan proves it gone |
| POST `/api/findings/{id}/replay` | | `{ request, response, reproduced: bool\|null }` (starts a fresh sandbox; slow) |
| GET `/api/audit?limit=` | | audit lines, newest first: `{ ts, sandbox, action, allowed, reason }[]` |
| POST `/api/kill` | `{ engaged: bool }` | `{ kill_switch }`; engaging it also stops running sessions and destroys sandboxes |

`endpoint` query values are URL-encoded `Endpoint.id` (`"GET /users/:id"`).

The `status` event for `analyzing` also carries `endpoint`, and a final one carries `error`.
Session status goes `queued → analyzing → building → running → testing → cleaning →
completed | failed | cancelled`. In production the server also serves `ui/dist` at `/`. In
development Vite proxies `/api` to 7878 (and must rewrite `Origin`).

## Rust interfaces between crates

```rust
// pc-analyzer (owner: engine)
pub fn list_endpoints(root: &Path) -> anyhow::Result<Vec<Endpoint>>;
pub fn trace(root: &Path, endpoint: &Endpoint) -> anyhow::Result<DependencyGraph>;
pub fn load_config(root: &Path) -> anyhow::Result<ProjectConfig>; // default when absent; entry detected
pub fn plan(root: &Path, endpoint: &Endpoint) -> anyhow::Result<BuildPlan>;

/// What the sandbox must contain for one endpoint.
pub struct BuildPlan {
    pub entry: String,
    pub files: Vec<String>,          // copied in, relative
    pub excluded: u32,               // project files left out
    pub stub_modules: Vec<String>,   // sibling routers replaced by an empty router
    pub packages: Vec<String>,       // npm packages the kept files need
    pub env: BTreeMap<String, String>, // fake values for every variable that is read
    pub services: Vec<ServiceSpec>,
    pub placeholders: Vec<String>,   // files to make up, from proofcell.json: empty, a .json file holds {}
}
// BuildPlan is defined in pc-core so pc-sandbox does not depend on pc-analyzer.

// pc-sandbox (owner: engine)
pub struct SandboxSpec { pub id: String, pub instance: String, pub root: PathBuf, pub config: ProjectConfig, pub plan: BuildPlan }
pub struct Sandbox;                                   // implements pc_core::Target
impl Sandbox {
    pub async fn start(spec: SandboxSpec, guard: Guard, sink: Arc<dyn EventSink>) -> anyhow::Result<Sandbox>;
}
/// Removes every container and network labelled with this id, however far `start` got.
/// Never gated by the guard. The server always calls it, also after a dropped `start`.
pub async fn destroy(id: &str) -> anyhow::Result<()>;
pub async fn docker_version() -> Option<String>;
pub async fn cleanup_orphans(instance: &str) -> anyhow::Result<usize>; // only this instance's sandboxes

// pc-scanners (owner: scanners)
pub struct DynamicContext<'a> {
    pub project_id: Uuid,
    pub session_id: Uuid,
    pub endpoint: &'a Endpoint,
    pub endpoints: &'a [Endpoint],
    pub config: &'a ProjectConfig,
    pub suites: &'a [Suite],
    pub target: &'a dyn Target,
    pub sink: &'a dyn EventSink,
}
pub async fn run_dynamic(ctx: DynamicContext<'_>) -> anyhow::Result<Vec<Finding>>;
pub struct StaticScan { pub findings: Vec<Finding>, pub files_read: Vec<String>, pub skipped: Vec<(String, String)> }
pub fn run_static(root: &Path, project_id: Uuid) -> anyhow::Result<StaticScan>;
/// Judges a replay: does this response still show the problem?
pub fn reproduces(finding: &Finding, response: &HttpResponse) -> Option<bool>;
```

A `CheckResult.rule_id` equals the `rule_id` of the findings it can produce, or is a dotted prefix
of it (`sqli` for `sqli.error-based`), so a comparison of two runs knows which check vouches for a fix.

`run_dynamic` emits `request`, `response`, `check`, `matrix` and `finding` events itself, and stops
when a send returns `TargetError::Refused`. The server emits findings of the static suite, filtered
to the session's files. Cancelling drops the future, so nothing may rely on running to the end.

## Sandbox design (settled, spike passed)

- One Docker network per sandbox with `internal: true`: no route to the internet, the LAN or the host.
- No published ports. A **gateway** container (stock Node image, our script passed as the command) sits
  on that network. The host talks to it over attached stdin/stdout, one JSON object per line. Its
  upstream is fixed to the app container, so a request can never reach anything else. It also runs the
  callback listener.
- Every container and network has the labels `proofcell=1` and `proofcell.sandbox=<id>` and
  `proofcell.instance=<data folder hash>`; images have `proofcell=1`.

## Fixtures

`fixtures/vuln-express` and `fixtures/fixed-express` expose the same routes. Every detector fires
on the first and stays quiet on the second. `proofcell.json` in each gives the test identities.
