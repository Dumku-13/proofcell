import { useState } from "react";
import type { CheckOutcome, CheckResult } from "../../api/types";
import { cx, Empty, OUTCOME, OutcomeTag, Panel, Prose } from "../../components/ui";
import { countOutcomes, OUTCOME_ORDER, sortChecks } from "../../lib/checks";
import { suiteLabel } from "../../lib/format";

export function Checks({ checks }: { checks: CheckResult[] }) {
  const [only, setOnly] = useState<CheckOutcome | null>(null);
  const counts = countOutcomes(checks);
  const shown = sortChecks(checks).filter((c) => !only || c.outcome === only);

  if (!checks.length) {
    return (
      <div className="panel">
        <Empty title="No check finished">Nothing was tested, so nothing is known to be safe.</Empty>
      </div>
    );
  }
  return (
    <div className="space-y-3">
      <div role="group" aria-label="Show checks by outcome" className="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
        {OUTCOME_ORDER.map((outcome) => (
          <button
            key={outcome}
            type="button"
            aria-pressed={only === outcome}
            disabled={!counts[outcome]}
            onClick={() => setOnly(only === outcome ? null : outcome)}
            className={cx(
              "panel flex cursor-pointer items-start gap-3 px-3 py-2 text-left hover:bg-raised disabled:cursor-default disabled:opacity-50",
              only === outcome && "border-ink bg-raised",
            )}
          >
            <span className="text-2xl font-semibold tabular-nums">{counts[outcome]}</span>
            <span className="min-w-0">
              <OutcomeTag outcome={outcome} />
              <span className="mt-0.5 block text-xs text-ink-3">{OUTCOME[outcome].means}</span>
            </span>
          </button>
        ))}
      </div>
      <Panel>
        <div className="overflow-x-auto">
          <table className="data">
            <thead>
              <tr>
                <th scope="col">Outcome</th>
                <th scope="col">Check</th>
                <th scope="col" className="hidden md:table-cell">
                  Suite
                </th>
                <th scope="col" className="hidden text-right sm:table-cell">
                  Requests
                </th>
              </tr>
            </thead>
            <tbody>
              {shown.map((check) => (
                <tr key={`${check.suite}-${check.rule_id}`}>
                  <td className="w-px">
                    <OutcomeTag outcome={check.outcome} />
                  </td>
                  <td>
                    <span className="block"><Prose text={check.title} /></span>
                    <span className="block font-mono text-xs text-ink-3 [overflow-wrap:anywhere]">{check.rule_id}</span>
                    <CheckNote check={check} />
                  </td>
                  <td className="hidden whitespace-nowrap text-ink-2 md:table-cell">{suiteLabel(check.suite)}</td>
                  <td className="hidden text-right tabular-nums sm:table-cell">{check.requests || "-"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Panel>
    </div>
  );
}

function CheckNote({ check }: { check: CheckResult }) {
  // A pass without a request of its own judged the traffic of other checks.
  const note = check.note ?? (check.outcome === "passed" && !check.requests ? "Covered by another check." : null);
  if (!note) return null;
  return (
    <span className="mt-0.5 block text-sm text-ink-2 [overflow-wrap:anywhere]">
      <Prose text={note} />
    </span>
  );
}
