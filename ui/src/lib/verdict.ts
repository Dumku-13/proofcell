/** What a run's figures cannot say by themselves. */
import type { CheckResult } from "../api/types";

/** Said before any figure of a finished run that could otherwise be taken for a clean one. */
export type Verdict = { kind: "untested" } | { kind: "unproven"; inconclusive: number; ran: number; reason: string | null };

/** Null when the figures can stand on their own, or when no check ran at all, which is said elsewhere. */
export function verdict(checks: CheckResult[], requests: number): Verdict | null {
  if (!checks.length) return null;
  if (!requests) return { kind: "untested" };
  const ran = checks.filter((c) => c.outcome !== "skipped");
  const unsure = ran.filter((c) => c.outcome === "inconclusive");
  if (unsure.length * 2 <= ran.length) return null;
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
