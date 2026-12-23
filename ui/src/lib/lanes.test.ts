import { describe, expect, it } from "vitest";
import type { CheckResult, Suite } from "../api/types";
import type { Exchange } from "../live/reducer";
import { answerOf, buildLanes, laneNote, laneSummary, marks, MAX_MARKS, type Answer } from "./lanes";

const exchange = (n: number, rule_id: string, status: number | null, suite: Suite = "injection"): Exchange => ({
  n,
  ts: "",
  suite,
  rule_id,
  identity: null,
  request: { method: "GET", path: "/", headers: {}, body: null },
  response: status === null ? null : { status, headers: {}, body: "", truncated: false, duration_ms: 1 },
  error: null,
});

const check = (rule_id: string, outcome: CheckResult["outcome"], requests: number, suite: Suite = "injection", note: string | null = null): CheckResult => ({
  rule_id,
  title: `Title of ${rule_id}`,
  suite,
  outcome,
  requests,
  note,
});

describe("lanes", () => {
  it("classes answers", () => {
    expect([200, 302, 404, 500].map((s) => answerOf(exchange(1, "r", s)))).toEqual(["ok", "turned", "turned", "error"]);
    expect(answerOf(exchange(1, "r", null))).toBe("waiting");
    expect(answerOf({ response: null, error: "timed out" })).toBe("none");
  });

  it("gives every check a lane, also one that sent nothing, grouped by suite in the usual order", () => {
    const groups = buildLanes(
      [exchange(3, "sqli", 500), exchange(1, "baseline", 200), exchange(2, "sqli", 200)],
      [
        check("auth", "passed", 0, "authentication"),
        check("sqli", "failed", 2),
        check("ssrf", "skipped", 0, "injection", "No input is used as a URL."),
      ],
    );
    expect(groups.map((g) => [g.suite, g.lanes.map((l) => l.rule)])).toEqual([
      ["injection", ["baseline", "sqli", "ssrf"]],
      ["authentication", ["auth"]],
    ]);
    const [baseline, sqli, ssrf] = groups[0]?.lanes ?? [];
    expect(baseline).toMatchObject({ baseline: true, outcome: null });
    // In the order sent, not the order received.
    expect(sqli?.answers).toEqual(["ok", "error"]);
    expect(sqli && laneSummary(sqli)).toBe("2 requests: 1 2xx, 1 5xx");
    expect(ssrf?.answers).toEqual([]);
    expect(ssrf && laneNote(ssrf)).toBe("No input is used as a URL.");
  });

  it("does not call a check finished while it is still sending", () => {
    const [group] = buildLanes([exchange(1, "sqli", 200)], []);
    expect(group?.lanes[0]).toMatchObject({ rule: "sqli", outcome: null });
  });

  it("says when requests were counted but not kept", () => {
    const [group] = buildLanes([], [check("sqli", "passed", 12)]);
    expect(group?.lanes[0] && laneSummary(group.lanes[0])).toBe("12 requests, not recorded");
  });

  it("merges marks past the limit and never hides an error among them", () => {
    const answers: Answer[] = Array.from({ length: 4000 }, (_, i) => (i === 3999 ? "error" : i === 41 ? "none" : "turned"));
    const drawn = marks(answers);
    expect(drawn.each).toBe(40);
    expect(drawn.marks).toHaveLength(MAX_MARKS);
    expect(drawn.marks[99]).toBe("error");
    expect(drawn.marks[1]).toBe("none");
    expect(drawn.marks[50]).toBe("turned");
  });

  it("says when a check's requests were not kept, so the lane does not read as untried", () => {
    const lane = buildLanes([], [{ rule_id: "r", title: "R", suite: "injection", outcome: "passed", requests: 2, note: null, covered: [] }])[0]?.lanes[0];
    expect(lane && laneNote(lane)).toBe("2 requests, not recorded.");
  });
});
