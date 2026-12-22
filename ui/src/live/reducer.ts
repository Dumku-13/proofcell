/**
 * Folds the session event stream into the state the live screen draws. Events are
 * applied in batches so thousands of them do not mean thousands of copies.
 */
import type {
  AuthzMatrix,
  CheckResult,
  DependencyGraph,
  Finding,
  HttpRequest,
  HttpResponse,
  Role,
  SandboxInfo,
  SandboxMetrics,
  SessionEvent,
  SessionStatus,
  Suite,
} from "../api/types";
import { isFinal } from "../lib/format";

export type LogStream = "build" | "app" | "system";
export const LOG_STREAMS: LogStream[] = ["build", "app", "system"];
export const MAX_LOG_LINES = 2000;
export const MAX_METRICS = 90;

export type Exchange = {
  n: number;
  ts: string;
  suite: Suite;
  rule_id: string;
  identity: Role | null;
  request: HttpRequest;
  response: HttpResponse | null;
  error: string | null;
};

export type LogLine = { seq: number; ts: string; line: string };

export type LiveState = {
  lastSeq: number;
  status: SessionStatus | null;
  phases: { status: SessionStatus; ts: string }[];
  logs: Record<LogStream, LogLine[]>;
  logsDropped: Record<LogStream, number>;
  graph: DependencyGraph | null;
  sandbox: SandboxInfo | null;
  metrics: SandboxMetrics[];
  exchanges: Exchange[];
  /** Request number to position in `exchanges`. */
  index: Map<number, number>;
  checks: CheckResult[];
  matrix: AuthzMatrix | null;
  findings: Finding[];
  errors: { seq: number; ts: string; message: string }[];
};

export const emptyState = (): LiveState => ({
  lastSeq: 0,
  status: null,
  phases: [],
  logs: { build: [], app: [], system: [] },
  logsDropped: { build: 0, app: 0, system: 0 },
  graph: null,
  sandbox: null,
  metrics: [],
  exchanges: [],
  index: new Map(),
  checks: [],
  matrix: null,
  findings: [],
  errors: [],
});

const EVENT_KINDS = new Set([
  "status",
  "log",
  "graph",
  "sandbox",
  "metrics",
  "request",
  "response",
  "check",
  "matrix",
  "finding",
  "error",
]);

/** Returns `null` for anything that is not a session event this build understands. */
export function parseEvent(raw: string): SessionEvent | null {
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!value || typeof value !== "object") return null;
  const event = value as Partial<SessionEvent>;
  if (typeof event.seq !== "number" || typeof event.kind !== "string") return null;
  if (!EVENT_KINDS.has(event.kind) || !event.data || typeof event.data !== "object") return null;
  return event as SessionEvent;
}

export function applyEvents(state: LiveState, events: SessionEvent[]): LiveState {
  const next: LiveState = { ...state };
  const copied = new Set<string>();
  /** Copies a collection the first time this batch writes to it. */
  const own = <K extends "phases" | "metrics" | "exchanges" | "checks" | "findings" | "errors">(key: K) => {
    if (!copied.has(key)) {
      copied.add(key);
      next[key] = next[key].slice() as LiveState[K];
    }
    return next[key];
  };
  const ownIndex = () => {
    if (!copied.has("index")) {
      copied.add("index");
      next.index = new Map(next.index);
    }
    return next.index;
  };
  const ownLog = (stream: LogStream) => {
    if (!copied.has(`log:${stream}`)) {
      copied.add(`log:${stream}`);
      next.logs = { ...next.logs, [stream]: next.logs[stream].slice() };
    }
    return next.logs[stream];
  };

  for (const event of events) {
    // A reconnect replays from the start: everything seen is skipped.
    if (event.seq <= next.lastSeq) continue;
    next.lastSeq = event.seq;
    const data = event.data as Record<string, unknown>;

    switch (event.kind) {
      case "status": {
        const status = data.status as SessionStatus;
        next.status = status;
        own("phases").push({ status, ts: event.ts });
        break;
      }
      case "log": {
        const stream = LOG_STREAMS.find((s) => s === data.stream) ?? "system";
        ownLog(stream).push({ seq: event.seq, ts: event.ts, line: typeof data.line === "string" ? data.line : "" });
        break;
      }
      case "graph":
        next.graph = data as unknown as DependencyGraph;
        break;
      case "sandbox":
        next.sandbox = data as unknown as SandboxInfo;
        break;
      case "metrics":
        own("metrics").push(data as unknown as SandboxMetrics);
        break;
      case "request": {
        const d = data as unknown as Partial<Omit<Exchange, "ts" | "response" | "error">>;
        if (!d.request || typeof d.n !== "number" || !d.suite) break;
        const list = own("exchanges");
        ownIndex().set(d.n, list.length);
        list.push({
          n: d.n,
          ts: event.ts,
          suite: d.suite,
          rule_id: d.rule_id ?? "",
          identity: d.identity ?? null,
          request: d.request,
          response: null,
          error: null,
        });
        break;
      }
      case "response": {
        const at = next.index.get(data.n as number);
        if (at === undefined) break;
        const list = own("exchanges");
        const exchange = list[at];
        if (!exchange) break;
        list[at] = {
          ...exchange,
          response: (data.response as HttpResponse | undefined) ?? null,
          error: typeof data.error === "string" ? data.error : null,
        };
        break;
      }
      case "check": {
        const check = data as unknown as CheckResult;
        const list = own("checks");
        const at = list.findIndex((c) => c.rule_id === check.rule_id && c.suite === check.suite);
        if (at === -1) list.push(check);
        else list[at] = check;
        break;
      }
      case "matrix":
        next.matrix = data as unknown as AuthzMatrix;
        break;
      case "finding": {
        const finding = data as unknown as Finding;
        const list = own("findings");
        const at = list.findIndex((f) => f.id === finding.id);
        if (at === -1) list.push(finding);
        else list[at] = finding;
        break;
      }
      case "error":
        own("errors").push({ seq: event.seq, ts: event.ts, message: typeof data.message === "string" ? data.message : "" });
        break;
    }
  }

  for (const stream of LOG_STREAMS) {
    const lines = next.logs[stream];
    const over = lines.length - MAX_LOG_LINES;
    if (over > 0) {
      next.logs = { ...next.logs, [stream]: lines.slice(over) };
      next.logsDropped = { ...next.logsDropped, [stream]: next.logsDropped[stream] + over };
    }
  }
  if (next.metrics.length > MAX_METRICS) next.metrics = next.metrics.slice(-MAX_METRICS);
  return next;
}

export const isDone = (event: SessionEvent) =>
  event.kind === "status" && isFinal((event.data as { status: SessionStatus }).status);
