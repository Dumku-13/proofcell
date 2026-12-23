import { useQuery } from "@tanstack/react-query";
import { Link, useParams } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { projectQuery, sessionQuery, useCancelSession } from "../../api/queries";
import type { Session } from "../../api/types";
import { SandboxCell } from "../../components/SandboxCell";
import { cx, ErrorNote, FailureNote, Loading, OutcomeTag, Page, PageHeader, Panel, SeverityTag, StatusTag, Prose } from "../../components/ui";
import { formatDuration, isFinal, plural } from "../../lib/format";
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
      <Page>
        <ErrorNote error={session.error} onRetry={() => void session.refetch()} />
      </Page>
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
  const failure = session.error ?? state.errors[state.errors.length - 1]?.message;

  return (
    <Page wide>
      <Link to="/projects/$projectId/endpoint" params={{ projectId: session.project_id }} search={{ id: session.endpoint_id }} className="link link-target text-sm">
        {project.data?.name ?? "Project"}
      </Link>
      <div className="mt-1" />
      <PageHeader
        mono
        title={session.endpoint_id}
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
      />
      {cancel.isError && <ErrorNote error={cancel.error} className="mb-3" />}
      {status === "failed" && failure && <FailureNote message={failure} className="mb-3" />}
      <PhaseTrack phases={phases(state.phases, now)} />

      <div className="mt-4 grid items-start gap-4 xl:grid-cols-[minmax(0,1fr)_23rem]">
        <div className="min-w-0 space-y-4">
          <RequestStream exchanges={state.exchanges} running={running} />
          <Logs logs={state.logs} dropped={state.logsDropped} />
        </div>
        <div className="min-w-0 space-y-4">
          <SandboxCell sandbox={state.sandbox} metrics={state.metrics} />
          <Panel title={`Findings (${findings.length})`}>
            {!findings.length ? (
              <p className="p-3 text-sm text-ink-3">{running ? "None so far." : "None were found."}</p>
            ) : (
              <ul className="max-h-80 divide-y divide-line overflow-auto" aria-live="polite">
                {findings.map((f) => (
                  <li key={f.id}>
                    <Link to="/runs/$sessionId/result" params={{ sessionId: session.id }} search={{ finding: f.id }} className="row-link px-3 py-1.5">
                      <span className="flex items-center justify-between gap-2">
                        <SeverityTag severity={f.severity} className="text-xs" />
                        <span className="text-xs text-ink-3">{f.source === "static" ? "in source" : "by request"}</span>
                      </span>
                      <span className="block text-sm [overflow-wrap:anywhere]"><Prose text={f.title} /></span>
                    </Link>
                  </li>
                ))}
              </ul>
            )}
          </Panel>
          <Panel title={`Checks finished (${state.checks.length})`}>
            {!state.checks.length ? (
              <p className="p-3 text-sm text-ink-3">{running ? "Each check is listed here when it ends." : "No check finished."}</p>
            ) : (
              <ul className="divide-y divide-line">
                {state.checks.map((check) => (
                  <li key={`${check.suite}-${check.rule_id}`} className="flex items-center justify-between gap-2 px-3 py-1.5">
                    <span className="min-w-0 text-sm [overflow-wrap:anywhere]" title={check.note?.replaceAll("`", "")}>
                      <Prose text={check.title} />
                    </span>
                    <OutcomeTag outcome={check.outcome} />
                  </li>
                ))}
              </ul>
            )}
          </Panel>
        </div>
      </div>
    </Page>
  );
}
