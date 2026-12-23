import { describe, expect, it } from "vitest";
import type { CheckOutcome } from "../api/types";
import { startAdvice } from "./failure";
import { paramPlace } from "./format";
import { splitStandIns, verdict } from "./verdict";
import { shownBody } from "./wire";

const check = (rule_id: string, outcome: CheckOutcome, note: string | null = null) => ({ rule_id, title: rule_id, suite: "injection" as const, outcome, requests: 1, note });

describe("verdict", () => {
  it("is silent where the figures speak for themselves", () => {
    expect(verdict([], 0)).toBeNull();
    expect(verdict([check("a", "passed"), check("b", "inconclusive"), check("c", "skipped")], 4)).toBeNull();
    expect(verdict([check("a", "failed"), check("b", "inconclusive")], 4)).toBeNull();
  });

  it("calls a run untested when nothing was sent, whatever passed", () => {
    expect(verdict([check("static", "passed")], 0)).toEqual({ kind: "untested" });
  });

  it("counts only what ran, and gives the reason the ordinary request failed", () => {
    const checks = [check("static", "passed"), check("x", "inconclusive", "refused"), check("y", "inconclusive", "refused"), check("z", "skipped")];
    expect(verdict([...checks, check("baseline", "inconclusive", "add a sample")], 9)).toEqual({ kind: "unproven", inconclusive: 3, ran: 4, reason: "add a sample" });
    expect(verdict(checks, 9)).toMatchObject({ reason: "refused" });
  });
});

describe("what the server says in words", () => {
  it("keeps made-up values apart from code that was replaced", () => {
    expect(splitStandIns(["sqlite3: a stand-in", "environment: made-up values for A. Set them"])).toEqual({
      parts: ["sqlite3: a stand-in"],
      values: ["made-up values for A. Set them"],
    });
    expect(splitStandIns(undefined)).toEqual({ parts: [], values: [] });
  });

  it("finds the advice at the end of a failed start", () => {
    expect(startAdvice("app stopped\n\nThe app was given made-up values for A. Set them.\n")).toBe("The app was given made-up values for A. Set them.");
    expect(startAdvice("app stopped")).toBeNull();
  });

  it("reads a multipart body line by line, and leaves other line ends visible", () => {
    const body = "--b\r\nx\r\n--b--";
    expect(shownBody({ start: "", headers: [["Content-Type", "multipart/form-data; boundary=b"]], body })).toBe("--b\nx\n--b--");
    expect(shownBody({ start: "", headers: [["content-type", "text/plain"]], body })).toBe(body);
  });

  it("does not call an upload a file beside an input", () => {
    expect(paramPlace("file")).toBe("upload");
    expect(paramPlace("query")).toBe("query");
  });
});
