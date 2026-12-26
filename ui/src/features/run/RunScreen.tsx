import { useQuery } from "@tanstack/react-query";
import { Link, useParams } from "@tanstack/react-router";
import { useEffect, useMemo, useRef, useState } from "react";
import { projectQuery, sessionQuery, useCancelSession } from "../../api/queries";
import type { Session } from "../../api/types";
import { Lanes } from "../../components/Lanes";
import { SampleButton } from "../../components/SampleDialog";
import { SandboxCell } from "../../components/SandboxCell";
import { VerdictNote } from "../../components/VerdictNote";
import { verdict } from "../../lib/verdict";
import { cx, ErrorNote, ErrorPage, Loading, Page, Panel, RunError, Screen, SeverityTag, StatusTag, Prose, FoundBy } from "../../components/ui";
import { failedOnlyAtTheEnd, sandboxLeft } from "../../lib/failure";
import { formatDuration, isFinal, plural } from "../../lib/format";
import { buildLanes } from "../../lib/lanes";
import { phases } from "../../lib/phases";
import { bySeverity } from "../../lib/severity";
import { useTitle } from "../../lib/useTitle";
import { useSessionStream } from "../../live/useSessionStream";
import { Logs } from "./Logs";
import { PhaseTrack } from "./PhaseTrack";
import { RequestStream } from "./RequestStream";

export function RunScreen() {
  const { sessionId } = useParams({ from: "/runs/$sessionId" });
  const session = useQuery(sessionQuery(sessionId));
  useTitle(session.data ? `Live: ${session.data.endpoint_id}` : "Live run");

  if (session.isPending) {
    return (
      <Page wide>
        <Loading rows={8} />
      </Page>
    );
  }
  if (session.isError) {
    return (
      <ErrorPage title="This run could not be loaded" error={session.error} onRetry={() => void session.refetch()} />
    );
  }
  return <Run key={sessionId} session={session.data} />;
}

function useNow(active: boolean) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [active]);
  return now;
}

function Run({ session }: { session: Session }) {
  const { state, connection } = useSessionStream(session.id);
  const project = useQuery(projectQuery(session.project_id));
  const cancel = useCancelSession(session.id);
  const status = state.status && !isFinal(session.status) ? state.status : session.status;
  const running = !isFinal(status);
  const now = useNow(running);
  const elapsed = Math.max(0, (session.finished_at ? Date.parse(session.finished_at) : now) - Date.parse(session.created_at));
  const findings = [...state.findings].sort(bySeverity);
  const failure = session.error ?? state.errors[state.errors.length - 1]?.message ?? null;
  const [rule, setRule] = useState<string | undefined>(undefined);
  const ranToTheEnd = status === "completed" || failedOnlyAtTheEnd(session.error);
  const emptyFindings = running
    ? "None so far."
    : ranToTheEnd
      ? "None were found."
      : state.checks.length
        ? "None before the run stopped. The checks it did not reach say nothing about the endpoint."
        : "No check ran, so nothing is known about this endpoint.";
  const groups = useMemo(() => buildLanes(state.exchanges, state.checks), [state.exchanges, state.checks]);
  // Only once the stream itself has ended: before, the requests may still be arriving.
  const doubt = state.status && isFinal(state.status) ? verdict(state.checks, state.exchanges.length) : null;
  // The check being sent now: the one of the newest request, until it reports.
  const last = state.exchanges[state.exchanges.length - 1]?.rule_id;
  const current = status === "testing" && !state.checks.some((c) => c.rule_id === last) ? last : undefined;
  const requests = useRef<HTMLDivElement>(null);

  return (
    <Screen
      mono
      title={session.endpoint_id}
      back={
        <Link to="/projects/$projectId/endpoint" params={{ projectId: session.project_id }} search={{ id: session.endpoint_id }} className="link link-target text-sm">
          {project.data?.name ?? "Project"}
        </Link>
      }
      meta={
        <span className="flex flex-wrap items-center gap-x-4">
          <span role="status">
            <StatusTag status={status} />
          </span>
          <span className="tabular-nums">{formatDuration(elapsed)}</span>
          <span>
            {plural(state.exchanges.length, "request")}, {plural(state.findings.length, "finding")}
          </span>
          {connection === "reconnecting" && <span className="text-medium">Connection lost. Reconnecting...</span>}
          {connection === "connecting" && <span>Connecting...</span>}
        </span>
      }
      actions={
        <>
          {running && (
            <button type="button" className="btn btn-danger" disabled={cancel.isPending} onClick={() => cancel.mutate()}>
              {cancel.isPending ? "Cancelling..." : "Cancel run"}
            </button>
          )}
          <Link to="/runs/$sessionId/result" params={{ sessionId: session.id }} className={cx("btn", !running && "btn-primary")}>
            {running ? "Partial result" : "View result"}
          </Link>
        </>
      }
      bodyClass="flex flex-col lg:overflow-hidden"
    >
      {cancel.isError && <ErrorNote error={cancel.error} className="mx-4 my-2" />}
      <RunError error={failure} warnings={session.warnings} failed={status === "failed"} className="mx-4 my-2 shrink-0 lg:max-h-[40%] lg:overflow-auto" />
      {doubt && (
        <VerdictNote
          verdict={doubt}
          projectId={session.project_id}
          className="mx-4 my-2 shrink-0"
          action={<SampleButton projectId={session.project_id} endpointId={session.endpoint_id} refusedRun={session.id} suites={session.suites} again />}
        />
      )}
      <PhaseTrack
        phases={phases(state.phases, now, sandboxLeft(session.warnings) ? { onlyCleanup: failedOnlyAtTheEnd(session.error) } : undefined)}
      />

      <div className="grid min-h-0 flex-1 lg:grid-cols-[minmax(0,1fr)_21rem] lg:overflow-hidden">
        <div className="flex min-w-0 flex-col lg:min-h-0 lg:overflow-hidden">
          <section aria-labelledby="lanes" className="flex flex-col border-b border-line lg:max-h-[55%] lg:shrink-0">
            <div className="panel-head">
              <h2 id="lanes">Checks</h2>
              <p className="text-sm text-ink-3">{plural(state.checks.length, "check")} finished</p>
            </div>
            <div className="min-h-0 pb-1 lg:overflow-auto" tabIndex={0} role="region" aria-label="Lanes">
              {groups.length ? (
                <Lanes
                  groups={groups}
                  running={current}
                  completed={ranToTheEnd}
                  picked={rule}
                  onPick={(next) => {
                    setRule(next === rule ? undefined : next);
                    requests.current?.scrollIntoView({ block: "nearest" });
                  }}
                />
              ) : (
                <p className="px-4 py-3 text-sm text-ink-3">
                  {running ? "A lane appears for each check as it starts." : "No check ran."}
                </p>
              )}
            </div>
          </section>
          <div ref={requests} className="min-w-0 flex-1 lg:min-h-0 lg:overflow-auto">
            <RequestStream exchanges={state.exchanges} running={running} rule={rule} onClearRule={() => setRule(undefined)} />
            <Logs logs={state.logs} dropped={state.logsDropped} />
          </div>
        </div>
        <div role="region" aria-label="Sandbox and findings" tabIndex={0} className="min-w-0 border-line focus-visible:-outline-offset-2 max-lg:border-t lg:min-h-0 lg:overflow-auto lg:border-l">
          <SandboxCell sandbox={state.sandbox} metrics={state.metrics} over={!running} left={sandboxLeft(session.warnings)} />
          <Panel title={`Findings (${findings.length})`} className="border-t border-line">
            {!findings.length ? (
              <p className="px-4 py-3 text-sm text-ink-3">{emptyFindings}</p>
            ) : (
              <ul className="divide-y divide-line" aria-live="polite">
                {findings.map((f) => (
                  <li key={f.id}>
                    <Link to="/runs/$sessionId/result" params={{ sessionId: session.id }} search={{ finding: f.id }} className="row-link px-4 py-1.5">
                      <span className="flex items-center justify-between gap-2">
                        <SeverityTag severity={f.severity} className="text-xs" />
                        <FoundBy source={f.source} />
                      </span>
                      <span className="block text-sm [overflow-wrap:anywhere]"><Prose text={f.title} /></span>
                    </Link>
                  </li>
                ))}
              </ul>
            )}
          </Panel>
        </div>
      </div>
    </Screen>
  );
}
