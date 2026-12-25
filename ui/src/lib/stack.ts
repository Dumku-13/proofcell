/**
 * What differs on screen between the two kinds of project. Paths, checks and results are the same for
 * both; these are the words that are not.
 */
import type { CheckResult, Finding, Stack, Suite } from "../api/types";

export const STACK: Record<
  Stack,
  {
    name: string;
    /** As in "npm package". */
    packages: string;
    /** Where a check for known vulnerabilities takes names from. */
    registry: string;
    lockfiles: string;
    /** What stands in front of a handler. */
    guard: { one: string; many: string; column: string };
  }
> = {
  express: {
    name: "Express",
    packages: "npm",
    registry: "registry.npmjs.org",
    lockfiles: "package-lock.json, npm-shrinkwrap.json, yarn.lock or pnpm-lock.yaml",
    guard: { one: "middleware", many: "middleware", column: "Middleware" },
  },
  fastapi: {
    name: "FastAPI",
    packages: "PyPI",
    registry: "pypi.org",
    lockfiles: "uv.lock, poetry.lock, Pipfile.lock or a requirements file that pins each version with ==",
    guard: { one: "dependency", many: "dependencies", column: "Depends on" },
  },
};

/** Until the project has loaded, the words of the first stack are as good as any. */
export const words = (stack: Stack | undefined) => STACK[stack ?? "express"];

/**
 * Source analysis was asked for, no check of it could end either way and it found nothing: the source
 * is not tested, whatever the other suites found. A check also ends inconclusive when the files were
 * read and only its findings are uncertain, which a finding from the source shows.
 */
export function sourceUntested(suites: Suite[], checks: CheckResult[], findings: Pick<Finding, "source">[] = []): boolean {
  if (!suites.includes("static") || findings.some((f) => f.source === "static")) return false;
  return !checks.some((c) => c.suite === "static" && (c.outcome === "passed" || c.outcome === "failed"));
}

/** The server's way of saying a whole source scanner did not run: a gap that names no file. */
export const isScannerGap = (finding: { rule_id: string; file: string | null }) =>
  finding.rule_id === "static.coverage" && finding.file === null;

/** How a finding's `tool` is written. */
export const toolName = (tool: string) => (tool === "semgrep" ? "Semgrep" : tool);
