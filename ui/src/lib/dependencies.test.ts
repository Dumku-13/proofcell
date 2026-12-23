import { describe, expect, it } from "vitest";
import type { Advisory, DependencyReport, Severity } from "../api/types";
import { advisoryLink, checkState, filterPackages, packageRows } from "./dependencies";

const pkg = (name: string, direct = false, dev = false) => ({ name, version: "1.0.0", direct, dev, license: null });
const advisory = (name: string, id: string, severity: Severity | null): Advisory => ({
  id,
  aliases: [],
  package: name,
  version: "1.0.0",
  summary: "",
  severity,
  fixed_in: [],
  url: "https://example.invalid/",
});
const report = (extra: Partial<DependencyReport> = {}): DependencyReport => ({
  lockfile: "package-lock.json",
  packages: [pkg("a"), pkg("b", true)],
  checked_at: "2026-01-01T00:00:00Z",
  not_checked: [],
  advisories: [],
  ...extra,
});

describe("dependency report", () => {
  it("tells the states apart", () => {
    expect(checkState(report({ lockfile: null }))).toBe("no-lockfile");
    expect(checkState(report({ checked_at: null }))).toBe("never");
    expect(checkState(report())).toBe("clean");
    expect(checkState(report({ not_checked: [["a", "private"]] }))).toBe("partial");
    expect(checkState(report({ advisories: [advisory("a", "X", "low")] }))).toBe("found");
  });

  it("never calls a package clear when it was not looked up", () => {
    const results = (r: DependencyReport) => packageRows(r).map((row) => `${row.name}:${row.result}`);
    expect(results(report({ checked_at: null }))).toEqual(["b:unchecked", "a:unchecked"]);
    expect(results(report({ not_checked: [["a@1.0.0", "no answer"]] }))).toEqual(["b:none", "a:unchecked"]);
    expect(results(report({ not_checked: [["b", "private"]] }))).toEqual(["b:unchecked", "a:none"]);
  });

  it("puts advisories first and an unrated one above medium", () => {
    const rows = packageRows(
      report({ advisories: [advisory("a", "M", "medium"), advisory("a", "N", null), advisory("a", "H", "high")] }),
    );
    expect(rows.map((row) => row.name)).toEqual(["a", "b"]);
    expect(rows[0]?.advisories.map((a) => a.id)).toEqual(["H", "N", "M"]);
  });

  it("filters by text, use, scope and result, and links only https", () => {
    const rows = packageRows(report({ packages: [pkg("a", false, true), pkg("b", true)], advisories: [advisory("a", "GHSA-1", null)] }));
    const all = { q: "", use: "all", scope: "all", result: "all" } as const;
    const names = (f: Partial<Parameters<typeof filterPackages>[1]>) => filterPackages(rows, { ...all, ...f }).map((r) => r.name);
    expect(names({ q: "ghsa-1" })).toEqual(["a"]);
    expect(names({ use: "direct" })).toEqual(["b"]);
    expect(names({ scope: "dev" })).toEqual(["a"]);
    expect(names({ result: "found" })).toEqual(["a"]);
    expect(advisoryLink("https://osv.dev/x")).toBe("https://osv.dev/x");
    expect(advisoryLink("javascript:alert(1)")).toBeNull();
    expect(advisoryLink("not a url")).toBeNull();
  });
});
