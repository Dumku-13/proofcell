import { useQuery } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { eventsQuery } from "../../api/queries";
import type { CheckOutcome, CheckResult } from "../../api/types";
import { Lanes } from "../../components/Lanes";
import { cx, Empty, ErrorNote, Loading, OUTCOME, OutcomeTag } from "../../components/ui";
import { countOutcomes, OUTCOME_ORDER } from "../../lib/checks";
import { buildLanes } from "../../lib/lanes";
import { applyEvents, emptyState } from "../../live/reducer";

export function Checks({
  sessionId,
  checks,
  live,
  completed,
}: {
  sessionId: string;
  checks: CheckResult[];
  live: boolean;
  completed: boolean;
}) {
  const [only, setOnly] = useState<CheckOutcome | null>(null);
  const counts = countOutcomes(checks);
  // The single requests are not part of the result; they are in the stored events.
  const events = useQuery({ ...eventsQuery(sessionId), refetchInterval: live ? 2000 : false });
  const exchanges = useMemo(() => applyEvents(emptyState(), events.data ?? []).exchanges, [events.data]);
  const groups = useMemo(() => buildLanes(exchanges, checks), [exchanges, checks]);
  const shown = groups
    .map((group) => ({ ...group, lanes: group.lanes.filter((l) => !only || l.outcome === only) }))
    .filter((group) => group.lanes.length > 0);

  if (!checks.length) {
    return <Empty title="No check finished">Nothing was tested, so nothing is known to be safe.</Empty>;
  }
  return (
    <div>
      <h2 className="sr-only">Checks by suite</h2>
      <div role="group" aria-label="Show checks by outcome" className="flex flex-wrap items-center gap-2 px-4 py-2">
        {OUTCOME_ORDER.map((outcome) => (
          <button
            key={outcome}
            type="button"
            aria-pressed={only === outcome}
            disabled={!counts[outcome]}
            onClick={() => setOnly(only === outcome ? null : outcome)}
            title={OUTCOME[outcome].means}
            className={cx("btn gap-2", only === outcome && "border-ink bg-raised")}
          >
            <span className="tabular-nums">{counts[outcome]}</span>
            <OutcomeTag outcome={outcome} />
          </button>
        ))}
        <p className="text-sm text-ink-3">
          {only ? OUTCOME[only].means : "Passed means the check ran properly and found nothing. It is not proof of safety."}
        </p>
      </div>
      {events.isPending ? (
        <Loading rows={6} label="Loading the requests" />
      ) : (
        <>
          {events.isError && (
            <ErrorNote className="mx-4 mb-2" error={events.error} onRetry={() => void events.refetch()} />
          )}
          <Lanes groups={shown} completed={completed} />
        </>
      )}
    </div>
  );
}
