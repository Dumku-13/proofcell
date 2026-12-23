import { describe, expect, it } from "vitest";
import type { Endpoint, Session, SessionStatus, SeverityCounts, Suite } from "../api/types";
import { buildPlate, coverage, wellName, wellResult } from "./plate";

const endpoint = (id: string): Endpoint => {
  const [method = "GET", path = "/"] = id.split(" ");
  return { id, method, path, file: "server.js", line: 1, handler: null, handler_file: null, handler_line: null, middlewares: [], params: [] };
};

const none: SeverityCounts = { critical: 0, high: 0, medium: 0, low: 0, info: 0 };
let n = 0;
const run = (
  endpoint_id: string,
  status: SessionStatus,
  extra: { at?: string; counts?: Partial<SeverityCounts>; suites?: Suite[] } = {},
): Session => ({
  id: `s${++n}`,
  project_id: "p",
  endpoint_id,
  status,
  suites: extra.suites ?? ["injection", "static"],
  created_at: extra.at ?? "2026-01-02T10:00:00Z",
  finished_at: null,
  warnings: [],
  error: null,
  counts: { ...none, ...extra.counts },
});

const only = (sessions: Session[], copiedAt?: string) => {
  const well = buildPlate([endpoint("GET /a")], sessions, copiedAt).rows[0]?.wells[0];
  if (!well) throw new Error("no well");
  return well;
};

describe("plate", () => {
  it("puts endpoints in rows by first path segment, in a stable order", () => {
    const plate = buildPlate(
      ["GET /users/:id", "POST /users", "GET /", "GET /admin/stats", "GET /users"].map(endpoint),
      [],
    );
    expect(plate.rows.map((r) => [r.segment, r.wells.map((w) => w.endpoint.id)])).toEqual([
      ["/", ["GET /"]],
      ["/admin", ["GET /admin/stats"]],
      ["/users", ["GET /users", "POST /users", "GET /users/:id"]],
    ]);
    expect(plate.total).toBe(5);
    expect(plate.states.untested).toBe(5);
  });

  it("never shows a run that did not complete as nothing found", () => {
    expect(only([]).state).toBe("untested");
    expect(only([run("GET /a", "failed")]).state).toBe("unfinished");
    expect(only([run("GET /a", "cancelled")]).state).toBe("unfinished");
    expect(only([run("GET /a", "testing")]).state).toBe("running");
    expect(only([run("GET /a", "completed")]).state).toBe("clear");
  });

  it("says when only the source was read", () => {
    const well = only([run("GET /a", "completed", { suites: ["static"] })]);
    expect(well.state).toBe("read");
    expect(wellName(well)).toContain("no request was sent");
  });

  it("takes the worst severity of the last completed run, not of older ones", () => {
    const well = only([
      run("GET /a", "completed", { at: "2026-01-01T00:00:00Z", counts: { critical: 3 } }),
      run("GET /a", "completed", { at: "2026-01-03T00:00:00Z", counts: { low: 2, medium: 1 } }),
    ]);
    expect(well.state).toBe("found");
    expect(well.severity).toBe("medium");
    expect(wellName(well)).toBe("GET /a: medium finding, 3 findings in the last completed run");
  });

  it("keeps the last completed result when a later run fails, and says so", () => {
    const well = only([
      run("GET /a", "failed", { at: "2026-01-03T00:00:00Z" }),
      run("GET /a", "completed", { at: "2026-01-02T00:00:00Z", counts: { high: 1 } }),
    ]);
    expect([well.state, well.severity, well.later]).toEqual(["found", "high", "failed"]);
    expect(wellName(well)).toContain("a later run failed");
  });

  it("marks results of an earlier copy of the code", () => {
    const sessions = [run("GET /a", "completed", { at: "2026-01-02T00:00:00Z" })];
    expect(only(sessions, "2026-01-01T00:00:00Z").stale).toBe(false);
    const stale = only(sessions, "2026-01-05T00:00:00Z");
    expect(stale.stale).toBe(true);
    expect(wellName(stale)).toContain("copied again since");
  });

  it("says the last result in words", () => {
    expect(wellResult(only([]))).toBe("Never tested");
    expect(wellResult(only([run("GET /a", "cancelled")]))).toBe("Run cancelled");
    expect(wellResult(only([run("GET /a", "completed", { counts: { high: 1, low: 1 } })]))).toBe("High, 2 findings");
  });

  it("counts what was never looked at first", () => {
    const plate = buildPlate(
      ["GET /a", "GET /b", "GET /c", "GET /d"].map(endpoint),
      [run("GET /a", "completed"), run("GET /b", "completed", { suites: ["static"] }), run("GET /c", "failed")],
    );
    expect(coverage(plate)).toBe("1 of 4 endpoints tested, 1 never tested, 1 only read from source, 1 with no completed run");
  });
});
