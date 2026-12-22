import type { CheckOutcome, CheckResult } from "../api/types";

/** What needs attention first; passes last. */
export const OUTCOME_ORDER: CheckOutcome[] = ["failed", "inconclusive", "skipped", "passed"];

export const sortChecks = (checks: CheckResult[]) =>
  [...checks].sort(
    (a, b) =>
      OUTCOME_ORDER.indexOf(a.outcome) - OUTCOME_ORDER.indexOf(b.outcome) ||
      a.suite.localeCompare(b.suite) ||
      a.title.localeCompare(b.title),
  );

export function countOutcomes(checks: CheckResult[]): Record<CheckOutcome, number> {
  const counts: Record<CheckOutcome, number> = { failed: 0, inconclusive: 0, skipped: 0, passed: 0 };
  for (const check of checks) counts[check.outcome] += 1;
  return counts;
}
