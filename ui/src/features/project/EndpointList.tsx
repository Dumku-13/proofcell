import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useEffect, useRef, type KeyboardEvent } from "react";
import { endpointsQuery } from "../../api/queries";
import type { Endpoint } from "../../api/types";
import { Empty, ErrorNote, Loading, Method, Panel } from "../../components/ui";
import { filterEndpoints } from "../../lib/filters";
import { handlerPlace } from "../../lib/endpoint";
import { plural } from "../../lib/format";

const ROW = "a[data-endpoint]";

export function EndpointList({ projectId }: { projectId: string }) {
  const { q = "" } = useSearch({ from: "/projects/$projectId" });
  const navigate = useNavigate({ from: "/projects/$projectId" });
  const endpoints = useQuery(endpointsQuery(projectId));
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
        <p className="ml-auto hidden text-xs text-ink-3 md:block">
          <span className="kbd">/</span> filter <span className="kbd">↑</span> <span className="kbd">↓</span> move{" "}
          <span className="kbd">Enter</span> open
        </p>
      </div>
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
            <div aria-hidden className="hidden grid-cols-[minmax(0,5fr)_minmax(0,3fr)_minmax(0,2fr)_minmax(0,3fr)] gap-3 border-b border-line px-4 py-1 text-sm text-ink-3 lg:grid">
              <span>Method and path</span>
              <span>File</span>
              <span>Middleware</span>
              <span>Inputs</span>
            </div>
            <ul ref={list} className="divide-y divide-line">
              {shown.map((endpoint) => (
                <EndpointRow key={endpoint.id} projectId={projectId} endpoint={endpoint} />
              ))}
            </ul>
          </>
        )}
      </Panel>
    </div>
  );
}

function EndpointRow({ projectId, endpoint }: { projectId: string; endpoint: Endpoint }) {
  return (
    <li>
      <Link
        data-endpoint
        to="/projects/$projectId/endpoint"
        params={{ projectId }}
        search={{ id: endpoint.id }}
        className="row-link grid gap-x-3 gap-y-0.5 px-4 py-1.5 lg:grid-cols-[minmax(0,5fr)_minmax(0,3fr)_minmax(0,2fr)_minmax(0,3fr)] focus-visible:bg-raised"
      >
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
                <span className="font-mono">{p.name}</span> <span className="text-ink-3">{p.location}</span>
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
