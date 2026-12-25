/**
 * DEVELOPMENT ONLY. A stand-in for the Proofcell server that follows API.md, so
 * the UI can be built and tested without Docker. Everything it reports is made
 * up, and `GET /api/health` says so (`mock: true`), which makes the UI show a
 * banner. Nothing here is imported by the application or shipped in `dist`.
 *
 * Run with `pnpm dev:mock`. It browses the repository's `fixtures/` folder. The made-up FastAPI project
 * in `dev/mock-fastapi` is there after a reset with `fastapi: true`, or with `MOCK_FASTAPI=1`.
 */
import { randomUUID } from "node:crypto";
import { readdir, readFile, stat } from "node:fs/promises";
import { createServer } from "node:http";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const PORT = Number(process.env.MOCK_PORT ?? 7879);
/** Delay multiplier for scripted runs: 0.05 makes a run finish in about a second. */
const SPEED = Number(process.env.MOCK_SPEED ?? 1);
/** Extra injection requests per run, to exercise long streams. */
const FLOOD = Number(process.env.MOCK_FLOOD ?? 0);
const FIXTURES = resolve(dirname(fileURLToPath(import.meta.url)), "../../fixtures");
const MOCK_FASTAPI = resolve(dirname(fileURLToPath(import.meta.url)), "mock-fastapi");
const SEMGREP_IMAGE = "semgrep/semgrep:1.140.0@sha256:mock";

const now = () => new Date().toISOString();
const zero = () => ({ critical: 0, high: 0, medium: 0, low: 0, info: 0 });
const count = (findings) =>
  findings.reduce((c, f) => ((c[f.severity] += 1), c), zero());

let db;
function reset({ empty = false, fastapi = process.env.MOCK_FASTAPI === "1", semgrep = process.env.MOCK_SEMGREP ?? "ready", docker = true, flood = FLOOD, deps = "advisories", map = "small", crash = false, standins = false, refused = false, strict = false, leftBehind = false, endpoints = 0 } = {}) {
  db?.sessions.forEach((s) => (s.cancelled = true));
  // "fail" is a missing Semgrep whose installation will not work.
  // `fail`: the installation fails. `broken`: installed, and every run of it fails.
  const scanner = { state: semgrep === "fail" ? "missing" : semgrep === "broken" ? "ready" : semgrep, fails: semgrep === "fail", broken: semgrep === "broken", error: null };
  db = { semgrep: scanner, docker, flood, deps, map, crash, standins, refused, strict, leftBehind, endpoints, checked: new Map(), settings: new Map(), kill: false, projects: new Map(), sessions: new Map(), scans: new Map(), audit: [] };
  if (!empty && process.env.MOCK_EMPTY !== "1") addProject(join(FIXTURES, "vuln-express"));
  if (fastapi) addProject(MOCK_FASTAPI, "mock-fastapi");
}

// ---------------------------------------------------------------- second stack and Semgrep

const python = (project) => project.stack === "fastapi";

const PYTHON_NAMES = [
  ["Middleware on this route.", "A dependency of this route."],
  ["routes/users.js", "app/routers/users.py"],
  ["routes/tools.js", "app/routers/tools.py"],
  ["server.js", "app/main.py"],
  ["db.js", "app/db.py"],
  ["auth.js", "app/auth.py"],
  ["requireAuth", "current_user"],
  ["express", "fastapi"],
  ["x-powered-by", "server"],
  ["Express", "uvicorn"],
];

/** The mock describes one app; a FastAPI project gets the same answers with Python's names. */
function inStack(project, value) {
  if (!python(project) || value === undefined) return value;
  let text = JSON.stringify(value);
  for (const [from, to] of PYTHON_NAMES) text = text.replaceAll(from, to);
  return JSON.parse(text);
}

const stackOf = async (path) => {
  const has = (name) => stat(join(path, name)).then((s) => s.isFile(), () => false);
  if (await has("package.json")) return "express";
  for (const name of ["requirements.txt", "pyproject.toml", "Pipfile"]) if (await has(name)) return "fastapi";
  return null;
};

const semgrepStatus = () => ({
  state: db.docker ? db.semgrep.state : "unavailable",
  image: SEMGREP_IMAGE,
  download_mb: 410,
  error: db.semgrep.error,
});

/** Why Semgrep would not check the files of a run, or null. */
function semgrepGap() {
  const { state } = semgrepStatus();
  if (state === "unavailable") return { outcome: "skipped", why: "Docker is not running" };
  if (state !== "ready") return { outcome: "skipped", why: "it is not installed" };
  return db.semgrep.broken ? { outcome: "inconclusive", why: "it failed: mock: the scanner ended without a report" } : null;
}

function installSemgrep(body) {
  if (body.allow_network !== true) throw new Problem(400, "allow_network must be true.");
  if (db.kill) throw new Problem(409, "The kill switch is engaged.");
  const scanner = db.semgrep;
  if (scanner.state === "missing" && db.docker) {
    Object.assign(scanner, { state: "installing", error: null });
    audit("semgrep.install");
    void sleep(8000).then(() => {
      Object.assign(scanner, scanner.fails ? { state: "missing", error: "mock: Docker Hub could not be reached." } : { state: "ready" });
    });
  }
  return semgrepStatus();
}

/** As the server's: a finding with no file, which stands for a whole scanner that did not run. */
function scannerGap(projectId) {
  return {
    id: randomUUID(),
    project_id: projectId,
    session_id: null,
    source: "static",
    rule_id: "static.coverage",
    title: "Semgrep did not run",
    severity: "info",
    confidence: "high",
    cwe: "CWE-1059",
    file: null,
    line: null,
    endpoint_id: null,
    param: null,
    fingerprint: "static:semgrep-missing",
    description: "Semgrep is not installed, so it read nothing.",
    evidence: { request: null, response: null, trace: [], note: null },
    recommendation: "Install Semgrep and scan again.",
  };
}

function audit(action, allowed = true, reason = null, sandbox = null) {
  db.audit.unshift({ ts: now(), sandbox, action, allowed, reason });
  db.audit.length = Math.min(db.audit.length, 1000);
}

// ---------------------------------------------------------------- dependencies

/** What the lockfile pins. The scenario `deps` decides what the made-up check then says. */
async function dependencies(project) {
  if (python(project)) {
    const text = await readFile(join(project.source_path, "requirements.txt"), "utf8").catch(() => "");
    const packages = [...text.matchAll(/^([A-Za-z0-9_.-]+)==([^\s#]+)/gm)].map(([, name, version]) => ({ name, version, direct: true, dev: false, license: null }));
    return { lockfile: "requirements.txt", packages, checked_at: null, not_checked: [], advisories: [], ...db.checked.get(project.id) };
  }
  if (db.deps === "badlock") return { lockfile: null, packages: [], checked_at: null, not_checked: [["yarn.lock", "this yarn.lock format is not supported"]], advisories: [] };
  if (db.deps === "private") {
    const packages = [{ name: "@acme/ui", version: "1.0.0", direct: true, dev: false, license: null }];
    return { lockfile: "package-lock.json", packages, checked_at: null, not_checked: [["@acme/ui@1.0.0", "it does not come from the npm registry"]], advisories: [] };
  }
  const read = async (name) => JSON.parse(await readFile(join(project.source_path, name), "utf8").catch(() => "null"));
  const [lock, manifest] = await Promise.all([read("package-lock.json"), read("package.json")]);
  const empty = { lockfile: null, packages: [], checked_at: null, not_checked: [], advisories: [] };
  if (!lock || db.deps === "nolock") return empty;
  const direct = new Set([...Object.keys(manifest?.dependencies ?? {}), ...Object.keys(manifest?.devDependencies ?? {})]);
  const packages = Object.entries(lock.packages ?? {})
    .filter(([key]) => key)
    .map(([key, entry]) => {
      const name = key.split("node_modules/").pop();
      return { name, version: entry.version, direct: direct.has(name), dev: entry.dev === true, license: entry.license ?? null };
    });
  packages.push({ name: "mock-test-runner", version: "1.0.0", direct: true, dev: true, license: null });
  if (db.deps === "many") {
    for (let i = 0; i < 3000; i += 1) {
      packages.push({ name: `mock-package-${String(i).padStart(4, "0")}`, version: "1.0.0", direct: false, dev: i % 7 === 0, license: "MIT" });
    }
  }
  // As the real server does: what cannot be looked up is known from the lockfile, before any check.
  const unsent = db.deps === "partial" ? { qs: "the lockfile does not say where it comes from", "mock-test-runner": "it does not come from the npm registry" } : {};
  const not_checked = packages.filter((p) => unsent[p.name]).map((p) => [`${p.name}@${p.version}`, unsent[p.name]]);
  return { ...empty, lockfile: "package-lock.json", packages, not_checked, ...db.checked.get(project.id) };
}

function check(report) {
  const found = (name, id, severity, summary, fixed_in, url = `https://example.invalid/advisories/${id}`) => ({
    id,
    aliases: severity === "critical" ? ["CVE-0000-0001"] : [],
    package: name,
    version: report.packages.find((p) => p.name === name)?.version ?? "0.0.0",
    summary,
    severity,
    fixed_in,
    url,
  });
  return {
    checked_at: now(),
    advisories: ["clean", "partial"].includes(db.deps)
      ? []
      : [
          found("express", "GHSA-mock-0001", "critical", "Mock advisory: <img src=x onerror=alert(1)> and [a link](https://example.invalid/) stay text.", ["99.0.0"]),
          found("express", "GHSA-mock-0002", "low", "Mock advisory: a second one for the same package.", []),
          found("qs", "GHSA-mock-0003", null, "Mock advisory without a rating, linked to an address that is not https.", ["99.1.0", "98.2.0"], "javascript:alert(1)"),
        ],
  };
}

/** CycloneDX, reduced to what a test can look at. */
const sbom = (report) => ({
  bomFormat: "CycloneDX",
  specVersion: "1.6",
  metadata: { properties: [{ name: "proofcell:mock", value: "true" }] },
  components: report.packages.map((p) => ({ type: "library", name: p.name, version: p.version })),
});

// ---------------------------------------------------------------- project data

const inside = (root, path) => path === root || path.startsWith(root + sep);

const ENDPOINTS = [
  ["GET", "/admin/stats", "server.js", 23, null, ["requireAuth"], []],
  ["GET", "/debug", "server.js", 28, null, [], []],
  ["GET", "/orders/:id", "server.js", 15, null, ["requireAuth"], [["id", "path", 17, ["7", "8"]]]],
  ["GET", "/tools/files", "routes/tools.js", 10, null, [], [["name", "query", 11]]],
  ["POST", "/tools/ping", "routes/tools.js", 18, null, [], [["host", "body", 19]]],
  ["GET", "/users/greet", "routes/users.js", 18, null, [], [["name", "query", 19]]],
  ["GET", "/users/search", "routes/users.js", 7, null, [], [["q", "query", 8, ["apple", "pear"]]]],
].map(([method, path, file, line, handler, middlewares, params]) => ({
  id: `${method} ${path}`,
  method,
  path,
  file,
  line,
  handler,
  // As the real server: where the handler is written, when known. One is unknown on purpose.
  handler_file: path === "/admin/stats" ? null : file,
  handler_line: path === "/admin/stats" ? null : line + 1,
  middlewares,
  params: params.map(([name, location, at, examples]) => ({ name, location, file, line: at, ...(examples && { examples }) })),
}));

function addProject(source, name, stack = source === MOCK_FASTAPI ? "fastapi" : "express") {
  const project = {
    stack,
    id: randomUUID(),
    name: name || source.split(sep).pop(),
    source_path: source,
    workspace_path: `${source} (mock copy)`,
    created_at: now(),
    copied_at: now(),
    endpoint_count: ENDPOINTS.length, notes: [],
  };
  db.projects.set(project.id, project);
  audit(`import ${project.name}`);
  return project;
}

async function tree(root, dir = root) {
  const out = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    if (entry.name === "node_modules" || entry.name.startsWith(".env")) continue;
    const full = join(dir, entry.name);
    const path = relative(root, full).split(sep).join("/");
    if (entry.isDirectory()) {
      out.push({ path, dir: true, size: 0 }, ...(await tree(root, full)));
    } else {
      out.push({ path, dir: false, size: (await stat(full)).size });
    }
  }
  return out;
}

const ownSettings = (project) => readFile(join(project.source_path, "proofcell.json"), "utf8").catch(() => null);

// As the server: settings saved here replace the project's own file, and invalid ones change nothing.
async function saveSettings(project, text) {
  const invalid = (why) => new Problem(400, `invalid proofcell.json: ${why}`);
  if (typeof text !== "string") throw new Problem(400, "text is required.");
  if ([...db.sessions.values()].some((s) => s.session.project_id === project.id && !["completed", "failed", "cancelled"].includes(s.session.status))) {
    throw new Problem(409, "This project is in use by a run, replay, scan or copy. Wait for it or cancel it first.");
  }
  let raw;
  try {
    raw = JSON.parse(text);
  } catch (error) {
    throw invalid(error.message);
  }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) throw invalid("expected an object");
  if (raw.entry && !(await stat(join(project.source_path, raw.entry)).catch(() => null))) {
    throw invalid(`\`entry\` ${JSON.stringify(raw.entry)} is not a file in the project`);
  }
  await sleep(300);
  db.settings.set(project.id, text);
  audit(`save settings of ${project.name}`);
  return project;
}

const sampleOf = async (project, endpoint) => (await config(project)).samples[endpoint] ?? null;

// The real server changes only the sample's own text; here the file is written anew.
async function writeSample(project, endpoint, sample) {
  const raw = JSON.parse(db.settings.get(project.id) ?? (await ownSettings(project)) ?? "{}");
  const samples = { ...raw.samples };
  if (sample) samples[endpoint] = sample;
  else if (samples[endpoint]) delete samples[endpoint];
  else throw new Problem(404, "There is no sample for that endpoint.");
  await saveSettings(project, JSON.stringify({ ...raw, samples }, null, 2));
  audit(`${sample ? "sample.save" : "sample.remove"} ${endpoint}`);
  return project;
}

const config = async (project) => {
  try {
    const raw = JSON.parse(db.settings.get(project.id) ?? (await ownSettings(project)));
    return {
      entry: raw.entry ?? null,
      port: raw.port ?? null,
      env: raw.env ?? {},
      identities: (raw.identities ?? []).map((i) => ({ role: i.role, headers: i.headers ?? {}, owns: i.owns ?? {} })),
      access: raw.access ?? {},
      samples: raw.samples ?? {},
      services: raw.services ?? [],
      placeholders: raw.placeholders ?? [],
    };
  } catch {
    return { entry: "server.js", port: null, env: {}, identities: [], access: {}, samples: {}, services: [], placeholders: [] };
  }
};

function graph(endpoint) {
  const node = (id, kind, label, status, file = null, note = null) => ({ id, kind, label, status, file, note });
  const nodes = [
    node("endpoint", "endpoint", endpoint.id, "real", endpoint.file),
    node("f:server.js", "file", "server.js", "real", "server.js", "Entry file that mounts the route."),
    node("p:express", "package", "express", "real", null, "Installed at build time with scripts disabled."),
  ];
  const edges = [
    { from: "endpoint", to: "f:server.js", kind: "handles" },
    { from: "f:server.js", to: "p:express", kind: "imports" },
  ];
  const add = (from, kind, n) => {
    nodes.push(n);
    edges.push({ from, to: n.id, kind });
  };
  if (endpoint.file !== "server.js") {
    add("f:server.js", "imports", node(`f:${endpoint.file}`, "file", endpoint.file, "real", endpoint.file, "Defines the handler."));
  }
  const from = endpoint.file === "server.js" ? "f:server.js" : `f:${endpoint.file}`;
  for (const other of ["routes/users.js", "routes/tools.js"]) {
    if (other !== endpoint.file) {
      add("f:server.js", "imports", node(`f:${other}`, "file", other, "mocked", other, "Sibling router replaced by an empty one."));
    }
  }
  if (/users|orders|admin/.test(endpoint.path)) {
    add(from, "imports", node("f:db.js", "file", "db.js", "real", "db.js", "Required by the handler."));
    add("f:db.js", "queries", node("d:sqlite", "database", "SQLite (in memory)", "real", null, "Created and seeded by db.js itself."));
  }
  if (endpoint.middlewares.includes("requireAuth")) {
    add("f:server.js", "imports", node("f:auth.js", "file", "auth.js", "real", "auth.js", "Middleware on this route."));
  }
  add("f:server.js", "reads", node("e:PORT", "env", "PORT", "mocked", null, "Set to the sandbox port."));
  if (endpoint.path === "/debug") {
    add("f:server.js", "reads", node("e:APP_SECRET", "env", "APP_SECRET", "mocked", null, "Fake value from proofcell.json."));
    add("f:server.js", "reads", node("s:mail", "service", "SMTP server", "missing", null, "No stand-in exists for this service."));
  }
  if (db.map === "unsure") {
    for (const n of nodes) n.used_by_endpoint = true;
    nodes[0].note = "everything the app loads is counted as used by this endpoint: its handler could not be followed";
  }
  if (db.map === "maybe") {
    add(from, "imports", node("f:lib/audit.js", "file", "lib/audit.js", "real", "lib/audit.js", "Loaded by the handler's file; no use of it was found."));
    Object.assign(nodes[nodes.length - 1], { use_uncertain: true });
  }
  if (db.map === "wide") return wideGraph(endpoint);
  return db.map === "large" ? largeGraph(endpoint) : { nodes, edges };
}

/** As a real app can have before its handler: more than a header has room for. */
const MANY_MIDDLEWARES = ["compression", "cors", "helmet.noSniff", "helmet.frameguard", ...Array.from({ length: 14 }, (_, i) => `check.step${i + 1}`)];

/**
 * The shape OWASP Juice Shop has: the code reads folder upon folder at run time, and the
 * server sends each as a file node with no path of its own.
 */
function wideGraph(endpoint) {
  const nodes = [{ id: "endpoint", kind: "endpoint", label: endpoint.id, status: "real", file: endpoint.file, note: null }];
  const edges = [];
  const add = (from, edge, kind, label, { status = "real", file = kind === "file" ? label : null, note = null } = {}) => {
    const id = `${kind}:${label}`;
    nodes.push({ id, kind, label, status, file, note });
    edges.push({ from, to: id, kind: edge });
    return id;
  };
  const server = add("endpoint", "handles", "file", "server.js");
  const read = (label) => add("endpoint", "reads", "file", label, { file: null, note: "2 file(s) the code reads at run time" });
  for (const name of ["app", "app/about", "app/challenge-solved-notification", "app/score-board/components/filter-settings"]) read(`frontend/src/${name}`);
  for (let i = 1; i <= 77; i += 1) read(`frontend/src/app/part-${String(i).padStart(2, "0")}`);
  for (const name of ["i18n", "public/images/products", "public/videos"]) read(`frontend/src/assets/${name}`);
  for (const name of [".well-known", ".well-known/csaf", "data/static", "data/static/i18n", "ftp", "ftp/quarantine", "test/files", "test/smoke"]) read(name);
  for (const name of ["config", "encryptionkeys", "uploads/complaints", "views"]) read(name);
  // As the engine marks them: most folders, and some code, are within reach with no use found.
  for (const name of ["routes/search.js", "routes/verify.js", "routes/vulnCodeSnippetFixes.js"]) add(server, "imports", "file", name);
  const doubted = (n) => /^frontend\/src\/app\/part-(?!0|10)/.test(n.label) || n.label === "routes/verify.js";
  for (const n of nodes) if (doubted(n)) n.use_uncertain = true;
  for (const name of ["compression", "cors", "express", "helmet", "i18n", "morgan", "@ai-sdk/openai-compatible"]) add(server, "imports", "package", name);
  for (const folder of ["lib", "models"]) for (let i = 1; i <= 12; i += 1) add(server, "imports", "file", `${folder}/m${i}.js`);
  add(server, "reads", "env", "NODE_ENV", { status: "mocked" });
  return { nodes, edges };
}

/**
 * The shape of a large real app: far more is loaded to start than the endpoint uses.
 * 282 nodes are only loaded to start; a package that is missing is among what starts too.
 */
function largeGraph(endpoint) {
  const nodes = [{ id: "endpoint", kind: "endpoint", label: endpoint.id, status: "real", file: endpoint.file, note: null, used_by_endpoint: true }];
  const edges = [];
  const add = (from, edge, kind, label, used, { status = "real", file = kind === "file" ? label : null, note = null } = {}) => {
    const id = `${kind}:${label}`;
    nodes.push({ id, kind, label, status, file, note, used_by_endpoint: used });
    edges.push({ from, to: id, kind: edge });
    return id;
  };
  const many = (count, folder) => Array.from({ length: count }, (_, i) => `${folder}/mock-${String(i + 1).padStart(3, "0")}.js`);

  const handler = add("endpoint", "handles", "file", endpoint.file, true, { note: "Defines the handler." });
  const entry = add("endpoint", "imports", "file", "server.js", true, { note: "entry file" });
  edges.push({ from: entry, to: handler, kind: "imports" });
  const lib = many(6, "lib").map((label) => add(handler, "imports", "file", label, true));
  const models = many(22, "models").map((label, i) => add(lib[i % lib.length], "imports", "file", label, true));
  // The folders import each other, which real code does.
  edges.push({ from: models[0], to: lib[5], kind: "imports" });
  many(14, "data").forEach((label, i) => add(models[i], "imports", "file", label, true));
  many(5, "views").forEach((label) => add(handler, "reads", "file", label, true));
  for (const name of ["express", "sequelize", "mock-logger", "mock-config", "mock-jwt"]) add(handler, "imports", "package", name, true);
  add(models[1], "queries", "database", "SQLite", true, { note: "runs inside the app, starting from what the code creates" });
  add(handler, "reads", "env", "PORT", true, { status: "mocked", note: "value from proofcell.json" });

  const setup = many(30, "setup").map((label) => add(entry, "imports", "file", label, false));
  // Used by the endpoint, but reached only through a file that is loaded to start.
  add(setup[0], "imports", "package", "mock-sanitizer", true);
  many(240, "routes").forEach((label) => add(entry, "imports", "file", label, false, { status: "mocked", note: "other routes: replaced by an empty router" }));
  for (let i = 1; i <= 12; i += 1) add(setup[i], "imports", "package", `mock-startup-${i}`, false);
  add(setup[1], "imports", "package", "mock-undeclared", false, { status: "missing", note: "imported but not declared in package.json, so not installed" });
  return { nodes, edges };
}

/** What a tested app prints when it cannot start. */
const MADE_UP = 'environment: made-up values for PAYMENT_KEY, REPORT_REGION. Set real-looking ones under "env" in proofcell.json if the app checks their form';
const REFUSED_BASELINE = "The ordinary request was not accepted (status 406). Add a request that works under `samples` in the project settings";
const REFUSED = "No test request got further than the ordinary one (status 406), so nothing was proven";
const STRICT = [
  "app stopped while starting (exit code 1):",
  "/app/server.js:3",
  "Error: PAYMENT_KEY has the wrong form",
  "    at Object.<anonymous> (/app/server.js:3:55)",
  "",
  'The app was given made-up values for PAYMENT_KEY. If it checks their form, set them under "env" in proofcell.json.',
].join("\n");

const CRASH = [
  "app stopped while starting (exit code 1):",
  "node:internal/modules/cjs/loader:1228",
  "  throw err;",
  "  ^",
  "",
  "Error: Cannot find module 'mock-missing-module'",
  "Require stack:",
  "- /app/server.js",
  ...Array.from({ length: 12 }, (_, i) => `    at Module._mock${i} (node:internal/modules/cjs/loader:${1200 + i}:15)`),
  "  code: 'MODULE_NOT_FOUND', markup: '<img src=x onerror=alert(1)>'",
  "}",
  "",
  "Node.js v22.0.0",
].join("\n");

// ------------------------------------------------------------------- findings

const enc = encodeURIComponent;
const req = (method, path, headers = {}, body = null) => ({ method, path, headers: { host: "app:3000", ...headers }, body });
const res = (status, body, type = "application/json", ms = 12) => ({
  status,
  headers: { "content-type": `${type}; charset=utf-8`, "content-length": String(Buffer.byteLength(body)), "x-powered-by": "Express" },
  body,
  truncated: false,
  duration_ms: ms,
});

const step = (file, line, code, note) => ({ file, line, code, note });

/** What a mock run "discovers" per endpoint. */
const PROBLEMS = {
  "GET /users/search": [
    {
      rule: "sqli.error-based",
      suite: "injection",
      title: "SQL injection in query parameter q",
      severity: "critical",
      cwe: "CWE-89",
      param: "q",
      line: 10,
      description: "The value of q is concatenated into a SQL statement. A quote changes the query's structure.",
      note: "A single quote made SQLite report a syntax error from the statement built with the input.",
      request: req("GET", `/users/search?q=${enc("zz'")}`),
      response: res(500, JSON.stringify({ error: 'near "\'": syntax error', stack: "Error: near \"'\": syntax error\n    at /app/routes/users.js:11:20" })),
      highlights: ['near \\"\'\\": syntax error'],
      trace: [
        step("routes/users.js", 8, 'const q = req.query.q || "";', "q comes from the query string."),
        step("routes/users.js", 10, "const sql = \"SELECT id, name FROM users WHERE name LIKE '%\" + q + \"%'\";", "q is concatenated into SQL."),
        step("routes/users.js", 11, "res.json(db.prepare(sql).all());", "The statement is run."),
      ],
      recommendation: "Use a bound parameter:\ndb.prepare(\"SELECT id, name FROM users WHERE name LIKE ?\").all(`%${q}%`)",
    },
    {
      rule: "validation.stack-trace",
      suite: "validation",
      title: "Stack trace returned to the client",
      severity: "medium",
      cwe: "CWE-209",
      param: "q",
      line: 13,
      description: "Errors are sent to the client with the stack, which reveals file paths and code structure.",
      note: "The response body contains a server side stack trace.",
      request: req("GET", `/users/search?q=${enc("zz'")}`),
      response: res(500, JSON.stringify({ stack: "Error: syntax error\n    at /app/routes/users.js:11:20" })),
      highlights: ["at /app/routes/users.js:11:20"],
      trace: [],
      recommendation: "Log the stack on the server and answer with a generic message.",
    },
  ],
  "GET /users/greet": [
    {
      rule: "xss.reflected",
      suite: "injection",
      title: "Reflected cross-site scripting in name",
      severity: "high",
      cwe: "CWE-79",
      param: "name",
      line: 19,
      description: "name is placed into an HTML page without escaping.",
      note: "A script tag sent in name came back unchanged in an HTML response.",
      request: req("GET", `/users/greet?name=${enc("<script>alert(7)</script>")}`),
      response: res(200, "<h1>Hello <script>alert(7)</script></h1>", "text/html"),
      highlights: ["<script>alert(7)</script>"],
      trace: [step("routes/users.js", 19, "res.send(`<h1>Hello ${req.query.name || \"there\"}</h1>`);", "Input is written into HTML.")],
      recommendation: "Escape the value for HTML, or return JSON and let the client render text.",
    },
  ],
  "GET /tools/files": [
    {
      rule: "path.traversal",
      suite: "injection",
      title: "Path traversal reads files outside the public folder",
      severity: "high",
      cwe: "CWE-22",
      param: "name",
      line: 11,
      description: "name is joined to the public folder without checking where the result points.",
      note: "A planted canary file outside the app was returned.",
      request: req("GET", `/tools/files?name=${enc("../../etc/proofcell-canary")}`),
      response: res(200, "pc-canary-7f3a91c2\n", "text/plain"),
      highlights: ["pc-canary-7f3a91c2"],
      trace: [
        step("routes/tools.js", 11, 'fs.readFile(path.join(PUBLIC, String(req.query.name || "hello.txt")), "utf8", ...)', "Input reaches the file read."),
      ],
      recommendation: "Resolve the path and refuse it unless it stays inside PUBLIC.",
    },
  ],
  "POST /tools/ping": [
    {
      rule: "cmdi.marker",
      suite: "injection",
      title: "Command injection in host",
      severity: "critical",
      cwe: "CWE-78",
      param: "host",
      line: 20,
      description: "host is appended to a shell command line.",
      note: "The injected command called the sandbox callback listener.",
      request: req("POST", "/tools/ping", { "content-type": "application/json" }, JSON.stringify({ host: "x; wget -qO- http://callback.proofcell:9000/c1" })),
      response: res(200, "pinging x\n", "text/plain", 148),
      highlights: [],
      trace: [
        step("routes/tools.js", 19, 'const host = (req.body && req.body.host) || "127.0.0.1";', "host comes from the body."),
        step("routes/tools.js", 20, 'exec("echo pinging " + host, ...)', "It is run by a shell."),
      ],
      recommendation: "Do not use a shell. Use execFile with an argument list and validate the host.",
    },
  ],
  "GET /orders/:id": [
    {
      rule: "authz.idor",
      suite: "authorization",
      title: "Any signed-in user can read another user's order",
      severity: "high",
      cwe: "CWE-639",
      param: "id",
      line: 17,
      description: "The order is looked up by id alone, without checking that it belongs to the caller.",
      note: "bob received alice's order.",
      request: req("GET", "/orders/1", { authorization: "Bearer token-bob" }),
      response: res(200, JSON.stringify({ id: 1, user_id: 1, item: "keyboard", total: 49 })),
      highlights: ['"user_id":1'],
      trace: [],
      recommendation: "Filter by owner: WHERE id = ? AND user_id = ?, and answer 404 otherwise.",
    },
  ],
  "GET /admin/stats": [
    {
      rule: "authz.role-bypass",
      suite: "authorization",
      title: "Ordinary users reach the admin statistics",
      severity: "high",
      cwe: "CWE-862",
      param: null,
      line: 23,
      description: "The route requires a login but never checks the role.",
      note: "alice, who is not an admin, received 200.",
      request: req("GET", "/admin/stats", { authorization: "Bearer token-alice" }),
      response: res(200, JSON.stringify({ users: 3, orders: 2, revenue: 248 })),
      highlights: [],
      trace: [],
      recommendation: "Add a role check after requireAuth and answer 403 for non-admins.",
    },
  ],
  "GET /debug": [
    {
      rule: "canary.leak",
      suite: "canary",
      title: "Environment variables returned to anyone",
      severity: "critical",
      cwe: "CWE-200",
      param: null,
      line: 29,
      description: "The route returns the whole process environment without authentication.",
      note: "The planted secret appeared in the response.",
      request: req("GET", "/debug"),
      response: res(200, JSON.stringify({ env: { APP_SECRET: "fixture-not-a-real-secret", PROOFCELL_CANARY: "pc-canary-5d0e44ab", PORT: "3000" } })),
      highlights: ["pc-canary-5d0e44ab"],
      trace: [step("server.js", 29, "res.json({ env: process.env });", "The whole environment is sent.")],
      recommendation: "Remove the route, or return only named, non-secret values to administrators.",
    },
  ],
};

function finding(projectId, sessionId, endpoint, p, source = "dynamic") {
  const evidence =
    source === "static"
      ? { request: null, response: null, trace: p.trace, note: null }
      : { request: p.request, response: p.response, trace: p.trace, note: p.note, highlights: p.highlights };
  return {
    id: randomUUID(),
    project_id: projectId,
    session_id: sessionId,
    source,
    rule_id: source === "static" ? `static.${p.rule}` : p.rule,
    title: p.title,
    severity: p.severity,
    confidence: source === "static" ? "medium" : "high",
    cwe: p.cwe,
    file: endpoint.file,
    line: p.line,
    endpoint_id: endpoint.id,
    param: p.param,
    fingerprint: `${source}:${p.rule}:${endpoint.id}:${p.param}`,
    description: p.description,
    evidence,
    recommendation: p.recommendation,
  };
}

function scan(project) {
  const ready = semgrepStatus().state === "ready";
  const found = [];
  // Proofcell's own checks read JavaScript and TypeScript; Python is read by Semgrep alone.
  for (const endpoint of python(project) && !ready ? [] : ENDPOINTS) {
    for (const p of PROBLEMS[endpoint.id] ?? []) {
      if (!p.trace.length) continue;
      const one = inStack(project, finding(project.id, null, endpoint, p, "static"));
      found.push(python(project) ? { ...one, tool: "semgrep" } : one);
    }
  }
  if (!ready) found.push(scannerGap(project.id));
  db.scans.set(project.id, found);
  return found;
}

const allFindings = () => [...[...db.scans.values()].flat(), ...[...db.sessions.values()].flatMap((s) => s.findings)];
// What `GET /api/findings` without a session returns: each open problem once, newest first, and
// nothing a later completed run of the same endpoint no longer finds.
function openFindings() {
  const runs = [...db.sessions.values()];
  const gone = (f, run) =>
    runs.slice(runs.indexOf(run) + 1).some(
      (later) =>
        later.session.status === "completed" &&
        later.session.project_id === f.project_id &&
        later.session.endpoint_id === f.endpoint_id &&
        run.session.suites.every((s) => later.session.suites.includes(s)) &&
        !later.findings.some((x) => x.fingerprint === f.fingerprint),
    );
  const found = [...runs]
    .reverse()
    .flatMap((run) => run.findings.filter((f) => !gone(f, run)))
    .concat([...db.scans.values()].flat());
  const seen = new Set();
  return found.filter((f) => {
    const key = `${f.project_id}:${f.source === "static"}:${f.fingerprint}`;
    return !seen.has(key) && seen.add(key);
  });
}
// The scenario `endpoints` pads the list, to see a large project: routes as long
// and as guarded as those of a real one.
const GUARDS = [[], ["requireAuth"], ["express.json()", "security.isAuthorized()"], [], ["rateLimit({ windowMs: 300000 })", "requireAuth", "verify.accessControlChallenges()", "isAdmin"]];
const TAILS = ["", "/:id", "/:id/reviews", "/export-configuration/:version"];
const padded = (i) => {
  const at = i + 1;
  const path = `/api/group${String(i % 14)}/item${String(i)}${TAILS[i % TAILS.length]}`;
  const params = [...path.matchAll(/:(\w+)/g)].map((m) => ({ name: m[1], location: "path", file: "routes/many.js", line: at }));
  if (i % 3 === 0) params.push({ name: "continueCode", location: "query", file: "routes/many.js", line: at });
  return { id: `GET ${path}`, method: "GET", path, file: "routes/many.js", line: at, handler: null, handler_file: null, handler_line: null, middlewares: GUARDS[i % GUARDS.length], params };
};
const endpointList = () =>
  ENDPOINTS.map((e) => (db.map === "wide" && e.id === "GET /users/search" ? { ...e, middlewares: MANY_MIDDLEWARES } : e)).concat(
    Array.from({ length: Math.max(0, db.endpoints - ENDPOINTS.length) }, (_, i) => padded(i)),
  );
const RANK = ["critical", "high", "medium", "low", "info"];
const sortFindings = (list) => [...list].sort((a, b) => RANK.indexOf(a.severity) - RANK.indexOf(b.severity));

// ------------------------------------------------------------------ sessions

function emit(run, kind, data) {
  const event = { seq: run.events.length + 1, session_id: run.session.id, ts: now(), kind, data };
  run.events.push(event);
  for (const client of run.clients) send(client, event);
  if (kind === "status" && ["completed", "failed", "cancelled"].includes(data.status)) {
    for (const client of run.clients) client.end();
    run.clients.clear();
  }
}

const send = (client, event) => client.write(`id: ${event.seq}\ndata: ${JSON.stringify(event)}\n\n`);

const sleep = (ms) => new Promise((done) => setTimeout(done, ms * SPEED));

async function pause(run, ms) {
  await sleep(ms);
  if (run.cancelled) throw new Error("cancelled");
}

function setStatus(run, status) {
  run.session.status = status;
  if (["completed", "failed", "cancelled"].includes(status)) {
    run.session.finished_at = now();
    const ended = (outcome) => run.checks.filter((c) => c.outcome === outcome).length;
    run.session.checks = { passed: ended("passed"), failed: ended("failed"), inconclusive: ended("inconclusive"), skipped: ended("skipped") };
  }
  emit(run, "status", { status });
}

async function simulate(run, project, endpoint) {
  const log = (stream, line) => emit(run, "log", { stream, line });
  const suites = run.session.suites;
  const sample = await sampleOf(project, endpoint.id);
  // A sample saved here is the better request; the one in the project's own file was what got refused.
  const refused = db.refused && !(db.settings.has(project.id) && sample);
  const sandbox = {
    id: run.session.id,
    state: "building",
    image: python(project) ? "python:3.13-slim" : "node:24-alpine",
    network: `proofcell-${run.session.id.slice(0, 8)}`,
    internet_access: false,
    user: "node (uid 1000)",
    memory_limit_bytes: 536870912,
    cpu_limit: 1,
    pids_limit: 128,
    read_only_root: true,
    containers: [],
    files_included: endpoint.file === "server.js" ? 4 : 5,
    files_excluded: endpoint.file === "server.js" ? 5 : 4,
    stubbed: ["routes/users.js", "routes/tools.js"].filter((f) => f !== endpoint.file),
    mocked: db.standins ? ["sqlite3: replaced by a stand-in on `node:sqlite`, because its native part is never built", "public/app.js: an empty file in place of one that was never built", MADE_UP] : db.strict ? [MADE_UP] : [],
  };
  const update = (changes) => {
    Object.assign(sandbox, changes);
    run.sandbox = inStack(project, { ...sandbox, containers: [...sandbox.containers] });
    if (python(project)) run.sandbox.user = "app (uid 1000)";
    emit(run, "sandbox", run.sandbox);
  };
  let n = 0;
  let metrics = null;
  const exchange = async (suite, rule, identity, request, response, ms = 25) => {
    n += 1;
    run.requestCount = n;
    emit(run, "request", { n, suite, rule_id: rule, identity, request });
    await pause(run, ms);
    emit(run, "response", { n, response: inStack(project, response) });
    if (response.status >= 500) log("app", `[error] ${request.method} ${request.path} -> ${response.status}`);
    else if (n % 5 === 1) log("app", `${request.method} ${request.path} -> ${response.status}`);
  };
  const check = (rule_id, title, suite, outcome, requests, note = null) => {
    // An app that refuses the ordinary request: nothing sent to it says anything.
    if (refused && suite !== "static" && outcome !== "skipped" && rule_id !== "access.probe") {
      [outcome, note] = ["inconclusive", rule_id === "baseline" ? REFUSED_BASELINE : REFUSED];
    }
    const result = { rule_id, title, suite, outcome, requests, note };
    run.checks.push(result);
    emit(run, "check", result);
  };

  try {
    setStatus(run, "queued");
    await pause(run, 300);
    setStatus(run, "analyzing");
    await pause(run, 700);
    run.graph = inStack(project, graph(endpoint));
    emit(run, "graph", run.graph);
    setStatus(run, "building");
    update({ state: "building" });
    if (db.crash) {
      await pause(run, 300);
      throw new Error(CRASH);
    }
    audit(`build sandbox for ${endpoint.id}`, true, null, sandbox.id);
    for (const line of [
      "Copying 4 source files",
      "npm install express@5 --ignore-scripts --omit=dev",
      "added 66 packages in 3s",
      "Image ready",
    ]) {
      await pause(run, 500);
      log("build", line);
    }
    update({ state: "starting" });
    setStatus(run, "running");
    if (db.strict) {
      // As the real server: the source is still read, and the error ends with what was made up.
      check("static", "Source analysis of the files this endpoint uses", "static", "passed", 0, "1 file read, 0 findings");
      throw new Error(STRICT);
    }
    await pause(run, 500);
    update({
      state: "ready",
      containers: [
        { name: `pc-app-${sandbox.id.slice(0, 8)}`, role: "app", image: "node:24-alpine" },
        { name: `pc-gw-${sandbox.id.slice(0, 8)}`, role: "gateway", image: "node:24-alpine" },
      ],
    });
    log("system", "Network is internal. Internet access: none.");
    log("app", "vuln-express listening");
    metrics = setInterval(() => {
      if (run.session.status !== "cancelled") {
        emit(run, "metrics", { cpu_percent: 5 + Math.random() * 40, memory_bytes: 48e6 + Math.random() * 3e7, pids: 7 + Math.floor(Math.random() * 4) });
      }
    }, Math.max(2000 * SPEED, 60));
    emit(run, "metrics", { cpu_percent: 12, memory_bytes: 51e6, pids: 7 });
    setStatus(run, "testing");

    const problems = PROBLEMS[endpoint.id] ?? [];
    // A repeat run "fixes" the milder problems, so the comparison has something to show.
    const repeat = [...db.sessions.values()].some(
      (o) => o !== run && o.session.endpoint_id === endpoint.id && o.session.project_id === project.id && o.session.status === "completed",
    );
    const found = refused ? [] : problems.filter((p) => suites.includes(p.suite) && !(repeat && p.severity === "medium") && !project.name.includes("fixed"));
    const path = endpoint.path.replace(":id", "1");
    const payloads = ["' OR 1=1 --", "<svg onload=alert(1)>", "../../etc/passwd", "$(id)", "{{7*7}}", "%00", "A".repeat(64)];
    const param = endpoint.params[0];
    const probe = (value) =>
      param?.location === "body"
        ? req(endpoint.method, path, { "content-type": "application/json" }, JSON.stringify({ [param.name]: value }))
        : req(endpoint.method, param?.location === "query" ? `${path}?${param.name}=${enc(value)}` : path);

    // How many requests each check sent, so that what it reports is what was seen.
    const sent = {};
    const send = (suite, rule, identity, request, response, ms) => {
      sent[rule] = (sent[rule] ?? 0) + 1;
      return exchange(suite, rule, identity, request, response, ms);
    };
    const ok = res(200, "[]", "application/json", 12);
    const denied = res(401, '{"error":"unauthorized"}');
    const guarded = endpoint.middlewares.includes("requireAuth");
    const dynamic = suites.filter((s) => s !== "static");
    if (dynamic.length) {
      await send(dynamic[0], "baseline", "anonymous", probe("1"), refused ? res(406, '{"error":"not acceptable"}') : ok, 60);
      check("baseline", "Baseline request", dynamic[0], "passed", 1);
    }
    // Both sign-in suites start from one anonymous request.
    const signIn = dynamic.find((s) => s === "authentication" || s === "authorization");

    for (const suite of dynamic) {
      log("system", `Running ${suite} checks`);
      const failed = found.filter((x) => x.suite === suite);
      const hit = (rule) => failed.some((x) => x.rule === rule);
      /** A check that found nothing; one that did is reported with its finding below. */
      const verdict = (rule, title, outcome, note = null) => hit(rule) || check(rule, title, suite, outcome, sent[rule] ?? 0, note);
      if (suite === signIn) {
        await send(suite, "access.probe", "anonymous", req(endpoint.method, path), guarded ? denied : ok, 60);
        check("access.probe", "Anonymous request", suite, "passed", 1);
      }
      for (const p of failed) {
        await send(suite, p.rule, "anonymous", p.request, p.response, 180);
        const f = inStack(project, finding(project.id, run.session.id, endpoint, p));
        run.findings.push(f);
        run.session.counts = count(run.findings);
        emit(run, "finding", f);
      }
      if (suite === "injection") {
        for (const value of payloads) {
          await send(suite, "sqli.error-based", "anonymous", probe(value), res(200, "[]", "application/json", 3 + Math.floor(Math.random() * 30)), 70);
        }
        for (let i = 0; i < db.flood; i += 1) {
          n += 1;
          run.requestCount = n;
          sent["sqli.error-based"] += 1;
          emit(run, "request", { n, suite, rule_id: "sqli.error-based", identity: "anonymous", request: probe(`fuzz-${i}`) });
          emit(run, "response", { n, response: res(i % 37 === 0 ? 400 : 200, "[]", "application/json", i % 50) });
          if (i % 250 === 249) await pause(run, 120);
        }
        for (let i = 0; i < 6; i += 1) await send(suite, "sqli.boolean", "anonymous", probe(i % 2 ? "1 AND 1=2" : "1 AND 1=1"), ok, 30);
        for (const value of ["{{191*7}}", "<%= 191*7 %>"]) await send(suite, "ssti.computed", "anonymous", probe(value), ok, 30);
        verdict("sqli.error-based", "SQL injection (database errors)", "passed");
        verdict("sqli.boolean", "SQL injection (true/false conditions)", "inconclusive", "The answers changed between identical requests, so they could not be compared.");
        verdict("ssti.computed", "Server-side template injection", "passed");
        verdict("ssrf.callback", "Server-side request forgery", "skipped", "No input of this endpoint is used as a URL.");
      } else if (suite === "validation") {
        await send(suite, "validation.stack-trace", "anonymous", probe("[object]"), ok, 60);
        await send(suite, "validation.missing-field", "anonymous", req(endpoint.method, path), res(400, '{"error":"missing"}'), 60);
        verdict("validation.stack-trace", "Error details in responses", "passed");
        verdict("validation.missing-field", "Missing required input", "passed");
        verdict("validation.malformed-body", "Malformed body", "skipped", "This method has no body to send one in.");
      } else if (suite === "authentication") {
        if (!guarded) {
          for (const [rule, title] of [["auth.missing", "Access without credentials"], ["auth.invalid-credentials", "Invalid credentials"]]) {
            verdict(rule, title, "skipped", "Nothing says this endpoint requires a sign-in.");
          }
        } else {
          await send(suite, "auth.invalid-credentials", "anonymous", req(endpoint.method, path, { authorization: "Bearer pc-not-a-real-credential" }), denied, 60);
          // Judged from the anonymous request, so it sends nothing of its own.
          verdict("auth.missing", "Access without credentials", "passed");
          verdict("auth.invalid-credentials", "Invalid credentials", "passed");
        }
      } else if (suite === "authorization") {
        const owned = endpoint.path.includes(":id");
        const admin = endpoint.path.startsWith("/admin");
        const rule = owned ? "authz.idor" : "authz.role-bypass";
        const cells = [];
        for (const identity of ["anonymous", "user", "other", "admin"]) {
          for (const owner of owned ? ["user", "other"] : [null]) {
            const expected = !guarded && !admin ? "allow" : identity === "anonymous" ? "deny" : identity === "admin" ? "allow" : admin ? "deny" : !owned || identity === owner ? "allow" : "deny";
            const actual = !guarded ? "allow" : identity === "anonymous" ? "deny" : "allow";
            const status = actual === "allow" ? 200 : 401;
            const target = owned ? endpoint.path.replace(":id", owner === "other" ? "2" : "1") : path;
            await send(suite, rule, identity, req(endpoint.method, target), res(status, status === 200 ? '{"ok":true}' : '{"error":"unauthorized"}'), 60);
            cells.push({ identity, resource_owner: owner, expected, actual, status, violation: expected === "deny" && actual === "allow" });
          }
        }
        run.matrix = { endpoint_id: endpoint.id, cells, basis: owned || admin ? "guessed from the path" : "proofcell.json" };
        emit(run, "matrix", run.matrix);
        if (owned) {
          verdict("authz.idor", "Another user's resource", "passed");
          verdict("authz.role-bypass", "Role restriction", "skipped", "The endpoint requires no role above user.");
        } else {
          verdict("authz.role-bypass", "Role restriction", "passed");
          verdict("authz.idor", "Another user's resource", "skipped", "The route has no parameter that an identity owns.");
        }
      } else if (suite === "canary") {
        // Sends nothing: it judges every response, log line and callback of the run.
        verdict("canary.leak", "Planted secrets", "passed");
      }
      // A check is named after what it tries, not after what it found.
      for (const p of failed) check(p.rule, CHECK_TITLES[p.rule], suite, "failed", sent[p.rule]);
    }
    if (suites.includes("static") && !refused) {
      const before = run.findings.length;
      for (const p of problems.filter((x) => x.trace.length && !project.name.includes("fixed"))) {
        if (python(project) && semgrepGap()) continue;
        const own = inStack(project, finding(project.id, run.session.id, endpoint, p, "static"));
        const f = python(project) ? { ...own, tool: "semgrep" } : own;
        run.findings.push(f);
        run.session.counts = count(run.findings);
        emit(run, "finding", f);
      }
      const added = run.findings.length - before;
      const title = "Source analysis of the files this endpoint uses";
      const gap = semgrepGap();
      if (python(project) && gap) check("static", title, "static", "inconclusive", 0, "0 files read, 0 findings");
      else check("static", title, "static", added ? "failed" : "passed", 0, `4 files read, ${added} findings`);
      // As the server's: a check of its own, only where Semgrep did not check the files.
      if (gap) check("static.semgrep", "Second source analysis, by Semgrep", "static", gap.outcome, 0, `Semgrep did not check these files: ${gap.why}`);
    }

    setStatus(run, "cleaning");
    clearInterval(metrics);
    await pause(run, 600);
    if (db.leftBehind) {
      leave(run);
      run.session.error = "The tests ended, but the run was not closed properly";
      setStatus(run, "failed");
      return;
    }
    update({ state: "destroyed", containers: [] });
    audit(`destroy sandbox for ${endpoint.id}`, true, null, sandbox.id);
    setStatus(run, "completed");
  } catch (error) {
    clearInterval(metrics);
    if (error.message !== "cancelled") {
      run.session.error = String(error.message);
      emit(run, "error", { message: run.session.error });
    }
    if (db.leftBehind) leave(run);
    else if (run.sandbox) update({ state: "destroyed", containers: [] });
    setStatus(run, error.message === "cancelled" ? "cancelled" : "failed");
  }
}

const CHECK_TITLES = {
  "sqli.error-based": "SQL injection (database errors)",
  "validation.stack-trace": "Error details in responses",
  "xss.reflected": "Reflected cross-site scripting",
  "path.traversal": "Path traversal",
  "cmdi.marker": "Command injection",
  "authz.idor": "Another user's resource",
  "authz.role-bypass": "Role restriction",
  "canary.leak": "Planted secrets",
};

/** The sandbox stays: no "destroyed" is ever reported for it. */
function leave(run) {
  run.session.warnings = ["the sandbox could not be removed: could not remove everything: mock network is in use"];
  emit(run, "error", { message: run.session.warnings[0] });
}

function result(run) {
  const project = db.projects.get(run.session.project_id);
  return {
    session: run.session,
    project_name: project?.name ?? "",
    endpoint: ENDPOINTS.find((e) => e.id === run.session.endpoint_id) ?? null,
    graph: run.graph,
    sandbox: run.sandbox,
    checks: run.checks,
    matrix: run.matrix,
    findings: sortFindings(run.findings),
    request_count: run.requestCount,
  };
}

function diff(after) {
  const before = [...db.sessions.values()]
    .filter(
      (o) =>
        o !== after &&
        o.session.status === "completed" &&
        o.session.endpoint_id === after.session.endpoint_id &&
        o.session.project_id === after.session.project_id &&
        o.session.created_at < after.session.created_at,
    )
    .pop();
  if (!before) return null;
  const had = new Set(before.findings.map((f) => f.fingerprint));
  const has = new Set(after.findings.map((f) => f.fingerprint));
  const gone = before.findings.filter((f) => !has.has(f.fingerprint));
  const ran = new Set(after.session.suites);
  return {
    before: before.session,
    after: after.session,
    fixed: gone.filter((f) => ran.has(f.evidence.request ? "validation" : "static")),
    new: after.findings.filter((f) => !had.has(f.fingerprint)),
    remaining: after.findings.filter((f) => had.has(f.fingerprint)),
    unverified: gone.filter((f) => !ran.has(f.evidence.request ? "validation" : "static")),
  };
}

// ---------------------------------------------------------------------- HTTP

class Problem extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}
const need = (value, what) => {
  if (!value) throw new Problem(404, `No such ${what}.`);
  return value;
};

async function route(method, url, body) {
  const parts = url.pathname.split("/").slice(2).map(decodeURIComponent);
  const q = url.searchParams;
  const [head, id, sub] = parts;
  const project = () => need(db.projects.get(id), "project");
  const run = () => need(db.sessions.get(id), "session");

  if (head === "__mock" && id === "reset" && method === "POST") return (reset(body), { ok: true });
  if (head === "samples") {
    const samples = [];
    for (const name of ["vuln-express", "vuln-fastapi"]) {
      const path = join(FIXTURES, name);
      const stack = await stackOf(path);
      if (stack) samples.push({ name, stack, path });
    }
    return { samples };
  }
  if (head === "semgrep") return id === "install" && method === "POST" ? installSemgrep(body) : semgrepStatus();
  if (head === "health") return { ok: true, version: "mock", docker: db.docker, docker_version: db.docker ? "29.6.1 (mock)" : null, kill_switch: db.kill, mock: true };
  if (head === "stats") {
    const sessions = [...db.sessions.values()].map((s) => s.session).reverse();
    return { projects: db.projects.size, sessions: sessions.length, findings: count(openFindings()), recent_sessions: sessions.slice(0, 8) };
  }
  if (head === "fs") {
    const path = resolve(q.get("path") || FIXTURES);
    if (!inside(FIXTURES, path)) throw new Problem(400, "The mock server only browses the fixtures folder.");
    const entries = await readdir(path, { withFileTypes: true }).catch(() => null);
    if (!entries) throw new Problem(400, "No folder at that path.");
    const dirs = [];
    for (const e of entries.filter((x) => x.isDirectory() && x.name !== "node_modules")) {
      const full = join(path, e.name);
      dirs.push({ name: e.name, path: full, is_project: !!(await stackOf(full)) });
    }
    return { path, parent: path === FIXTURES ? null : dirname(path), roots: [FIXTURES], dirs };
  }
  if (head === "projects" && !id) {
    if (method === "GET") return [...db.projects.values()].reverse();
    if (typeof body.path !== "string") throw new Problem(400, "A path is required.");
    const path = resolve(body.path);
    if (!inside(FIXTURES, path)) throw new Problem(400, "The mock server only imports folders under fixtures/.");
    const stack = await stackOf(path);
    if (!stack) throw new Problem(400, "That folder has neither a package.json nor a Python requirements file.");
    await sleep(400);
    return addProject(path, body.name, stack);
  }
  if (head === "projects") {
    const p = project();
    if (!sub && method === "GET") return p;
    if (!sub && method === "DELETE") {
      db.projects.delete(p.id);
      db.scans.delete(p.id);
      for (const [key, s] of db.sessions) if (s.session.project_id === p.id) db.sessions.delete(key);
      audit(`remove project ${p.name}`);
      return null;
    }
    if (sub === "sync" && method === "POST") return (db.checked.delete(p.id), (p.copied_at = now()), p);
    if (sub === "sbom") return sbom(await dependencies(p));
    if (sub === "dependencies" && !parts[3] && method === "GET") return dependencies(p);
    if (sub === "dependencies" && parts[3] === "check" && method === "POST") {
      if (body.allow_network !== true) throw new Problem(400, "allow_network must be true.");
      await sleep(600);
      if (db.deps === "unreachable") throw new Problem(502, "api.osv.dev could not be reached.");
      db.checked.set(p.id, check(await dependencies(p)));
      audit(`check dependencies of ${p.name}`);
      return dependencies(p);
    }
    if (sub === "tree") return tree(p.source_path);
    if (sub === "file") {
      const full = resolve(p.source_path, q.get("path") ?? "");
      if (!inside(p.source_path, full) || /(^|[\\/])\.env/.test(full)) throw new Problem(400, "That path is not part of the project.");
      const content = await readFile(full, "utf8").catch(() => null);
      if (content === null) throw new Problem(404, "No such file.");
      return { path: q.get("path"), content };
    }
    if (sub === "config") return config(p);
    if (sub === "samples") {
      const endpoint = q.get("endpoint") ?? "";
      if (method === "DELETE") return writeSample(p, endpoint, null);
      need(ENDPOINTS.find((e) => e.id === endpoint), "endpoint");
      if (method === "PUT") return writeSample(p, endpoint, body);
      return { sample: await sampleOf(p, endpoint) };
    }
    if (sub === "settings") {
      if (method === "PUT") return saveSettings(p, body.text);
      if (method === "DELETE") return (db.settings.delete(p.id), (p.copied_at = now()), audit(`drop saved settings of ${p.name}`), p);
      return { text: db.settings.get(p.id) ?? (await ownSettings(p)), saved: db.settings.has(p.id) };
    }
    if (sub === "endpoints") return inStack(p, endpointList());
    if (sub === "graph") return inStack(p, graph(need(ENDPOINTS.find((e) => e.id === q.get("endpoint")), "endpoint")));
    if (sub === "scan" && method === "POST") {
      await sleep(600);
      audit(`scan source of ${p.name}`);
      return sortFindings(p.name.includes("fixed") ? [] : scan(p));
    }
  }
  if (head === "sessions" && !id) {
    if (method === "GET") {
      const project_id = q.get("project");
      return [...db.sessions.values()].map((s) => s.session).filter((s) => !project_id || s.project_id === project_id).reverse();
    }
    const p = need(db.projects.get(body.project_id), "project");
    const endpoint = need(ENDPOINTS.find((e) => e.id === body.endpoint_id), "endpoint");
    if (db.kill) {
      audit(`start ${endpoint.id}`, false, "kill switch engaged");
      throw new Problem(409, "The kill switch is engaged.");
    }
    if (!db.docker) throw new Problem(503, "Docker is not running.");
    const session = { id: randomUUID(), project_id: p.id, endpoint_id: endpoint.id, status: "queued", suites: body.suites ?? [], created_at: now(), finished_at: null, error: null, warnings: [], counts: zero(), checks: null };
    const state = { session, events: [], clients: new Set(), findings: [], checks: [], graph: null, sandbox: null, matrix: null, requestCount: 0, cancelled: false };
    db.sessions.set(session.id, state);
    audit(`start run ${endpoint.id}`, true, null, session.id);
    void simulate(state, p, endpoint);
    return session;
  }
  if (head === "sessions") {
    const s = run();
    if (!sub) return s.session;
    if (sub === "result") return result(s);
    if (sub === "diff") return need(diff(s), "earlier completed run of this endpoint");
    if (sub === "events") return s.events.filter((e) => e.seq > Number(q.get("after") ?? 0));
    if (sub === "cancel" && method === "POST") {
      if (!["completed", "failed", "cancelled"].includes(s.session.status)) {
        s.cancelled = true;
        audit(`cancel run ${s.session.endpoint_id}`, true, null, s.session.id);
        await sleep(200);
      }
      return s.session;
    }
  }
  if (head === "findings" && !id) {
    const list = q.get("session") ? allFindings().filter((f) => f.session_id === q.get("session")) : openFindings();
    return sortFindings(list.filter((f) => !q.get("project") || f.project_id === q.get("project")));
  }
  if (head === "findings" && sub === "replay") {
    const f = need(allFindings().find((x) => x.id === id), "finding");
    if (db.kill) throw new Problem(409, "The kill switch is engaged.");
    if (!db.docker) throw new Problem(503, "Docker is not running.");
    await sleep(1500);
    audit(`replay ${f.rule_id}`);
    return { request: f.evidence.request, response: f.evidence.response, reproduced: f.rule_id === "cmdi.marker" ? null : true };
  }
  if (head === "audit") return db.audit.slice(0, Number(q.get("limit") ?? 200));
  if (head === "kill" && method === "POST") {
    db.kill = body.engaged === true;
    audit(db.kill ? "engage kill switch" : "release kill switch");
    if (db.kill) db.sessions.forEach((s) => (s.cancelled = true));
    return { kill_switch: db.kill };
  }
  throw new Problem(404, "No such route.");
}

const server = createServer(async (request, response) => {
  const url = new URL(request.url ?? "/", `http://127.0.0.1:${PORT}`);
  const json = (status, value) => {
    response.writeHead(status, { "content-type": "application/json" });
    response.end(value === null ? undefined : JSON.stringify(value));
  };
  try {
    // The same refusals as the real server, so proxy mistakes show up here.
    const hosts = [`127.0.0.1:${PORT}`, `localhost:${PORT}`];
    const origin = request.headers.origin;
    if (!hosts.includes(request.headers.host ?? "")) throw new Problem(403, "Unknown host.");
    if (origin && !hosts.map((h) => `http://${h}`).includes(origin)) throw new Problem(403, "Unknown origin.");
    if (request.method !== "GET" && !(request.headers["content-type"] ?? "").startsWith("application/json")) {
      throw new Problem(403, "Bodies must be application/json.");
    }

    const stream = url.pathname.match(/^\/api\/sessions\/([^/]+)\/stream$/);
    if (stream) {
      const run = need(db.sessions.get(stream[1]), "session");
      response.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache" });
      const after = Number(request.headers["last-event-id"] ?? 0);
      for (const event of run.events) if (event.seq > after) send(response, event);
      if (["completed", "failed", "cancelled"].includes(run.session.status)) return response.end();
      run.clients.add(response);
      request.on("close", () => run.clients.delete(response));
      return;
    }

    const report = url.pathname.match(/^\/api\/sessions\/([^/]+)\/report$/);
    if (report) return exportReport(response, need(db.sessions.get(report[1]), "session"), url.searchParams.get("format") ?? "json");

    const bill = url.pathname.match(/^\/api\/projects\/([^/]+)\/sbom$/);
    if (bill) {
      const body = await route(request.method, url, {});
      response.writeHead(200, { "content-type": "application/vnd.cyclonedx+json", "content-disposition": `attachment; filename="proofcell-${bill[1].slice(0, 8)}.cdx.json"` });
      return response.end(JSON.stringify(body, null, 2));
    }

    let raw = "";
    for await (const chunk of request) raw += chunk;
    const value = await route(request.method, url, raw ? JSON.parse(raw) : {});
    json(value === null ? 204 : 200, value);
  } catch (error) {
    json(error.status ?? 500, { error: error.message });
  }
});

function exportReport(response, run, format) {
  const data = result(run);
  const md = [`# Mock report: ${data.session.endpoint_id}`, "", ...data.findings.map((f) => `- ${f.severity}: ${f.title}`)].join("\n");
  const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  const [type, body] =
    format === "md"
      ? ["text/markdown", md]
      : format === "html"
        ? ["text/html", `<!doctype html><meta charset="utf-8"><title>Mock report</title><pre>${esc(md)}</pre>`]
        : ["application/json", JSON.stringify(data, null, 2)];
  response.writeHead(200, {
    "content-type": `${type}; charset=utf-8`,
    "content-disposition": `attachment; filename="proofcell-${run.session.id.slice(0, 8)}.${format}"`,
  });
  response.end(body);
}

reset();
server.listen(PORT, "127.0.0.1", () => console.log(`Proofcell MOCK server on http://127.0.0.1:${PORT}`));
