import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { projectsQuery } from "../../api/queries";
import { Empty, ErrorNote, Loading, Page, PageHeader, Panel } from "../../components/ui";
import { formatDateTime, plural } from "../../lib/format";
import { useTitle } from "../../lib/useTitle";

export function ProjectsScreen() {
  useTitle("Projects");
  const projects = useQuery(projectsQuery);
  return (
    <Page>
      <PageHeader
        title="Projects"
        actions={
          <Link to="/import" className="btn btn-primary">
            Import a project
          </Link>
        }
      />
      <Panel>
        {projects.isPending ? (
          <Loading />
        ) : projects.isError ? (
          <ErrorNote className="m-3" error={projects.error} onRetry={() => void projects.refetch()} />
        ) : !projects.data.length ? (
          <Empty title="No projects yet">Import a folder with an Express app to list its endpoints.</Empty>
        ) : (
          <ul className="divide-y divide-line">
            {projects.data.map((project) => (
              <li key={project.id}>
                <Link to="/projects/$projectId" params={{ projectId: project.id }} className="row-link px-3 py-2.5">
                  <span className="flex flex-wrap items-baseline justify-between gap-x-3">
                    <span className="min-w-0 truncate font-medium">{project.name}</span>
                    <span className="text-sm text-ink-3">
                      {plural(project.endpoint_count, "endpoint")}, imported {formatDateTime(project.created_at)}
                    </span>
                  </span>
                  <span className="block truncate font-mono text-xs text-ink-3">{project.source_path}</span>
                </Link>
              </li>
            ))}
          </ul>
        )}
      </Panel>
    </Page>
  );
}
