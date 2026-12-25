import { describe, expect, it } from "vitest";
import type { CheckOutcome, CheckResult, Suite } from "../api/types";
import { isScannerGap, sourceUntested, toolName, words } from "./stack";

const check = (suite: Suite, outcome: CheckOutcome, rule_id = "static"): CheckResult => ({
  rule_id,
  title: rule_id,
  suite,
  outcome,
  requests: 0,
  note: null,
});

describe("sourceUntested", () => {
  it("is true when source analysis was asked for and no check of it could tell", () => {
    expect(sourceUntested(["static"], [check("static", "inconclusive")])).toBe(true);
    expect(sourceUntested(["static", "injection"], [check("static", "skipped"), check("injection", "passed", "sqli")])).toBe(true);
    // Asked for, and nothing at all came of it.
    expect(sourceUntested(["static"], [])).toBe(true);
  });

  it("is false once any source check ended one way or the other", () => {
    expect(sourceUntested(["static"], [check("static", "passed")])).toBe(false);
    expect(sourceUntested(["static"], [check("static", "failed"), check("static", "inconclusive", "static.coverage")])).toBe(false);
  });

  it("is false when source was read and only the findings are uncertain", () => {
    // The server ends such a check inconclusive: the file may not be used by this endpoint.
    expect(sourceUntested(["static"], [check("static", "inconclusive")], [{ source: "static" }])).toBe(false);
    // What a request found says nothing about whether any file was read.
    expect(sourceUntested(["static"], [check("static", "inconclusive")], [{ source: "dynamic" }])).toBe(true);
  });

  it("says nothing of a run that did not ask for it", () => {
    expect(sourceUntested(["injection"], [check("injection", "passed", "sqli")])).toBe(false);
  });
});

describe("the words of a stack", () => {
  it("names each stack's own registry and guard", () => {
    expect(words("fastapi")).toMatchObject({ name: "FastAPI", packages: "PyPI", registry: "pypi.org" });
    expect(words("express").guard.column).toBe("Middleware");
    expect(words(undefined).name).toBe("Express");
  });

  it("knows a scanner that did not run from a file that could not be read", () => {
    expect(isScannerGap({ rule_id: "static.coverage", file: null })).toBe(true);
    expect(isScannerGap({ rule_id: "static.coverage", file: "a.py" })).toBe(false);
    expect(toolName("semgrep")).toBe("Semgrep");
  });
});
