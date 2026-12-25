import { useQueries, useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { endpointsQuery, projectsQuery, sessionsQuery } from "../../api/queries";
import { Empty, ErrorNote, Loading, Screen } from "../../components/ui";
import { formatDateTime, plural } from "../../lib/format";
import { buildPlate, coverage } from "../../lib/plate";
import { useTitle } from "../../lib/useTitle";
import { words } from "../../lib/stack";

export function ProjectsScreen() {
  useTitle("Projects");
  const projects = useQuery(projectsQuery);
  const sessions = useQuery(sessionsQuery());
  const endpoints = useQueries({ queries: (projects.data ?? []).map((p) => endpointsQuery(p.id)) });
  return (
    <Screen
      title="Projects"
      actions={
        <Link to="/import" className="btn btn-primary">
          Import a project
        </Link>
      }
    >
      {projects.isPending ? (
        <Loading />
      ) : projects.isError ? (
        <ErrorNote className="m-4" error={projects.error} onRetry={() => void projects.refetch()} />
      ) : !projects.data.length ? (
        <Empty title="No projects yet">Import a folder with an Express or FastAPI app to list its endpoints.</Empty>
      ) : (
        <ul className="divide-y divide-line border-b border-line">
          {projects.data.map((project, i) => {
            const list = endpoints[i]?.data;
            const own = sessions.data?.filter((s) => s.project_id === project.id);
            return (
              <li key={project.id}>
                <Link to="/projects/$projectId" params={{ projectId: project.id }} className="row-link px-4 py-2.5">
                  <span className="flex flex-wrap items-baseline justify-between gap-x-3">
                    <span className="min-w-0 truncate text-lg font-semibold [font-stretch:108%]">{project.name}</span>
                    <span className="text-sm text-ink-3">
                      {words(project.stack).name}, {plural(project.endpoint_count, "endpoint")}, imported {formatDateTime(project.created_at)}
                    </span>
                  </span>
                  <span className="block truncate font-mono text-xs text-ink-3">{project.source_path}</span>
                  {list && own && <span className="block text-sm text-ink-2">{coverage(buildPlate(list, own, project.copied_at))}</span>}
                </Link>
              </li>
            );
          })}
        </ul>
      )}
    </Screen>
  );
}
