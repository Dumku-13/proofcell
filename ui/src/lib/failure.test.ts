import { describe, expect, it } from "vitest";
import { splitFailure } from "./failure";

const CLEANUP = "the sandbox could not be removed: could not remove everything: network is in use";
const LOST = "part of the results could not be saved: database or disk is full";
const CRASH = "app stopped while starting (exit code 1):\nError: Cannot find module 'x'. Require stack:\n- /app/server.js";

describe("splitFailure", () => {
  it("leaves an ordinary failure whole", () => {
    expect(splitFailure(CRASH)).toEqual({ failure: CRASH, warnings: [] });
    expect(splitFailure(null)).toEqual({ failure: null, warnings: [] });
  });

  it("takes a clean-up error out of the crash trace it was appended to", () => {
    const { failure, warnings } = splitFailure(`${CRASH}. ${CLEANUP}`);
    expect(failure).toBe(CRASH);
    expect(warnings.map((w) => w.detail)).toEqual([CLEANUP]);
  });

  it("finds the warnings on their own, as the server sends them after a run that had nothing else", () => {
    expect(splitFailure(CLEANUP).failure).toBeNull();
    const both = splitFailure(`Stopped by the kill switch. ${CLEANUP}. ${LOST}`);
    expect(both.failure).toBe("Stopped by the kill switch");
    expect(both.warnings.map((w) => w.title)).toEqual([
      "The sandbox could not be removed",
      "Part of the results could not be saved",
    ]);
  });
});
