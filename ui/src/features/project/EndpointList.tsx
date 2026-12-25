import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { useEffect, useRef, type KeyboardEvent } from "react";
import { endpointsQuery, projectQuery, sessionsQuery } from "../../api/queries";
import { Plate, PlateLegend } from "../../components/Plate";
import { cx, Empty, ErrorNote, Loading, Panel } from "../../components/ui";
import { filterEndpoints } from "../../lib/filters";
import { plural } from "../../lib/format";
import { words } from "../../lib/stack";
import { buildPlate, coverage } from "../../lib/plate";
import { EndpointRow, ROW_GRID } from "./EndpointRow";

const ROW = "a[data-endpoint]";
const WELL = "a[data-well]";

export function EndpointList({ projectId }: { projectId: string }) {
  const { q = "", view } = useSearch({ from: "/projects/$projectId" });
  const navigate = useNavigate({ from: "/projects/$projectId" });
  const endpoints = useQuery(endpointsQuery(projectId));
  const project = useQuery(projectQuery(projectId));
  const sessions = useQuery({ ...sessionsQuery(), refetchInterval: 4000 });
  const input = useRef<HTMLInputElement>(null);
  const body = useRef<HTMLDivElement>(null);

  // "/" jumps to the filter from anywhere on the screen.
  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      const typing = (event.target as HTMLElement).closest("input, textarea, select, dialog");
      if (event.key === "/" && !typing) {
        event.preventDefault();
        input.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (endpoints.isPending) return <Loading rows={6} label="Loading endpoints" />;
  if (endpoints.isError) return <ErrorNote error={endpoints.error} onRetry={() => void endpoints.refetch()} />;
  const asPlate = view === "plate";
  const shown = filterEndpoints(endpoints.data, q);
  const runs = (sessions.data ?? []).filter((s) => s.project_id === projectId);
  const plate = buildPlate(endpoints.data, runs, project.data?.copied_at);
  const filtered = q ? buildPlate(shown, runs, project.data?.copied_at) : plate;
  const wells = new Map(plate.rows.flatMap((row) => row.wells).map((well) => [well.endpoint.id, well]));
  // Without the runs nothing is known, which must not read as "never tested".
  const unknown = sessions.isError && !sessions.data;
  const count = plural(endpoints.data.length, "endpoint");

  const show = (next: "plate" | undefined) =>
    void navigate({ search: { ...(next ? { view: next } : {}), ...(q ? { q } : {}) }, replace: true });

  /** From the filter, down or Enter goes into the list; in it, arrows, Home and End move between rows. */
  const move = (event: KeyboardEvent) => {
    const from = event.target as HTMLElement;
    // The wells move among themselves; the rows are walked from here.
    if (asPlate && from !== input.current) return;
    const rows = [...(body.current?.querySelectorAll<HTMLAnchorElement>(asPlate ? WELL : ROW) ?? [])];
    const at = rows.indexOf(document.activeElement as HTMLAnchorElement);
    if (at === -1 && from !== input.current) return;
    let to: number;
    if (event.key === "ArrowDown") to = at + 1;
    else if (event.key === "ArrowUp") to = at - 1;
    else if (event.key === "Home" && at >= 0) to = 0;
    else if (event.key === "End" && at >= 0) to = rows.length - 1;
    else if (event.key === "Enter" && at === -1) {
      event.preventDefault();
      rows[0]?.click();
      return;
    } else return;
    event.preventDefault();
    if (to < 0) input.current?.focus();
    else rows[Math.min(to, rows.length - 1)]?.focus();
  };

  return (
    <div onKeyDown={move}>
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-2">
        <input
          ref={input}
          type="search"
          className="input max-w-md flex-1 max-sm:basis-full"
          aria-label="Filter endpoints"
          placeholder="Method, path, file or parameter"
          value={q}
          onChange={(e) =>
            void navigate({ search: { ...(view ? { view } : {}), ...(e.target.value ? { q: e.target.value } : {}) }, replace: true })
          }
        />
        <p role="status" className="text-sm text-ink-3">
          {q ? `${shown.length} of ${count}` : count}
        </p>
        <p className="ml-auto hidden text-xs text-ink-3 xl:block">
          <span className="kbd">/</span> filter{" "}
          {asPlate && (
            <>
              <span className="kbd">←</span> <span className="kbd">→</span>{" "}
            </>
          )}
          <span className="kbd">↑</span> <span className="kbd">↓</span> move <span className="kbd">Enter</span> open
        </p>
        <div role="group" aria-label="Show endpoints as" className="flex max-xl:ml-auto">
          {([undefined, "plate"] as const).map((name) => (
            <button
              key={name ?? "list"}
              type="button"
              aria-pressed={view === name}
              onClick={() => show(name)}
              className={cx("btn rounded-none first:rounded-l-md last:rounded-r-md last:-ml-px", view === name && "border-ink bg-raised")}
            >
              {name ? "Plate" : "List"}
            </button>
          ))}
        </div>
      </div>
      {sessions.data && !asPlate && <p className="border-b border-line bg-surface px-4 py-1 text-xs text-ink-2">{coverage(plate)}</p>}
      {unknown && <ErrorNote className="mx-4 my-2" error={sessions.error} onRetry={() => void sessions.refetch()} />}
      <div ref={body}>
        <Panel className="dense">
          {!endpoints.data.length ? (
            <Empty title={`No ${words(project.data?.stack).name} routes found`}>
              {project.data?.stack === "fastapi"
                ? "Proofcell looks for app and router decorators such as @app.get()."
                : "Proofcell looks for app and router calls such as app.get()."}{" "}
              Check the Files tab, or set the entry file in proofcell.json and import again.
            </Empty>
          ) : !shown.length ? (
            <Empty title="No endpoint matches the filter" />
          ) : asPlate ? (
            unknown ? null : sessions.isPending ? (
              <Loading rows={4} label="Loading the plate" />
            ) : (
              <div className="space-y-2 px-4 py-3">
                <PlateLegend plates={[filtered]} />
                <Plate
                  projectId={projectId}
                  projectName={project.data?.name ?? "this project"}
                  plate={filtered}
                  about={plate}
                  named
                />
              </div>
            )
          ) : (
            <>
              {/* Built as the rows are, or the columns drift apart by the padding. */}
              <div aria-hidden className={cx("hidden gap-x-3 border-b border-line text-sm text-ink-3 lg:grid", ROW_GRID)}>
                <div className="col-span-full grid grid-cols-subgrid gap-x-3 px-4 py-1">
                  <span>Last result</span>
                  <span>Method and path</span>
                  <span>File</span>
                  <span>{words(project.data?.stack).guard.column}</span>
                  <span>Inputs</span>
                </div>
              </div>
              <ul className="divide-y divide-line">
                {shown.map((endpoint) => (
                  <EndpointRow
                    key={endpoint.id}
                    projectId={projectId}
                    endpoint={endpoint}
                    well={sessions.data ? wells.get(endpoint.id) : undefined}
                    query={q}
                    guards={words(project.data?.stack).guard.many}
                  />
                ))}
              </ul>
            </>
          )}
        </Panel>
      </div>
    </div>
  );
}
