/** What a run's figures cannot say by themselves. */
import { countOutcomes } from "./checks";
import type { CheckCounts, CheckResult, Session, Suite } from "../api/types";

/** The one rule for "this run proved little", wherever a run is summed up. Skipped checks did not run. */
export const mostlyUnproven = ({ passed, failed, inconclusive }: CheckCounts) => inconclusive > passed + failed;

/** No request was asked for: the source was only read. */
export const onlyRead = (suites: Suite[]) => suites.length > 0 && suites.every((s) => s === "static");

/**
 * What to say of a completed run in place of "no findings", when their absence says
 * little: most of what ran could not tell, or requests were sent and how the checks
 * ended was not kept. Null when it can be taken as it reads.
 */
export function doubtOf(session: Session): "Mostly inconclusive" | "Checks not recorded" | null {
  if (session.status !== "completed" || onlyRead(session.suites)) return null;
  if (!session.checks) return "Checks not recorded";
  return mostlyUnproven(session.checks) ? "Mostly inconclusive" : null;
}

/** Said before any figure of a finished run that could otherwise be taken for a clean one. */
export type Verdict = { kind: "untested" } | { kind: "unproven"; inconclusive: number; ran: number; reason: string | null };

/** Null when the figures can stand on their own, or when no check ran at all, which is said elsewhere. */
export function verdict(checks: CheckResult[], requests: number): Verdict | null {
  if (!checks.length) return null;
  if (!requests) return { kind: "untested" };
  const ran = checks.filter((c) => c.outcome !== "skipped");
  const unsure = ran.filter((c) => c.outcome === "inconclusive");
  if (!mostlyUnproven(countOutcomes(checks))) return null;
  return { kind: "unproven", inconclusive: unsure.length, ran: ran.length, reason: reasonOf(unsure) };
}

/** Why the ordinary request failed says how to fix it; else the reason most of them share. */
function reasonOf(checks: CheckResult[]): string | null {
  const baseline = checks.find((c) => c.rule_id === "baseline")?.note;
  if (baseline) return baseline;
  const times = new Map<string, number>();
  for (const { note } of checks) if (note) times.set(note, (times.get(note) ?? 0) + 1);
  return [...times].sort((a, b) => b[1] - a[1])[0]?.[0] ?? null;
}

/** How `pc-sandbox` begins the line that names the variables it made values up for. */
const VALUES = "environment: ";

/** What the server lists as stand-ins holds both code that was replaced and values that were made up. */
export function splitStandIns(mocked: string[] | undefined) {
  const parts: string[] = [];
  const values: string[] = [];
  for (const entry of mocked ?? []) {
    if (entry.startsWith(VALUES)) values.push(entry.slice(VALUES.length));
    else parts.push(entry);
  }
  return { parts, values };
}
