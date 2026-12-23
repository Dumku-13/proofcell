import { describe, expect, it } from "vitest";
import { describeWarning } from "./failure";

describe("describeWarning", () => {
  it("names the two the server sends and says what to do", () => {
    const cleanup = "the sandbox could not be removed: could not remove everything: network is in use";
    expect(describeWarning(cleanup)).toMatchObject({ title: "The sandbox could not be removed", detail: cleanup });
    expect(describeWarning("part of the results could not be saved: disk is full").title).toBe(
      "Part of the results could not be saved",
    );
  });

  it("never drops one it does not know", () => {
    expect(describeWarning("something new").detail).toBe("something new");
  });
});
