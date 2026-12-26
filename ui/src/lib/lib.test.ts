import { describe, expect, it } from "vitest";
import type { Endpoint, Finding, Session } from "../api/types";
import { matchesExchange } from "../features/run/exchangeFilter";
import { countOutcomes, sortChecks } from "./checks";
import { filterEndpoints, filterFindings, filterSessions, onePerProblem, severityList, matchedFirst, shownMiddleware, unseenMatches } from "./filters";
import { formatAgo, formatBytes, formatDuration, plural } from "./format";
import { MAP_MARGIN, MIN_ZOOM, bigFolders, shortPath, collapseFolders, fitLayout, layoutGraph, NODE_HEIGHT, NODE_WIDTH, startupOnly, THROUGH, topView, trace, withoutStartup, unsureFolder } from "./graph";
import { matrixVerdict, toGrid } from "./matrix";
import { phases } from "./phases";
import { proofNeedles, segments } from "./proof";
import { countSeverities } from "./severity";
import { clip, reveal, stripAnsi, inlineCode, errorHeadline } from "./text";
import { buildTree } from "./tree";
import { requestMessage, responseMessage } from "./wire";

const endpoint = (method: string, path: string, extra: Partial<Endpoint> = {}): Endpoint => ({
  id: `${method} ${path}`,
  method,
  path,
  file: "server.js",
  line: 1,
  handler: null,
  handler_file: null,
  handler_line: null,
  middlewares: [],
  params: [],
  ...extra,
});

const finding = (severity: Finding["severity"], extra: Partial<Finding> = {}): Finding => ({
  id: severity,
  project_id: "p",
  session_id: null,
  source: "dynamic",
  rule_id: "r",
  title: severity,
  severity,
  confidence: "high",
  cwe: "CWE-1",
  file: null,
  line: null,
  endpoint_id: null,
  param: null,
  fingerprint: severity,
  description: "",
  evidence: { request: null, response: null, trace: [], highlights: [], note: null },
  recommendation: "",
  ...extra,
});

describe("following a line on the map", () => {
  const edges = [
    { from: "endpoint", to: "a" },
    { from: "a", to: "b" },
    { from: "c", to: "b" },
  ];

  it("brings forward a box's lines, both ways, and the boxes at their ends", () => {
    const { lit, near } = trace(edges, { node: "a" });
    expect(edges.filter(lit)).toEqual(edges.slice(0, 2));
    expect([...near].sort()).toEqual(["a", "b", "endpoint"]);
  });

  it("brings forward one line alone, and nothing when nothing is pointed at", () => {
    expect(edges.filter(trace(edges, { from: "c", to: "b" }).lit)).toEqual(edges.slice(2));
    expect(trace(edges, null).near.size).toBe(0);
    expect(trace(edges, { node: "folded away" }).near.size).toBe(0);
  });
});

describe("filters", () => {
  it("names what matched only where method, path and file do not show it", () => {
    const endpoint = { ...(endpoints[0] as Endpoint), method: "GET", path: "/users/:id", file: "routes/users.js", handler_file: null, middlewares: ["requireAuth", "isAdmin"], params: [{ name: "id", location: "path" as const, file: "routes/users.js", line: 1 }, { name: "token", location: "query" as const, file: "routes/users.js", line: 1 }] };
    expect(unseenMatches(endpoint, "")).toEqual([]);
    expect(unseenMatches(endpoint, "users get")).toEqual([]);
    expect(unseenMatches(endpoint, "users ADMIN")).toEqual(["isAdmin"]);
    expect(unseenMatches(endpoint, "token")).toEqual(["token"]);
    expect(unseenMatches(endpoint, "id")).toEqual([]);
  });

  it("shows the middleware the filter asked for, else the first", () => {
    const names = ["json()", "requireAuth", "isAdmin"];
    expect(shownMiddleware(names, "")).toBe(0);
    expect(shownMiddleware(names, "get ADMIN")).toBe(2);
    expect(shownMiddleware(names, "nothing")).toBe(0);
    expect(shownMiddleware([], "x")).toBe(0);
  });

  const endpoints = [
    endpoint("GET", "/users/:id", { middlewares: ["requireAuth"] }),
    endpoint("POST", "/tools/ping", { file: "routes/tools.js", params: [{ name: "host", location: "body", file: "x", line: 1 }] }),
  ];

  it("matches every word against method, path, file, middleware and inputs", () => {
    expect(filterEndpoints(endpoints, "  ")).toHaveLength(2);
    expect(filterEndpoints(endpoints, "get auth").map((e) => e.method)).toEqual(["GET"]);
    expect(filterEndpoints(endpoints, "HOST tools").map((e) => e.method)).toEqual(["POST"]);
    expect(filterEndpoints(endpoints, "get tools")).toHaveLength(0);
  });

  it("filters findings and sorts the most severe first", () => {
    const list = [finding("low"), finding("critical", { project_id: "q" }), finding("high", { source: "static", cwe: "CWE-89" })];
    expect(filterFindings(list, {}).map((f) => f.severity)).toEqual(["critical", "high", "low"]);
    expect(filterFindings(list, { severity: ["low", "high"] })).toHaveLength(2);
    expect(filterFindings(list, { source: "static" })).toHaveLength(1);
    expect(filterFindings(list, { project: "q" })).toHaveLength(1);
    expect(filterFindings(list, { q: "cwe-89" })).toHaveLength(1);
  });

  it("filters sessions by project, status and text", () => {
    const session = { project_id: "p", status: "failed", endpoint_id: "GET /x", error: "boom" } as Session;
    expect(filterSessions([session], { project: "p", status: "failed", q: "boom" })).toHaveLength(1);
    expect(filterSessions([session], { status: "completed" })).toHaveLength(0);
  });

  it("keeps only known severities from the address bar", () => {
    expect(severityList("high,critical,nonsense")).toEqual(["critical", "high"]);
    expect(severityList(["low"])).toEqual(["low"]);
    expect(severityList("")).toBeUndefined();
    expect(severityList(5)).toBeUndefined();
  });
});

describe("one row per problem", () => {
  it("keeps the first copy, and keeps apart other projects and the source scan", () => {
    const copy = (id: string, extra: Partial<Finding> = {}) => finding("high", { id, fingerprint: "same", ...extra });
    const list = [copy("new"), copy("old"), copy("elsewhere", { project_id: "q" }), copy("scanned", { source: "static" })];
    expect(onePerProblem(list).map((f) => f.id)).toEqual(["new", "elsewhere", "scanned"]);
  });
});

describe("format", () => {
  it("formats sizes, durations, ages and counts", () => {
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(536_870_912)).toBe("512 MiB");
    expect(formatBytes(-1)).toBe("-");
    expect(formatDuration(45)).toBe("45 ms");
    expect(formatDuration(1500)).toBe("1.5 s");
    expect(formatDuration(125_000)).toBe("2 m 05 s");
    const now = Date.parse("2026-01-02T00:00:00Z");
    expect(formatAgo("2026-01-01T23:59:50Z", now)).toBe("just now");
    expect(formatAgo("2026-01-01T22:00:00Z", now)).toBe("2 h ago");
    expect(plural(1, "run")).toBe("1 run");
    expect(plural(1200, "run")).toBe("1,200 runs");
  });

  it("counts severities and outcomes", () => {
    expect(countSeverities([finding("high"), finding("high"), finding("info")])).toMatchObject({ high: 2, info: 1, low: 0 });
    const check = (outcome: "passed" | "failed" | "skipped") => ({ rule_id: outcome, title: outcome, suite: "injection" as const, outcome, requests: 0, note: null });
    const checks = [check("passed"), check("skipped"), check("failed")];
    expect(sortChecks(checks).map((c) => c.outcome)).toEqual(["failed", "skipped", "passed"]);
    expect(countOutcomes(checks)).toEqual({ failed: 1, inconclusive: 0, skipped: 1, passed: 1 });
  });
});

describe("hostile text", () => {
  it("spells out characters that could hide or reorder what is read", () => {
    expect(reveal("a\u202eb\u200bc\rd\u001be\u0000")).toBe("a\\u202eb\\u200bc\\rd\\ee\\u0000");
    expect(reveal("line\n\ttab <script>")).toBe("line\n\ttab <script>");
  });

  it("strips terminal colours and clips long text", () => {
    expect(stripAnsi("\u001b[31mred\u001b[0m")).toBe("red");
    expect(clip("abcdef", 3)).toEqual({ text: "abc", clipped: true });
    expect(clip("ab", 3)).toEqual({ text: "ab", clipped: false });
  });
});

describe("proof marking", () => {
  const evidence = (path: string, body: string | null = null) => ({
    request: { method: "GET", path, headers: {}, body },
    response: null,
    trace: [], highlights: [],
    note: null,
  });

  it("prefers what the server named", () => {
    expect(proofNeedles({ ...evidence("/a?q=ignored"), highlights: ["canary"] })).toEqual(["canary"]);
  });

  it("otherwise marks sent values that are long enough to mean something", () => {
    expect(proofNeedles(evidence("/users/greet?name=%3Cscript%3E&x=ab"))).toEqual(["<script>"]);
    expect(proofNeedles(evidence("/files/..%2F..%2Fsecret"))).toEqual(["../../secret"]);
    expect(proofNeedles(evidence("/p", '{"host":"x; id","n":[{"deep":"value"}]}'))).toEqual(["x; id", "value"]);
    expect(proofNeedles(evidence("/p", "a=formvalue"))).toEqual(["formvalue"]);
    expect(proofNeedles({ request: null, response: null, trace: [], highlights: [], note: null })).toEqual([]);
  });

  it("survives a path that is not valid encoding", () => {
    expect(() => proofNeedles(evidence("/a/%E0%A4%A"))).not.toThrow();
  });

  it("splits text into marked and unmarked parts, merging overlaps", () => {
    expect(segments("aaXYZbbXYZ", ["XYZ", "YZb"])).toEqual([
      { text: "aa", hit: false },
      { text: "XYZb", hit: true },
      { text: "b", hit: false },
      { text: "XYZ", hit: true },
    ]);
    expect(segments("abc", [])).toEqual([{ text: "abc", hit: false }]);
    expect(segments("", ["x"])).toEqual([]);
  });
});

describe("wire", () => {
  it("shows a repeated set-cookie header on its own lines", () => {
    const message = responseMessage({ status: 200, headers: { "set-cookie": "a=1\nb=2" }, body: "", truncated: false, duration_ms: 1 });
    expect(message.headers).toEqual([
      ["set-cookie", "a=1"],
      ["set-cookie", "b=2"],
    ]);
    expect(requestMessage({ method: "GET", path: "/x", headers: {}, body: null }).start).toBe("GET /x HTTP/1.1");
  });
});

describe("phases", () => {
  const at = (seconds: number) => new Date(seconds * 1000).toISOString();
  const run = (...statuses: [string, number][]) => statuses.map(([status, s]) => ({ status: status as Session["status"], ts: at(s) }));

  it("times finished steps and the one in progress", () => {
    const result = phases(run(["queued", 0], ["analyzing", 1], ["building", 3]), 8000);
    expect(result.map((p) => p.state)).toEqual(["done", "done", "active", "pending", "pending", "pending"]);
    expect(result.map((p) => p.ms)).toEqual([1000, 2000, 5000, null, null, null]);
  });

  it("marks everything done when completed", () => {
    const result = phases(run(["queued", 0], ["testing", 1], ["cleaning", 2], ["completed", 3]), 9000);
    expect(result.every((p) => p.state === "done")).toBe(true);
  });

  it("blames the step that was running when a run failed, not the cleanup", () => {
    const result = phases(run(["queued", 0], ["analyzing", 1], ["building", 2], ["cleaning", 5], ["failed", 6]), 9000);
    expect(result.map((p) => p.state)).toEqual(["done", "done", "stopped", "pending", "pending", "done"]);
  });

  it("is all pending before the first status", () => {
    expect(phases([], 0).every((p) => p.state === "pending")).toBe(true);
  });
});

describe("folders read at run time", () => {
  const read = (label: string) => ({ id: `file:${label}`, kind: "file" as const, label, status: "real" as const, file: null, note: null });
  const graph = (labels: string[]) => ({ nodes: labels.map(read), edges: [] });
  const many = Array.from({ length: 7 }, (_, i) => `web/src/app/p${i}`);

  it("leaves a handful as they are", () => {
    expect(bigFolders(graph(many))).toEqual([]);
  });

  it("puts those under one top folder in a box named after what they share", () => {
    const folders = bigFolders(graph([...many, "web/src/assets", "data/a", "data/b", "config"]));
    expect(folders.map((f) => [f.label, f.members.length, f.of])).toEqual([
      ["web/src/", 8, "folder"],
      ["data/", 2, "folder"],
    ]);
  });

  it("does not take a missing or a stand-in file for a folder", () => {
    const nodes = [...many, "a/b", "a/c"].map((label) => ({ ...read(label), status: "mocked" as const }));
    expect(bigFolders({ nodes, edges: [] })).toEqual([]);
  });
});

describe("folders that only may be used", () => {
  const read = (label: string, unsure: boolean) => ({ id: `file:${label}`, kind: "file" as const, label, status: "real" as const, file: null, note: null, use_uncertain: unsure });

  it("are told apart from code and from folders that are used", () => {
    expect(unsureFolder(read("web/a", true))).toBe(true);
    expect(unsureFolder(read("web/a", false))).toBe(false);
    expect(unsureFolder({ ...read("lib/a.js", true), file: "lib/a.js" })).toBe(false);
  });

  it("make one dashed box only when there is no use of any of them", () => {
    const boxed = (unsure: (i: number) => boolean) => {
      const graph = { nodes: Array.from({ length: 9 }, (_, i) => read(`web/p${i}`, unsure(i))), edges: [] };
      return collapseFolders(graph, bigFolders(graph), new Set()).nodes[0]?.use_uncertain;
    };
    expect(boxed(() => true)).toBe(true);
    expect(boxed((i) => i > 0)).toBeUndefined();
  });
});

describe("a path cut to fit", () => {
  it("keeps the last part and drops from the middle", () => {
    expect(shortPath("server.js", 18)).toBe("server.js");
    expect(shortPath("frontend/src/app/about", 18)).toBe("frontend/…/about");
    expect(shortPath("frontend/src/app/", 16)).toBe("frontend/…/app/");
    expect(shortPath("GET /rest/products/search", 18)).toBe("GET /rest/…/search");
  });

  it("keeps the end of a last part that is too long by itself", () => {
    const cut = shortPath("frontend/src/app/challenge-solved-notification", 18);
    expect(cut).toHaveLength(18);
    expect(cut.endsWith("notification")).toBe(true);
    expect(shortPath("@ai-sdk/openai-compatible", 18)).toBe("…openai-compatible");
  });
});

describe("phases after a failed clean-up", () => {
  const history = ["queued", "testing", "cleaning", "failed"].map((status, i) => ({
    status: status as Session["status"],
    ts: new Date(i * 1000).toISOString(),
  }));
  const states = (onlyCleanup: boolean) =>
    Object.fromEntries(phases(history, 9000, { onlyCleanup }).map((p) => [p.id, p.state]));

  it("marks the clean-up as the step that failed, and not the testing before it", () => {
    expect(states(true)).toMatchObject({ testing: "done", cleaning: "stopped" });
  });

  it("marks both when the tests had failed as well", () => {
    expect(states(false)).toMatchObject({ testing: "stopped", cleaning: "stopped" });
  });
});

describe("structures", () => {
  it("builds a tree with folders first from a flat list", () => {
    const tree = buildTree([
      { path: "z.js", dir: false, size: 1 },
      { path: "routes\\users.js", dir: false, size: 2 },
      { path: "public", dir: true, size: 0 },
      { path: "a/b/c.js", dir: false, size: 3 },
    ]);
    expect(tree.map((n) => n.name)).toEqual(["a", "public", "routes", "z.js"]);
    expect(tree[0]?.children[0]?.children[0]?.path).toBe("a/b/c.js");
    expect(tree[2]?.children[0]?.path).toBe("routes/users.js");
  });

  it("lays out a graph top down and drops edges to unknown nodes", () => {
    const node = (id: string) => ({ id, kind: "file" as const, label: id, status: "real" as const, file: null, note: null });
    const { nodes, edges } = layoutGraph({
      nodes: [node("a"), node("b")],
      edges: [
        { from: "a", to: "b", kind: "imports" },
        { from: "a", to: "ghost", kind: "imports" },
      ],
    });
    expect(edges).toHaveLength(1);
    const [first, second] = nodes;
    expect(second?.y).toBeGreaterThan(first?.y ?? Infinity);
  });

  it("arranges the access matrix by who asked and whose resource", () => {
    const cell = (identity: "user" | "anonymous", resource_owner: "user" | "other", violation = false) => ({
      identity,
      resource_owner,
      expected: "deny" as const,
      actual: "allow" as const,
      status: 200,
      violation,
    });
    const grid = toGrid({ endpoint_id: "x", basis: "guess", cells: [cell("user", "other", true), cell("anonymous", "user")] });
    expect(grid.owners).toEqual(["user", "other"]);
    expect(grid.rows.map((r) => r.identity)).toEqual(["anonymous", "user"]);
    expect(grid.rows[0]?.cells[1]).toBeNull();
    expect(grid.violations).toBe(1);
    expect(matrixVerdict(grid)).toBe("1 violation");
  });

  it("does not call answers nobody had an expectation for free of violations", () => {
    const cell = (expected: "allow" | "unknown") => ({
      identity: "user" as const,
      resource_owner: null,
      expected,
      actual: "allow" as const,
      status: 200,
      violation: false,
    });
    const verdict = (...cells: ReturnType<typeof cell>[]) => matrixVerdict(toGrid({ endpoint_id: "x", basis: "", cells }));
    expect(verdict(cell("unknown"), cell("unknown"))).toBe("Not judged");
    expect(verdict(cell("allow"), cell("unknown"))).toBe("0 violations, 1 not judged");
  });

  it("filters the request stream by suite and response class", () => {
    const exchange = { suite: "injection", response: { status: 503 } } as never;
    expect(matchesExchange(exchange, "", "5xx")).toBe(true);
    expect(matchesExchange(exchange, "canary", "all")).toBe(false);
    expect(matchesExchange(exchange, "injection", "none")).toBe(false);
    expect(matchesExchange({ suite: "injection", response: null } as never, "", "none")).toBe(true);
  });
});

describe("inline code", () => {
  it("turns only balanced single backticks into code", () => {
    expect(inlineCode("Query `host` reaches `exec`.")).toEqual([
      { text: "Query ", code: false },
      { text: "host", code: true },
      { text: " reaches ", code: false },
      { text: "exec", code: true },
      { text: ".", code: false },
    ]);
    for (const plain of ["one ` alone", "``` fenced ```", "across `two\nlines`"]) {
      expect(inlineCode(plain)).toEqual([{ text: plain, code: false }]);
    }
  });
});

describe("dependency layout", () => {
  it("wraps a wide rank into rows of four at most", () => {
    const node = (id: string) => ({ id, kind: "file" as const, label: id, status: "real" as const, file: null, note: null });
    const leaves = Array.from({ length: 10 }, (_, i) => `f${i}`);
    const { nodes } = layoutGraph({
      nodes: [node("root"), ...leaves.map(node)],
      edges: leaves.map((to) => ({ from: "root", to, kind: "imports" })),
    });
    const perRow = new Map<number, number>();
    for (const placed of nodes) perRow.set(placed.y, (perRow.get(placed.y) ?? 0) + 1);
    expect(Math.max(...perRow.values())).toBeLessThanOrEqual(4);
  });
});

describe("phase durations", () => {
  it("ends a step at the next status even within the same millisecond", () => {
    const at = (status: "running" | "testing" | "cleaning", ts: string) => ({ status, ts });
    const result = phases(
      [at("running", "2026-12-22T20:32:50.470523Z"), at("testing", "2026-12-22T20:32:50.470961Z"), at("cleaning", "2026-12-22T20:32:55.380Z")],
      0,
    );
    expect(result.find((p) => p.id === "running")?.ms).toBe(0);
    expect(result.find((p) => p.id === "testing")?.ms).toBe(4910);
  });
});

describe("error headline", () => {
  it("keeps what happened and the error, not the stack", () => {
    const text = "app stopped while starting (exit code 1):\n/app/server.js:4\nthrow new Error(1);\n^\n\nError: cannot start\n    at x";
    expect(errorHeadline(text)).toBe("app stopped while starting (exit code 1): Error: cannot start");
    expect(errorHeadline("Docker is not running")).toBe("Docker is not running");
  });

  it("skips the lines that only say where, and completes a line that announces", () => {
    expect(errorHeadline("node:internal/loader:1228\n  throw err;\n  ^\n\nError: no module\n    at x")).toBe("Error: no module");
    expect(errorHeadline("the app stopped with exit code 1 while handling this request:\nout of memory")).toBe(
      "the app stopped with exit code 1 while handling this request: out of memory",
    );
    expect(errorHeadline("    at only\n    at frames")).toBe("at only");
  });
});

describe("dependency map", () => {
  type Spec = { used?: boolean; status?: "real" | "mocked" | "missing"; file?: string | null };
  const node = (id: string, { used, status = "real", file = id }: Spec = {}) => ({
    id,
    kind: "file" as const,
    label: id,
    status,
    file,
    note: null,
    ...(used === undefined ? {} : { used_by_endpoint: used }),
  });
  const edge = (from: string, to: string, kind = "imports") => ({ from, to, kind });

  it("leaves out what only loads at start, and nothing when that is not said", () => {
    const plain = { nodes: [node("a"), node("b")], edges: [edge("a", "b")] };
    expect(withoutStartup(plain)).toBe(plain);
    expect(startupOnly(node("x", { used: false, status: "mocked" }))).toBe(true);
    // A missing one can be what stops the app from starting.
    expect(startupOnly(node("x", { used: false, status: "missing" }))).toBe(false);
  });

  it("keeps what is left attached through what is left out", () => {
    const graph = withoutStartup({
      nodes: [node("a", { used: true }), node("setup", { used: false }), node("deeper", { used: false }), node("b", { used: true })],
      edges: [edge("a", "setup"), edge("setup", "deeper"), edge("deeper", "setup"), edge("deeper", "b")],
    });
    expect(graph.nodes.map((n) => n.id)).toEqual(["a", "b"]);
    expect(graph.edges).toEqual([edge("a", "b", THROUGH)]);
  });

  it("closes a folder of more than eight files into one node, except the handler's file", () => {
    const files = Array.from({ length: 10 }, (_, i) => node(`routes/${i}.js`, { status: i === 3 ? "mocked" : "real" }));
    const few = Array.from({ length: 8 }, (_, i) => node(`lib/${i}.js`));
    const graph = {
      nodes: [node("e"), ...files, ...few, node("./gone", { status: "missing", file: null })],
      edges: [edge("e", "routes/0.js", "handles"), edge("routes/0.js", "routes/1.js"), edge("e", "routes/2.js"), edge("routes/2.js", "lib/0.js")],
    };
    const folders = bigFolders(graph);
    expect(folders.map((f) => [f.label, f.members.length, f.status])).toEqual([["routes/", 9, "mocked"]]);
    const closed = collapseFolders(graph, folders, new Set());
    expect(closed.nodes).toHaveLength(1 + 1 + 8 + 1 + 1);
    expect(closed.edges).toEqual([
      edge("e", "routes/0.js", "handles"),
      edge("routes/0.js", "folder:routes"),
      edge("e", "folder:routes"),
      edge("folder:routes", "lib/0.js"),
    ]);
    expect(collapseFolders(graph, folders, new Set(["folder:routes"]))).toBe(graph);
  });

  it("draws a large graph as a compact grid with no line behind a box", () => {
    const ids = Array.from({ length: 60 }, (_, i) => `n${i}`);
    const graph = {
      nodes: [{ ...node("root", { file: null }), kind: "endpoint" as const }, ...ids.map((id) => node(id))],
      // A star, chains further down, one line upwards and one along a row.
      edges: [
        ...ids.slice(0, 20).map((id) => edge("root", id)),
        ...ids.slice(20).map((id, i) => edge(`n${i % 7}`, id)),
        edge("n40", "n2"),
        edge("n3", "n4"),
      ],
    };
    const drawing = fitLayout(graph, 855);
    // Fits the panel without shrinking further than still reads.
    expect(drawing.width * MIN_ZOOM).toBeLessThanOrEqual(855 - 2 * MAP_MARGIN);
    expect(drawing.height).toBeLessThanOrEqual(Math.ceil(61 / 4 + 3) * 80);
    for (const { points } of drawing.edges) {
      for (let i = 1; i < points.length; i += 1) {
        const [a, b] = [points[i - 1], points[i]] as [{ x: number; y: number }, { x: number; y: number }];
        const behind = drawing.nodes.filter(
          (n) => Math.max(a.x, b.x) > n.x && Math.min(a.x, b.x) < n.x + NODE_WIDTH && Math.max(a.y, b.y) > n.y && Math.min(a.y, b.y) < n.y + NODE_HEIGHT,
        );
        expect(behind).toEqual([]);
      }
    }
  });

  it("draws a level too wide for any tree as a grid that fits", () => {
    const ids = Array.from({ length: 16 }, (_, i) => `n${i}`);
    // Every other one leads on, so none of those can be moved down a row.
    const graph = {
      nodes: [{ ...node("root", { file: null }), kind: "endpoint" as const }, ...ids.map((id) => node(id)), ...ids.slice(0, 7).map((id) => node(`${id}-child`))],
      edges: [...ids.map((id) => edge("root", id)), ...ids.slice(0, 7).map((id) => edge(id, `${id}-child`))],
    };
    const drawing = fitLayout(graph, 790);
    expect(drawing.width * MIN_ZOOM).toBeLessThanOrEqual(790 - 2 * MAP_MARGIN);
  });

  it("opens a drawing that does not fit at its top", () => {
    const drawing = { width: 900, height: 3000, nodes: [] };
    expect(topView(drawing, { width: 1000, height: 600 })).toMatchObject({ y: 32, zoom: 1 });
    expect(topView({ ...drawing, height: 400 }, { width: 1000, height: 600 })).toBeNull();
  });
});

describe("the inputs of a filtered row", () => {
  it("puts the input the filter asked for first, where a cut-off column still shows it", () => {
    const params = [{ name: "page" }, { name: "limit" }, { name: "coupon" }];
    expect(matchedFirst(params, "POST coup").map((p) => p.name)).toEqual(["coupon", "page", "limit"]);
    expect(matchedFirst(params, "").map((p) => p.name)).toEqual(["page", "limit", "coupon"]);
  });
});
