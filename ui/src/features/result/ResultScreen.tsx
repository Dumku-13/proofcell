import { Fragment } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { ArrowClockwiseIcon, DownloadSimpleIcon } from "@phosphor-icons/react";
import { enc } from "../../api/client";
import { projectQuery, healthQuery, resultQuery, semgrepQuery, useStartSession } from "../../api/queries";
import type { SessionResult, SessionStatus, Stack, CheckResult } from "../../api/types";
import { RESULT_TABS } from "../../lib/resultTabs";
import { FindingsBrowser } from "../../components/FindingsBrowser";
import { SampleButton } from "../../components/SampleDialog";
import { SandboxCell } from "../../components/SandboxCell";
import { SemgrepOffer } from "../../components/Semgrep";
import { cx, Empty, ErrorNote, ErrorPage, Loading, Page, Panel, Prose, RunError, Screen, SeveritySummary, StatusTag, TabPanel, Tabs } from "../../components/ui";
import { failedOnlyAtTheEnd, sandboxLeft } from "../../lib/failure";
import { countOutcomes } from "../../lib/checks";
import { toGrid } from "../../lib/matrix";
import { formatDateTime, formatDuration, isFinal, plural, SUITES, suiteLabel } from "../../lib/format";
import { countSeverities } from "../../lib/severity";
import { sourceUntested, words } from "../../lib/stack";
import { useTitle } from "../../lib/useTitle";
import { DependencyView } from "../endpoint/DependencyMap";
import { Changes } from "./Changes";
import { Checks } from "./Checks";
import { Matrix } from "./Matrix";
import { VerdictNote } from "../../components/VerdictNote";
import { splitStandIns, verdict } from "../../lib/verdict";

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
      <ErrorPage title="This result could not be loaded" error={result.error} onRetry={() => void result.refetch()} />
    );
  }
  return <Result result={result.data} />;
}

function Result({ result }: { result: SessionResult }) {
  const { session, findings, checks } = result;
  const { tab = "findings", finding } = useSearch({ from: "/runs/$sessionId/result" });
  const navigate = useNavigate({ from: "/runs/$sessionId/result" });
  const done = isFinal(session.status);
  const project = useQuery(projectQuery(session.project_id));
  const outcomes = countOutcomes(checks);
  const notRun = SUITES.map((s) => s.id).filter((s) => !session.suites.includes(s));
  // A run that failed only because of its clean-up still ran every test.
  const ranToTheEnd = session.status === "completed" || failedOnlyAtTheEnd(session.error);
  // No count on the tab where nothing could be judged: "0" would read as none found.
  const grid = result.matrix && toGrid(result.matrix);
  const violations = grid?.judged ? grid.violations : undefined;
  const counts = { findings: findings.length, checks: checks.length, matrix: violations, changes: undefined, environment: undefined };
  const labels = { findings: "Findings", checks: "Checks", matrix: "Access", changes: "Changes", environment: "Sandbox" };

  const standIns = splitStandIns(result.sandbox?.mocked);
  const doubt = done ? verdict(checks, result.request_count) : null;
  // Said only of a run that ended well: one that stopped early says so already.
  const unread = done && ranToTheEnd && sourceUntested(session.suites, checks, findings);
  const copiedAt = project.data?.copied_at;
  const older = !!copiedAt && Date.parse(session.created_at) < Date.parse(copiedAt);

  return (
    <Screen
      mono
      title={session.endpoint_id}
      back={
        <Link to="/projects/$projectId/endpoint" params={{ projectId: session.project_id }} search={{ id: session.endpoint_id }} className="link link-target text-sm">
          {result.project_name}
        </Link>
      }
      meta={
        <span className="flex flex-wrap items-center gap-x-4 gap-y-1">
          <StatusTag status={session.status} />
          <span>{formatDateTime(session.created_at)}</span>
          {session.finished_at && <span>{formatDuration(Date.parse(session.finished_at) - Date.parse(session.created_at))}</span>}
          <span>{plural(result.request_count, "request")}</span>
        </span>
      }
      actions={<Actions result={result} />}
      bodyClass="flex flex-col lg:overflow-hidden"
    >
      <RunError error={session.error} warnings={session.warnings} failed={session.status === "failed"} className="mx-4 my-2 shrink-0 lg:max-h-[45%] lg:overflow-auto" />
      {session.status === "cancelled" && (
        <p className="hatch mx-4 my-2 shrink-0 rounded-md border border-dashed border-medium px-3 py-2 text-sm text-medium">
          This run was cancelled. What follows is only what finished before that.
        </p>
      )}
      {older && (
        <p className="shrink-0 border-b border-line bg-raised px-4 py-2 text-sm">
          The code has been copied again since this run, so it may no longer match what was tested.
        </p>
      )}
      {!done && (
        <p role="status" className="shrink-0 border-b border-running/60 bg-running/10 px-4 py-2 text-sm">
          Still running. This page updates itself.{" "}
          <Link to="/runs/$sessionId" params={{ sessionId: session.id }} className="link">
            Watch it live
          </Link>
          .
        </p>
      )}

      <section aria-label="Summary" className="flex shrink-0 flex-wrap items-center gap-x-8 gap-y-1 border-b border-line bg-surface px-4 py-2 text-sm">
        {/* Before the figures: they must not be read as a clean result. */}
        {doubt && (
          <VerdictNote
            verdict={doubt}
            sourceUnread={unread}
            projectId={session.project_id}
            className="basis-full"
            action={<SampleButton projectId={session.project_id} endpointId={session.endpoint_id} refusedRun={session.id} suites={session.suites} again />}
          />
        )}
        {unread && (
          <SourceNotTested stack={project.data?.stack} reason={notReadReason(checks)} />
        )}
        {done && !checks.length && !findings.length ? (
          <p className="font-medium">No check ran</p>
        ) : (
        <>
        <p className="flex items-center gap-2">
          <span className="text-ink-3">Findings</span>
          <SeveritySummary words counts={countSeverities(findings)} empty={done ? "None" : "None yet"} />
        </p>
        <p className="tabular-nums">
          <span className="mr-2 text-ink-3">Checks</span>
          {(["failed", "passed", "inconclusive", "skipped"] as const).map((outcome, i) => (
            <Fragment key={outcome}>
              {i > 0 && ", "}
              {/* No green where the run as a whole shows nothing. */}
              <span className={outcomes[outcome] && !(doubt && outcome === "passed") ? OUTCOME_TONE[outcome] : "text-ink-3"}>
                {outcomes[outcome]} {outcome}
              </span>
            </Fragment>
          ))}
        </p>
        </>
        )}
        {/* What the figures above say nothing about. */}
        {notRun.length > 0 && <p className="font-medium text-medium">Not run: {notRun.map(suiteLabel).join(", ")}</p>}
        {[
          standIns.parts.length > 0 && `${plural(standIns.parts.length, "stand-in")} ran in place of the original`,
          standIns.values.length > 0 && "Made-up environment values were used",
        ].map(
          (text) =>
            text && (
              <p key={text}>
                <Link to="/runs/$sessionId/result" params={{ sessionId: session.id }} search={{ tab: "environment" }} className="link link-target text-mocked">
                  {text}
                </Link>
              </p>
            ),
        )}
      </section>

      <div className="shrink-0 px-4">
        <Tabs<(typeof RESULT_TABS)[number]>
          id="result"
          label="Result sections"
          active={tab}
          onChange={(next) => void navigate({ search: next === "findings" ? {} : { tab: next }, replace: true })}
          tabs={RESULT_TABS.map((id) => ({ id, label: labels[id], count: counts[id] }))}
        />
      </div>
      <TabPanel id="result" tab={tab} className={cx("min-w-0 lg:min-h-0 lg:flex-1", !(tab === "findings" && findings.length) && "lg:overflow-auto")}>
        {tab === "findings" &&
          (findings.length ? (
            <FindingsBrowser
              fill
              findings={findings}
              selected={finding}
              onSelect={(id) => void navigate({ search: id ? { finding: id } : {}, replace: true })}
            />
          ) : (
            <NoFindings status={session.status} ranToTheEnd={ranToTheEnd} checks={checks.length} outcomes={outcomes} />
          ))}
        {tab === "checks" && <Checks sessionId={session.id} checks={checks} live={!done} completed={ranToTheEnd} />}
        {tab === "matrix" && <Matrix matrix={result.matrix} />}
        {tab === "changes" && <Changes session={session} />}
        {tab === "environment" && (
          <div className="grid items-start lg:grid-cols-[24rem_minmax(0,1fr)]">
            <SandboxCell sandbox={result.sandbox} over={done} left={sandboxLeft(session.warnings)} />
            {result.graph && (
              <Panel title="What it was built from" className="border-line max-lg:border-t lg:border-l">
                <DependencyView graph={result.graph} packages={words(project.data?.stack).packages} />
              </Panel>
            )}
          </div>
        )}
      </TabPanel>
    </Screen>
  );
}

/** Semgrep's own note says why nothing was read; the count of files read would not. */
function notReadReason(checks: CheckResult[]): string | null {
  const own = checks.find((c) => c.rule_id === "static.semgrep") ?? checks.find((c) => c.suite === "static" && c.note);
  return own?.note ?? null;
}

/** The source part of a run that read nothing: it must not be lost among the figures of the rest. */
function SourceNotTested({ stack, reason }: { stack: Stack | undefined; reason: string | null }) {
  const semgrep = useQuery(semgrepQuery).data?.state;
  const python = stack === "fastapi";
  return (
    <div className="untested flex basis-full flex-wrap items-start gap-x-10 gap-y-2 rounded-md border border-dashed border-medium py-2 pr-3">
      <div className="min-w-0 max-w-[60ch]">
        <p className="font-semibold text-medium">Source not tested. Nothing here says anything about the code itself.</p>
        {reason && (
          <p className="text-ink-2 [overflow-wrap:anywhere]">
            <Prose text={reason} />
          </p>
        )}
        {/* It may have been installed since, or have failed in this run: what the run said stays above. */}
        {python && semgrep === "ready" && <p className="text-ink-2">Semgrep is installed. Run again to test the source.</p>}
      </div>
      {python && <SemgrepOffer className="min-w-0 max-w-[60ch]" told={!!reason?.includes("not installed")} />}
    </div>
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

/** An empty findings list means different things, and only one of them is a result. */
function NoFindings({
  status,
  ranToTheEnd,
  checks,
  outcomes,
}: {
  status: SessionStatus;
  ranToTheEnd: boolean;
  checks: number;
  outcomes: ReturnType<typeof countOutcomes>;
}) {
  if (ranToTheEnd) {
    return (
      <Empty title="No findings">
        {`${plural(outcomes.passed, "check")} passed, ${outcomes.inconclusive} inconclusive and ${outcomes.skipped} skipped. That is not proof the endpoint is safe.`}
      </Empty>
    );
  }
  if (!isFinal(status)) {
    return <Empty title="No findings so far">The run is still going, so this says nothing about the endpoint yet.</Empty>;
  }
  const how = status === "cancelled" ? "was cancelled" : "failed";
  return checks ? (
    <Empty title="The run did not finish">{`It ${how} before every check had run. The checks it did not reach say nothing about the endpoint.`}</Empty>
  ) : (
    <Empty title="No check ran">{`The run ${how} before any check ran, so nothing is known about this endpoint.`}</Empty>
  );
}
