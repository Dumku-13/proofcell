import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { healthQuery, projectsQuery, statsQuery } from "../../api/queries";
import type { Health, Stats } from "../../api/types";
import { SessionTable } from "../../components/SessionTable";
import { cx, Empty, ErrorNote, Loading, Page, PageHeader, Panel, SeverityMark } from "../../components/ui";
import { plural } from "../../lib/format";
import { SEVERITIES, SEVERITY_LABEL, SEVERITY_TEXT } from "../../lib/severity";
import { useTitle } from "../../lib/useTitle";

export function OverviewScreen() {
  useTitle("Overview");
  const stats = useQuery(statsQuery);
  const projects = useQuery(projectsQuery);
  const health = useQuery(healthQuery);

  if (stats.isPending || projects.isPending) {
    return (
      <Page>
        <Loading rows={6} />
      </Page>
    );
  }
  if (stats.isError || projects.isError) {
    return (
      <Page>
        <ErrorNote error={stats.error ?? projects.error} onRetry={() => void Promise.all([stats.refetch(), projects.refetch()])} />
      </Page>
    );
  }
  if (!projects.data.length) return <FirstRun health={health.data} />;

  return (
    <Page wide>
      <PageHeader
        title="Overview"
        meta={`${plural(stats.data.projects, "project")}, ${plural(stats.data.sessions, "test run")}`}
        actions={
          <Link to="/import" className="btn">
            Import a project
          </Link>
        }
      />
      <SeverityStrip stats={stats.data} />
      <div className="mt-4 grid gap-4 xl:grid-cols-[minmax(0,1fr)_22rem]">
        <Panel
          title="Recent runs"
          actions={
            <Link to="/history" className="link link-target text-sm">
              All runs
            </Link>
          }
        >
          {stats.data.recent_sessions.length ? (
            <SessionTable sessions={stats.data.recent_sessions} projects={projects.data} />
          ) : (
            <Empty title="Nothing has been tested yet">Open a project, pick an endpoint and start a test.</Empty>
          )}
        </Panel>
        <Panel title="Projects">
          <ul className="divide-y divide-line">
            {projects.data.map((project) => (
              <li key={project.id}>
                <Link to="/projects/$projectId" params={{ projectId: project.id }} className="row-link px-3 py-2">
                  <span className="flex justify-between gap-3">
                    <span className="min-w-0 truncate font-medium">{project.name}</span>
                    <span className="whitespace-nowrap text-sm text-ink-3">{plural(project.endpoint_count, "endpoint")}</span>
                  </span>
                  <span className="block truncate font-mono text-xs text-ink-3">{project.source_path}</span>
                </Link>
              </li>
            ))}
          </ul>
        </Panel>
      </div>
    </Page>
  );
}

function SeverityStrip({ stats }: { stats: Stats }) {
  return (
    <section aria-label="Findings by severity" className="panel grid grid-cols-5 divide-x divide-line overflow-hidden">
      {SEVERITIES.map((severity) => {
        const n = stats.findings[severity];
        return (
          <Link
            key={severity}
            to="/findings"
            search={{ severity: [severity] }}
            className="row-link min-w-0 px-2 py-2.5 sm:px-4"
          >
            <span className={cx("block text-2xl font-semibold tabular-nums", n ? SEVERITY_TEXT[severity] : "text-ink-3")}>
              {n}
            </span>
            <span className={cx("flex items-center gap-1.5 text-xs sm:text-sm", n ? SEVERITY_TEXT[severity] : "text-ink-3")}>
              <span className="hidden sm:inline">
                <SeverityMark severity={severity} />
              </span>
              <span className="truncate">{SEVERITY_LABEL[severity]}</span>
            </span>
          </Link>
        );
      })}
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
    <Page>
      <div className="max-w-2xl py-4 sm:py-10">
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
    </Page>
  );
}
