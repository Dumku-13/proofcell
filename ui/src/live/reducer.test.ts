import { describe, expect, it } from "vitest";
import type { EventKind, SessionEvent } from "../api/types";
import { applyEvents, emptyState, isDone, MAX_LOG_LINES, MAX_METRICS, parseEvent } from "./reducer";

let seq = 0;
const event = (kind: EventKind, data: unknown, at = (seq += 1)): SessionEvent => ({
  seq: at,
  session_id: "s",
  ts: "2026-01-01T00:00:00Z",
  kind,
  data,
});
const request = (n: number) =>
  event("request", { n, suite: "injection", rule_id: "r", identity: null, request: { method: "GET", path: "/a", headers: {}, body: null } });
const response = { status: 200, headers: {}, body: "ok", truncated: false, duration_ms: 3 };

describe("applyEvents", () => {
  it("pairs a response with its request by number", () => {
    const state = applyEvents(emptyState(), [request(1), request(2), event("response", { n: 2, response }), event("response", { n: 1, error: "timed out" })]);
    expect(state.exchanges.map((e) => [e.n, e.response?.status ?? null, e.error])).toEqual([
      [1, null, "timed out"],
      [2, 200, null],
    ]);
  });

  it("ignores events already seen, as a reconnect replays them", () => {
    const batch = [request(1), event("finding", { id: "f", severity: "high" })];
    const once = applyEvents(emptyState(), batch);
    const twice = applyEvents(once, batch);
    expect(twice.exchanges).toHaveLength(1);
    expect(twice.findings).toHaveLength(1);
    expect(twice.lastSeq).toBe(once.lastSeq);
  });

  it("does not change the state it was given", () => {
    const before = applyEvents(emptyState(), [request(1), event("log", { stream: "app", line: "a" })]);
    const snapshot = { exchanges: before.exchanges.length, logs: before.logs.app.length, index: before.index.size };
    const after = applyEvents(before, [request(2), event("response", { n: 1, response }), event("log", { stream: "app", line: "b" })]);
    expect({ exchanges: before.exchanges.length, logs: before.logs.app.length, index: before.index.size }).toEqual(snapshot);
    expect(before.exchanges[0]?.response).toBeNull();
    expect(after.exchanges[0]?.response?.status).toBe(200);
  });

  it("replaces a check, a sandbox and a finding when they are sent again", () => {
    const check = { rule_id: "x", suite: "injection", title: "t", outcome: "passed", requests: 1, note: null };
    const state = applyEvents(emptyState(), [
      event("check", check),
      event("check", { ...check, outcome: "failed" }),
      event("sandbox", { id: "a", state: "building" }),
      event("sandbox", { id: "a", state: "destroyed" }),
    ]);
    expect(state.checks).toHaveLength(1);
    expect(state.checks[0]?.outcome).toBe("failed");
    expect(state.sandbox?.state).toBe("destroyed");
  });

  it("keeps the status history for timing the phases", () => {
    const state = applyEvents(emptyState(), [event("status", { status: "queued" }), event("status", { status: "testing" })]);
    expect(state.status).toBe("testing");
    expect(state.phases.map((p) => p.status)).toEqual(["queued", "testing"]);
  });

  it("caps log lines and metrics and says how many lines were dropped", () => {
    const logs = Array.from({ length: MAX_LOG_LINES + 25 }, (_, i) => event("log", { stream: "build", line: `l${i}` }));
    const metrics = Array.from({ length: MAX_METRICS + 5 }, () => event("metrics", { cpu_percent: 1, memory_bytes: 1, pids: 1 }));
    const state = applyEvents(emptyState(), [...logs, ...metrics]);
    expect(state.logs.build).toHaveLength(MAX_LOG_LINES);
    expect(state.logs.build[0]?.line).toBe("l25");
    expect(state.logsDropped.build).toBe(25);
    expect(state.metrics).toHaveLength(MAX_METRICS);
  });

  it("files an unknown log stream under system and skips a request without a body", () => {
    const state = applyEvents(emptyState(), [event("log", { stream: "nope", line: "x" }), event("request", { n: 1 })]);
    expect(state.logs.system).toHaveLength(1);
    expect(state.exchanges).toHaveLength(0);
  });

  it("handles thousands of exchanges arriving in many batches", () => {
    let state = emptyState();
    for (let batch = 0; batch < 100; batch += 1) {
      const events: SessionEvent[] = [];
      for (let i = 0; i < 50; i += 1) {
        const n = batch * 50 + i + 1;
        events.push(request(n), event("response", { n, response }));
      }
      state = applyEvents(state, events);
    }
    expect(state.exchanges).toHaveLength(5000);
    expect(state.exchanges.every((e) => e.response)).toBe(true);
  });
});

describe("parseEvent", () => {
  it("accepts a session event and rejects anything else", () => {
    expect(parseEvent(JSON.stringify(event("error", { message: "m" })))?.kind).toBe("error");
    for (const bad of ["", "nope", "null", "[]", "{}", '{"seq":1,"kind":"other","data":{}}', '{"seq":1,"kind":"log","data":null}']) {
      expect(parseEvent(bad)).toBeNull();
    }
  });
});

describe("isDone", () => {
  it("is true only for a final status", () => {
    expect(isDone(event("status", { status: "cleaning" }))).toBe(false);
    for (const status of ["completed", "failed", "cancelled"]) expect(isDone(event("status", { status }))).toBe(true);
  });
});
