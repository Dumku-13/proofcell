import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Fragment } from "react";
import { endpointsQuery, healthQuery, projectsQuery, sessionsQuery, statsQuery } from "../../api/queries";
import type { Health, Project, Session, Stats } from "../../api/types";
import { Plate, PlateLegend } from "../../components/Plate";
import { SessionLink } from "../../components/SessionTable";
import { cx, ErrorNote, Loading, Page, Screen, SeveritySummary, StatusTag } from "../../components/ui";
import { formatAgo, formatDateTime, plural } from "../../lib/format";
import { SEVERITIES, SEVERITY_LABEL, SEVERITY_TEXT, total } from "../../lib/severity";
import { useTitle } from "../../lib/useTitle";

export function OverviewScreen() {
  useTitle("Overview");
  const stats = useQuery(statsQuery);
  const projects = useQuery(projectsQuery);
  const sessions = useQuery({ ...sessionsQuery(), refetchInterval: 4000 });
  const health = useQuery(healthQuery);

  if (stats.isPending || projects.isPending || sessions.isPending) {
    return (
      <Page>
        <Loading rows={6} />
      </Page>
    );
  }
  if (stats.isError || projects.isError || sessions.isError) {
    return (
      <Page>
        <ErrorNote
          error={stats.error ?? projects.error ?? sessions.error}
          onRetry={() => void Promise.all([stats.refetch(), projects.refetch(), sessions.refetch()])}
        />
      </Page>
    );
  }
  if (!projects.data.length) return <FirstRun health={health.data} />;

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
      bodyClass="lg:grid lg:grid-cols-[minmax(0,1fr)_21rem] lg:overflow-hidden"
    >
      <div className="min-w-0 lg:overflow-auto" role="region" aria-label="Plates" tabIndex={0}>
        {projects.data.map((project) => (
          <ProjectPlate key={project.id} project={project} sessions={sessions.data} />
        ))}
        <div className="px-4 py-3">
          <PlateLegend />
        </div>
      </div>
      <RecentRuns sessions={stats.data.recent_sessions} projects={projects.data} />
    </Screen>
  );
}

/** What is open across all projects, each count a way to the list. */
function OpenProblems({ stats }: { stats: Stats }) {
  if (!total(stats.findings)) return <>. No open problems.</>;
  const present = SEVERITIES.filter((s) => stats.findings[s] > 0);
  return (
    <>
      . Open problems:{" "}
      {present.map((severity, i) => (
        <Fragment key={severity}>
          {i > 0 && ", "}
          <Link to="/findings" search={{ severity: [severity] }} className={cx("font-semibold underline underline-offset-3", SEVERITY_TEXT[severity])}>
            {stats.findings[severity]} {SEVERITY_LABEL[severity].toLowerCase()}
          </Link>
        </Fragment>
      ))}
    </>
  );
}

function ProjectPlate({ project, sessions }: { project: Project; sessions: Session[] }) {
  const endpoints = useQuery(endpointsQuery(project.id));
  return (
    <section aria-labelledby={`plate-${project.id}`} className="border-b border-line px-4 py-3">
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
      {endpoints.isPending ? (
        <Loading rows={3} label={`Loading the endpoints of ${project.name}`} />
      ) : endpoints.isError ? (
        <ErrorNote error={endpoints.error} onRetry={() => void endpoints.refetch()} />
      ) : (
        <Plate
          projectId={project.id}
          projectName={project.name}
          endpoints={endpoints.data}
          sessions={sessions}
          copiedAt={project.created_at}
          legend={false}
        />
      )}
    </section>
  );
}

function RecentRuns({ sessions, projects }: { sessions: Session[]; projects: Project[] }) {
  const names = new Map(projects.map((p) => [p.id, p.name]));
  return (
    <section aria-labelledby="recent" className="flex min-h-0 flex-col max-lg:border-t lg:border-l border-line">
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
                  <SeveritySummary counts={session.counts} empty={session.status === "completed" ? "No findings" : ""} />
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
          Point Proofcell at a folder with an Express app. It works on a copy, lists the endpoints, and runs only the one you
          choose inside a Docker sandbox with no route to the internet.
        </p>
        <div className="mt-4 flex gap-2">
          <Link to="/import" className="btn btn-primary">
            Import a project
          </Link>
        </div>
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
