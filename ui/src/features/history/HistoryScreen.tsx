import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { projectsQuery, sessionsQuery } from "../../api/queries";
import type { SessionStatus } from "../../api/types";
import { SessionTable } from "../../components/SessionTable";
import { Empty, ErrorNote, Loading, Page, PageHeader, Panel } from "../../components/ui";
import { filterSessions } from "../../lib/filters";
import { plural, STATUS_LABEL } from "../../lib/format";
import { useTitle } from "../../lib/useTitle";

export function HistoryScreen() {
  useTitle("History");
  const search = useSearch({ from: "/history" });
  const navigate = useNavigate({ from: "/history" });
  const sessions = useQuery({ ...sessionsQuery(), refetchInterval: 5000 });
  const projects = useQuery(projectsQuery);

  const set = (change: Partial<typeof search>) => {
    const merged: Record<string, string | undefined> = { ...search, ...change };
    const clean = Object.fromEntries(Object.entries(merged).filter(([, v]) => !!v));
    void navigate({ search: clean, replace: true });
  };
  const all = sessions.data ?? [];
  const shown = filterSessions(all, search);
  const filtered = !!(search.project ?? search.status ?? search.q);

  return (
    <Page>
      <PageHeader
        title="History"
        meta={sessions.data ? (filtered ? `${shown.length} of ${plural(all.length, "run")}` : plural(all.length, "run")) : undefined}
      />
      <div className="mb-3 flex flex-wrap gap-2">
        <select className="input w-auto max-w-56" aria-label="Project" value={search.project ?? ""} onChange={(e) => set({ project: e.target.value || undefined })}>
          <option value="">All projects</option>
          {(projects.data ?? []).map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
        <select className="input w-auto" aria-label="Status" value={search.status ?? ""} onChange={(e) => set({ status: (e.target.value || undefined) as SessionStatus | undefined })}>
          <option value="">Any status</option>
          {Object.entries(STATUS_LABEL).map(([value, label]) => (
            <option key={value} value={value}>
              {label}
            </option>
          ))}
        </select>
        <input type="search" className="input w-full sm:w-64" aria-label="Search runs" placeholder="Endpoint or error" value={search.q ?? ""} onChange={(e) => set({ q: e.target.value })} />
        {filtered && (
          <button type="button" className="btn btn-quiet" onClick={() => void navigate({ search: {}, replace: true })}>
            Clear filters
          </button>
        )}
      </div>
      <Panel>
        {sessions.isPending ? (
          <Loading rows={6} />
        ) : sessions.isError ? (
          <ErrorNote className="m-3" error={sessions.error} onRetry={() => void sessions.refetch()} />
        ) : !shown.length ? (
          <Empty title={all.length ? "No run matches these filters" : "No runs yet"}>
            {all.length ? null : "Open a project, pick an endpoint and start a test."}
          </Empty>
        ) : (
          <SessionTable sessions={shown} projects={projects.data ?? []} />
        )}
      </Panel>
    </Page>
  );
}
