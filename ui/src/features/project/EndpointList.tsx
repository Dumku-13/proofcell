import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useEffect, useRef, type KeyboardEvent } from "react";
import { endpointsQuery, projectQuery, sessionsQuery } from "../../api/queries";
import type { Endpoint } from "../../api/types";
import { Plate, PlateLegend, WellGlyph } from "../../components/Plate";
import { cx, Empty, ErrorNote, Loading, Method, Panel } from "../../components/ui";
import { filterEndpoints } from "../../lib/filters";
import { handlerPlace } from "../../lib/endpoint";
import { plural, paramPlace } from "../../lib/format";
import { buildPlate, coverage, wellResult, type Well } from "../../lib/plate";

const ROW = "a[data-endpoint]";
const GRID = "lg:grid-cols-[13rem_minmax(0,5fr)_minmax(0,3fr)_minmax(0,2fr)_minmax(0,3fr)]";

export function EndpointList({ projectId }: { projectId: string }) {
  const { q = "", view } = useSearch({ from: "/projects/$projectId" });
  const navigate = useNavigate({ from: "/projects/$projectId" });
  const endpoints = useQuery(endpointsQuery(projectId));
  const project = useQuery(projectQuery(projectId));
  const sessions = useQuery({ ...sessionsQuery(), refetchInterval: 4000 });
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);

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
  const shown = filterEndpoints(endpoints.data, q);
  const plate = buildPlate(
    endpoints.data,
    (sessions.data ?? []).filter((s) => s.project_id === projectId),
    project.data?.copied_at,
  );
  const wells = new Map(plate.rows.flatMap((row) => row.wells).map((well) => [well.endpoint.id, well]));
  const show = (next: "plate" | undefined) =>
    void navigate({ search: { ...(next ? { view: next } : {}), ...(q ? { q } : {}) }, replace: true });
  const views = (
    <div role="group" aria-label="Show endpoints as" className="flex">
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
  );
  // Without the runs nothing is known, which must not read as "never tested".
  const unknown = sessions.isError && !sessions.data;

  if (view === "plate") {
    return (
      <div>
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-4 py-2">
          <PlateLegend plates={[plate]} />
          {views}
        </div>
        <div className="px-4 py-3">
          {unknown ? (
            <ErrorNote error={sessions.error} onRetry={() => void sessions.refetch()} />
          ) : sessions.isPending ? (
            <Loading rows={4} label="Loading the plate" />
          ) : (
            <Plate projectId={projectId} projectName={project.data?.name ?? "this project"} plate={plate} />
          )}
        </div>
      </div>
    );
  }

  /** Arrows, Home and End move between rows; Enter follows the link as usual. */
  const move = (event: KeyboardEvent) => {
    const rows = [...(list.current?.querySelectorAll<HTMLAnchorElement>(ROW) ?? [])];
    const at = rows.indexOf(document.activeElement as HTMLAnchorElement);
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
          className="input max-w-md flex-1"
          aria-label="Filter endpoints"
          placeholder="Filter by method, path, file, middleware or parameter"
          value={q}
          onChange={(e) => void navigate({ search: e.target.value ? { q: e.target.value } : {}, replace: true })}
        />
        <p role="status" className="text-sm text-ink-3">
          {q ? `${shown.length} of ${plural(endpoints.data.length, "endpoint")}` : plural(endpoints.data.length, "endpoint")}
        </p>
        <p className="ml-auto hidden text-xs text-ink-3 xl:block">
          <span className="kbd">/</span> filter <span className="kbd">↑</span> <span className="kbd">↓</span> move{" "}
          <span className="kbd">Enter</span> open
        </p>
        <div className="max-xl:ml-auto">{views}</div>
      </div>
      {sessions.data && <p className="border-b border-line bg-surface px-4 py-1 text-xs text-ink-2">{coverage(plate)}</p>}
      {unknown && <ErrorNote className="mx-4 my-2" error={sessions.error} onRetry={() => void sessions.refetch()} />}
      <Panel className="dense">
        {!endpoints.data.length ? (
          <Empty title="No Express routes found">
            Proofcell looks for app and router calls such as app.get(). Check the Files tab, or set the entry file in
            proofcell.json and import again.
          </Empty>
        ) : !shown.length ? (
          <Empty title="No endpoint matches the filter" />
        ) : (
          <>
            <div aria-hidden className={cx("hidden gap-3 border-b border-line px-4 py-1 text-sm text-ink-3 lg:grid", GRID)}>
              <span>Last result</span>
              <span>Method and path</span>
              <span>File</span>
              <span>Middleware</span>
              <span>Inputs</span>
            </div>
            <ul ref={list} className="divide-y divide-line">
              {shown.map((endpoint) => (
                <EndpointRow
                  key={endpoint.id}
                  projectId={projectId}
                  endpoint={endpoint}
                  well={sessions.data ? wells.get(endpoint.id) : undefined}
                />
              ))}
            </ul>
          </>
        )}
      </Panel>
    </div>
  );
}

function EndpointRow({ projectId, endpoint, well }: { projectId: string; endpoint: Endpoint; well: Well | undefined }) {
  return (
    <li>
      <Link
        data-endpoint
        to="/projects/$projectId/endpoint"
        params={{ projectId }}
        search={{ id: endpoint.id }}
        className={cx("row-link grid gap-x-3 gap-y-0.5 px-4 py-1.5 focus-visible:bg-raised", GRID)}
      >
        <span className="flex items-center gap-2 max-lg:order-last">
          {well ? (
            <>
              <WellGlyph well={well} className="size-5" />
              <span className={cx("text-xs", well.state === "found" ? "font-semibold text-ink" : "text-ink-3")}>
                {wellResult(well)}
                {well.later && ", a later run did not finish"}
                {well.stale && ", code copied since"}
              </span>
            </>
          ) : (
            <span className="text-xs text-ink-3">Runs not loaded</span>
          )}
        </span>
        <span className="flex min-w-0 items-baseline gap-2">
          <Method method={endpoint.method} />
          <span className="min-w-0 font-mono text-sm font-medium [overflow-wrap:anywhere]">{endpoint.path}</span>
        </span>
        <span className="min-w-0 font-mono text-xs text-ink-3 [overflow-wrap:anywhere]">
          {handlerPlace(endpoint).file}:{handlerPlace(endpoint).line}
        </span>
        <span className="min-w-0 font-mono text-xs text-ink-2 [overflow-wrap:anywhere]">
          {endpoint.middlewares.length ? endpoint.middlewares.join(", ") : <span className="hidden text-ink-3 lg:inline">none</span>}
        </span>
        <span className="min-w-0 text-xs text-ink-2 [overflow-wrap:anywhere]">
          {endpoint.params.length ? (
            endpoint.params.map((p, i) => (
              <span key={`${p.location}-${p.name}`}>
                {i > 0 && ", "}
                <span className="font-mono">{p.name}</span> <span className="text-ink-3">{paramPlace(p.location)}</span>
              </span>
            ))
          ) : (
            <span className="hidden text-ink-3 lg:inline">none</span>
          )}
        </span>
      </Link>
    </li>
  );
}
