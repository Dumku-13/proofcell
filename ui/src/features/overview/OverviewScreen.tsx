import { useQueries, useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Fragment, type ReactNode } from "react";
import { endpointsQuery, findingsQuery, healthQuery, projectsQuery, sessionsQuery, statsQuery } from "../../api/queries";
import type { Finding, Health, Project, Session, Stats } from "../../api/types";
import { SampleApps, Steps } from "../../components/FirstSteps";
import { Plate, PlateLegend, WellGlyph } from "../../components/Plate";
import { SessionLink } from "../../components/SessionTable";
import { cx, ErrorNote, ErrorPage, Loading, Page, Prose, Screen, SeveritySummary, SeverityTag, StatusTag, FoundBy } from "../../components/ui";
import { onePerProblem } from "../../lib/filters";
import { formatAgo, formatDateTime, plural } from "../../lib/format";
import { buildPlate, type Plate as PlateData, type Well } from "../../lib/plate";
import { doubtOf } from "../../lib/verdict";
import { bySeverity, SEVERITIES, SEVERITY_LABEL, SEVERITY_TEXT, total } from "../../lib/severity";
import { useTitle } from "../../lib/useTitle";

/** Entries shown in each "what next" list before it points to the full one. */
const NEXT = 8;

export function OverviewScreen() {
  useTitle("Overview");
  const stats = useQuery(statsQuery);
  const projects = useQuery(projectsQuery);
  const sessions = useQuery({ ...sessionsQuery(), refetchInterval: 4000 });
  const health = useQuery(healthQuery);
  const endpoints = useQueries({ queries: (projects.data ?? []).map((p) => endpointsQuery(p.id)) });

  if (stats.isPending || projects.isPending || sessions.isPending) {
    return (
      <Page>
        <Loading rows={6} />
      </Page>
    );
  }
  if (stats.isError || projects.isError || sessions.isError) {
    return (
      <ErrorPage
        title="The overview could not be loaded"
        error={stats.error ?? projects.error ?? sessions.error}
        onRetry={() => void Promise.all([stats.refetch(), projects.refetch(), sessions.refetch()])}
      />
    );
  }
  if (!projects.data.length) return <FirstRun health={health.data} />;

  const plates = projects.data.map((project, i) => {
    const query = endpoints[i];
    const own = sessions.data.filter((s) => s.project_id === project.id);
    return { project, query, plate: query?.data ? buildPlate(query.data, own, project.copied_at) : null };
  });
  const loaded = plates.flatMap((p) => (p.plate ? [p.plate] : []));

  return (
    <Screen
      title="Overview"
      meta={
        <>
          {plural(stats.data.projects, "project")}, {plural(stats.data.sessions, "test run")}
          <OpenProblems stats={stats.data} />
        </>
      }
      actions={
        <Link to="/import" className="btn">
          Import a project
        </Link>
      }
      bodyClass="lg:grid lg:grid-cols-[minmax(0,1fr)_21rem] lg:grid-rows-[minmax(0,1fr)] lg:overflow-hidden"
    >
      <div className="min-w-0 lg:overflow-auto" role="region" aria-label="Plates" tabIndex={0}>
        {plates.map(({ project, query, plate }) => (
          <section key={project.id} aria-labelledby={`plate-${project.id}`} className="border-b border-line px-4 py-3">
            <div className="mb-1 flex flex-wrap items-baseline gap-x-3">
              <h2 id={`plate-${project.id}`} className="text-lg">
                <Link to="/projects/$projectId" params={{ projectId: project.id }} className="link link-target">
                  {project.name}
                </Link>
              </h2>
              <span className="min-w-0 truncate font-mono text-xs text-ink-3" title={project.source_path}>
                {project.source_path}
              </span>
            </div>
            {plate ? (
              <Plate projectId={project.id} projectName={project.name} plate={plate} />
            ) : query?.isError ? (
              <ErrorNote error={query.error} onRetry={() => void query.refetch()} />
            ) : (
              <Loading rows={3} label={`Loading the endpoints of ${project.name}`} />
            )}
          </section>
        ))}
        <div className="border-b border-line px-4 py-2">
          <PlateLegend plates={loaded} />
        </div>
        <Next projects={projects.data} plates={plates} />
      </div>
      <RecentRuns sessions={stats.data.recent_sessions} projects={projects.data} />
    </Screen>
  );
}

/** What is open across all projects, each count a way to the list. */
function OpenProblems({ stats }: { stats: Stats }) {
  if (!total(stats.findings)) {
    // With no run at all, "no problems" would read as a pass.
    return <>{stats.sessions ? ". No open problems in what was tested or scanned." : ". No endpoint has been tested yet."}</>;
  }
  const present = SEVERITIES.filter((s) => stats.findings[s] > 0);
  return (
    <>
      . Open problems:{" "}
      {present.map((severity, i) => (
        <Fragment key={severity}>
          {i > 0 && ", "}
          <Link to="/findings" search={{ severity: [severity] }} className={cx("whitespace-nowrap font-semibold underline underline-offset-3", SEVERITY_TEXT[severity])}>
            {stats.findings[severity]} {SEVERITY_LABEL[severity].toLowerCase()}
          </Link>
        </Fragment>
      ))}
    </>
  );
}

/** What to do next: the worst that is open, and what nobody has tested. */
function Next({ projects, plates }: { projects: Project[]; plates: { project: Project; plate: PlateData | null }[] }) {
  const findings = useQuery(findingsQuery());
  const names = new Map(projects.map((p) => [p.id, p.name]));
  const worst = onePerProblem(findings.data ?? []).sort(bySeverity);
  const untested = plates.flatMap(({ project, plate }) =>
    (plate?.rows ?? [])
      .flatMap((row) => row.wells)
      .filter((well) => well.state === "untested")
      .map((well) => ({ project, well })),
  );
  return (
    <div className="grid xl:grid-cols-2">
      <List
        title="Worst open problems"
        more={
          worst.length > NEXT && (
            <Link to="/findings" className="link link-target text-sm">
              All {plural(worst.length, "problem")}
            </Link>
          )
        }
      >
        {findings.isPending ? (
          <Loading rows={4} />
        ) : findings.isError ? (
          <ErrorNote className="m-3" error={findings.error} onRetry={() => void findings.refetch()} />
        ) : !worst.length ? (
          <p className="px-4 py-3 text-sm text-ink-3">
            None are open. That covers only what was tested or scanned, and what those checks can find.
          </p>
        ) : (
          <ul className="divide-y divide-line">
            {worst.slice(0, NEXT).map((finding) => (
              <Problem key={finding.id} finding={finding} project={names.get(finding.project_id)} />
            ))}
          </ul>
        )}
      </List>
      <List
        title="Never tested"
        className="border-line max-xl:border-t xl:border-l"
        more={untested.length > NEXT && <span className="text-sm text-ink-3">{plural(untested.length, "endpoint")}</span>}
      >
        {!untested.length ? (
          <p className="px-4 py-3 text-sm text-ink-3">Every endpoint has had at least one run started.</p>
        ) : (
          <ul className="divide-y divide-line">
            {untested.slice(0, NEXT).map(({ project, well }) => (
              <Untested key={`${project.id} ${well.endpoint.id}`} project={project} well={well} />
            ))}
          </ul>
        )}
      </List>
    </div>
  );
}

function List({ title, more, className, children }: { title: string; more?: ReactNode; className?: string; children: ReactNode }) {
  return (
    <section aria-label={title} className={cx("min-w-0", className)}>
      <div className="panel-head">
        <h2>{title}</h2>
        {more}
      </div>
      {children}
    </section>
  );
}

function Problem({ finding, project }: { finding: Finding; project: string | undefined }) {
  return (
    <li>
      <Link to="/findings" search={{ finding: finding.id }} className="row-link px-4 py-1.5">
        <span className="flex flex-wrap items-center gap-x-2">
          <SeverityTag severity={finding.severity} className="text-xs" />
          <span className="min-w-0 text-sm [overflow-wrap:anywhere]">
            <Prose text={finding.title} />
          </span>
        </span>
        <span className="flex items-baseline justify-between gap-2">
          <span className="min-w-0 font-mono text-xs text-ink-3 [overflow-wrap:anywhere]">
            {finding.endpoint_id ?? (finding.file ? `${finding.file}:${finding.line ?? 1}` : finding.rule_id)}
            {project && <span className="font-sans">{` in ${project}`}</span>}
          </span>
          <span className="shrink-0">
            <FoundBy source={finding.source} />
          </span>
        </span>
      </Link>
    </li>
  );
}

function Untested({ project, well }: { project: Project; well: Well }) {
  return (
    <li>
      <Link
        to="/projects/$projectId/endpoint"
        params={{ projectId: project.id }}
        search={{ id: well.endpoint.id }}
        className="row-link flex items-center gap-2 px-4 py-1.5"
      >
        <WellGlyph well={well} className="size-5" />
        <span className="min-w-0 font-mono text-sm [overflow-wrap:anywhere]">{well.endpoint.id}</span>
        <span className="ml-auto shrink-0 text-xs text-ink-3">{project.name}</span>
      </Link>
    </li>
  );
}

function RecentRuns({ sessions, projects }: { sessions: Session[]; projects: Project[] }) {
  const names = new Map(projects.map((p) => [p.id, p.name]));
  return (
    <section aria-labelledby="recent" className="flex min-h-0 flex-col border-line max-lg:border-t lg:border-l">
      <div className="panel-head">
        <h2 id="recent">Recent runs</h2>
        <Link to="/history" className="link link-target text-sm">
          All runs
        </Link>
      </div>
      {!sessions.length ? (
        <p className="px-4 py-3 text-sm text-ink-3">Nothing has been tested yet. Select a well to open its endpoint and start a test.</p>
      ) : (
        <ul className="min-h-0 divide-y divide-line lg:overflow-auto">
          {sessions.map((session) => (
            <li key={session.id}>
              <SessionLink session={session} className="row-link px-4 py-2">
                <span className="block font-mono text-sm [overflow-wrap:anywhere]">{session.endpoint_id}</span>
                <span className="flex flex-wrap items-center gap-x-3 text-xs text-ink-3">
                  <StatusTag status={session.status} />
                  <SeveritySummary counts={session.counts} doubt={doubtOf(session)} empty={session.status === "completed" ? "No findings" : ""} />
                  {session.warnings.length > 0 && (
                    <span className="font-semibold text-danger">{plural(session.warnings.length, "warning")}</span>
                  )}
                  <span>{names.get(session.project_id) ?? "Deleted project"}</span>
                  <time dateTime={session.created_at} title={formatDateTime(session.created_at)}>
                    {formatAgo(session.created_at)}
                  </time>
                </span>
              </SessionLink>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function FirstRun({ health }: { health: Health | undefined }) {
  const checks: [string, boolean | undefined, string][] = [
    ["Proofcell server", health?.ok, health ? `version ${health.version}` : "waiting"],
    ["Docker", health?.docker, health?.docker ? `version ${health.docker_version ?? "unknown"}` : "start Docker to run tests"],
    ["Kill switch", health ? !health.kill_switch : undefined, health?.kill_switch ? "engaged, release it to run tests" : "released"],
  ];
  return (
    <div className="px-4 py-6 sm:px-8 sm:py-10">
      <div className="max-w-2xl">
        <h1 className="text-2xl">Import a project to start</h1>
        <p className="mt-3 max-w-[60ch] text-ink-2">
          Point Proofcell at a folder with an Express or FastAPI app. It works on a copy, lists the endpoints, and runs only the one you
          choose inside a Docker sandbox with no route to the internet.
        </p>
        <div className="mt-4 flex gap-2">
          <Link to="/import" className="btn btn-primary">
            Import a project
          </Link>
        </div>
        <SampleApps className="mt-8" />
        <Steps className="mt-8" />
        <dl className="mt-8 divide-y divide-line border-y border-line">
          {checks.map(([name, ok, detail]) => (
            <div key={name} className="flex flex-wrap items-center justify-between gap-2 py-2">
              <dt className="flex items-center gap-2">
                <span
                  aria-hidden
                  className={cx("size-2 rounded-full", ok === undefined ? "bg-edge" : ok ? "bg-pass" : "bg-danger")}
                />
                {name}
              </dt>
              <dd className={cx("text-sm", ok === false ? "text-danger" : "text-ink-3")}>
                {ok === false ? `Not ready: ${detail}` : detail}
              </dd>
            </div>
          ))}
        </dl>
      </div>
    </div>
  );
}
