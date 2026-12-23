import { Fragment } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { ArrowClockwiseIcon, DownloadSimpleIcon } from "@phosphor-icons/react";
import { enc } from "../../api/client";
import { healthQuery, resultQuery, useStartSession } from "../../api/queries";
import type { SessionResult } from "../../api/types";
import { RESULT_TABS } from "../../lib/resultTabs";
import { FindingsBrowser } from "../../components/FindingsBrowser";
import { SandboxCell } from "../../components/SandboxCell";
import { Empty, ErrorNote, Loading, Page, PageHeader, Panel, SeveritySummary, StatusTag, TabPanel, Tabs } from "../../components/ui";
import { countOutcomes } from "../../lib/checks";
import { formatDateTime, formatDuration, isFinal, plural } from "../../lib/format";
import { countSeverities } from "../../lib/severity";
import { useTitle } from "../../lib/useTitle";
import { DependencyTable } from "../endpoint/DependencyMap";
import { Changes } from "./Changes";
import { Checks } from "./Checks";
import { Matrix } from "./Matrix";

export function ResultScreen() {
  const { sessionId } = useParams({ from: "/runs/$sessionId/result" });
  const result = useQuery({
    ...resultQuery(sessionId),
    refetchInterval: (query) => (query.state.data && !isFinal(query.state.data.session.status) ? 2000 : false),
  });
  useTitle(result.data ? `Result: ${result.data.session.endpoint_id}` : "Result");

  if (result.isPending) {
    return (
      <Page wide>
        <Loading rows={10} label="Loading result" />
      </Page>
    );
  }
  if (result.isError && !result.data) {
    return (
      <Page>
        <ErrorNote error={result.error} onRetry={() => void result.refetch()} />
      </Page>
    );
  }
  return <Result result={result.data} />;
}

function Result({ result }: { result: SessionResult }) {
  const { session, findings, checks } = result;
  const { tab = "findings", finding } = useSearch({ from: "/runs/$sessionId/result" });
  const navigate = useNavigate({ from: "/runs/$sessionId/result" });
  const done = isFinal(session.status);
  const outcomes = countOutcomes(checks);
  const violations = result.matrix?.cells.filter((c) => c.violation).length;
  const counts = { findings: findings.length, checks: checks.length, matrix: violations, changes: undefined, environment: undefined };
  const labels = { findings: "Findings", checks: "Checks", matrix: "Access", changes: "Changes", environment: "Sandbox" };

  return (
    <Page wide>
      <Link to="/projects/$projectId/endpoint" params={{ projectId: session.project_id }} search={{ id: session.endpoint_id }} className="link link-target text-sm">
        {result.project_name}
      </Link>
      <div className="mt-1" />
      <PageHeader
        mono
        title={session.endpoint_id}
        meta={
          <span className="flex flex-wrap items-center gap-x-4 gap-y-1">
            <StatusTag status={session.status} />
            <span>{formatDateTime(session.created_at)}</span>
            {session.finished_at && <span>{formatDuration(Date.parse(session.finished_at) - Date.parse(session.created_at))}</span>}
            <span>{plural(result.request_count, "request")}</span>
          </span>
        }
        actions={<Actions result={result} />}
      />
      {session.status === "failed" && <ErrorNote className="mb-3" error={new Error(session.error ?? "The run failed.")} />}
      {session.status === "cancelled" && (
        <p className="hatch mb-3 rounded-md border border-dashed border-medium px-3 py-2 text-sm text-medium">
          This run was cancelled. What follows is only what finished before that.
        </p>
      )}
      {!done && (
        <p role="status" className="mb-3 rounded-md border border-running/60 bg-running/10 px-3 py-2 text-sm">
          Still running. This page updates itself.{" "}
          <Link to="/runs/$sessionId" params={{ sessionId: session.id }} className="link">
            Watch it live
          </Link>
          .
        </p>
      )}

      <section aria-label="Summary" className="panel mb-4 flex flex-wrap items-center gap-x-8 gap-y-2 px-3 py-2.5">
        <div>
          <p className="text-xs text-ink-3">Findings</p>
          <SeveritySummary counts={countSeverities(findings)} empty={done ? "None" : "None yet"} />
        </div>
        <div>
          <p className="text-xs text-ink-3">Checks</p>
          <p className="text-sm tabular-nums">
            {(["failed", "passed", "inconclusive", "skipped"] as const).map((outcome, i) => (
              <Fragment key={outcome}>
                {i > 0 && ", "}
                <span className={outcomes[outcome] ? OUTCOME_TONE[outcome] : "text-ink-3"}>
                  {outcomes[outcome]} {outcome}
                </span>
              </Fragment>
            ))}
          </p>
        </div>
      </section>

      <Tabs<(typeof RESULT_TABS)[number]>
        id="result"
        label="Result sections"
        active={tab}
        onChange={(next) => void navigate({ search: next === "findings" ? {} : { tab: next }, replace: true })}
        tabs={RESULT_TABS.map((id) => ({ id, label: labels[id], count: counts[id] }))}
      />
      <TabPanel id="result" tab={tab} className="pt-3">
        {tab === "findings" &&
          (findings.length ? (
            <FindingsBrowser
              findings={findings}
              selected={finding}
              onSelect={(id) => void navigate({ search: id ? { finding: id } : {}, replace: true })}
            />
          ) : (
            <div className="panel">
              <Empty title={session.status === "completed" ? "No findings" : "No findings so far"}>
                {session.status === "completed"
                  ? `${plural(outcomes.passed, "check")} passed, ${outcomes.inconclusive} inconclusive and ${outcomes.skipped} skipped. That is not proof the endpoint is safe.`
                  : "The run has not completed, so this says nothing about the endpoint yet."}
              </Empty>
            </div>
          ))}
        {tab === "checks" && <Checks checks={checks} />}
        {tab === "matrix" && <Matrix matrix={result.matrix} />}
        {tab === "changes" && <Changes sessionId={session.id} />}
        {tab === "environment" && (
          <div className="grid items-start gap-3 lg:grid-cols-[24rem_minmax(0,1fr)]">
            <SandboxCell sandbox={result.sandbox} />
            {result.graph && (
              <Panel title="What it was built from">
                <DependencyTable graph={result.graph} selected={null} onSelect={() => undefined} />
              </Panel>
            )}
          </div>
        )}
      </TabPanel>
    </Page>
  );
}

const OUTCOME_TONE = { failed: "text-high", passed: "text-pass", inconclusive: "text-medium", skipped: "text-ink-3" };

const FORMATS = [
  ["md", "Markdown"],
  ["html", "HTML"],
  ["json", "JSON"],
] as const;

function Actions({ result }: { result: SessionResult }) {
  const { session } = result;
  const health = useQuery(healthQuery);
  const start = useStartSession();
  const navigate = useNavigate();
  const blocked = !health.data || health.data.kill_switch || !health.data.docker;
  return (
    <>
      <div role="group" aria-label="Export report" className="flex items-center gap-1">
        <DownloadSimpleIcon aria-hidden className="size-4 text-ink-3" />
        {FORMATS.map(([format, label]) => (
          <a
            key={format}
            className="btn"
            href={`/api/sessions/${enc(session.id)}/report?format=${format}`}
            download={`proofcell-${session.id.slice(0, 8)}.${format}`}
          >
            <span className="sr-only">Export </span>
            {label}
          </a>
        ))}
      </div>
      <Link to="/runs/$sessionId" params={{ sessionId: session.id }} className="btn">
        Run log
      </Link>
      {isFinal(session.status) && (
        <button
          type="button"
          className="btn btn-primary"
          disabled={blocked || start.isPending}
          onClick={() =>
            start.mutate(
              { project_id: session.project_id, endpoint_id: session.endpoint_id, suites: session.suites },
              { onSuccess: (next) => void navigate({ to: "/runs/$sessionId", params: { sessionId: next.id } }) },
            )
          }
        >
          <ArrowClockwiseIcon aria-hidden />
          Run again
        </button>
      )}
      {start.isError && <ErrorNote error={start.error} />}
    </>
  );
}
