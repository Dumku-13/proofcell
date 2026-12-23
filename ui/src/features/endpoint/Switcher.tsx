/** The project's endpoints beside the open one, to move between them without going back. */
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState, type KeyboardEvent } from "react";
import { sessionsQuery } from "../../api/queries";
import type { Endpoint } from "../../api/types";
import { WellGlyph } from "../../components/Plate";
import { cx, ErrorNote } from "../../components/ui";
import { filterEndpoints } from "../../lib/filters";
import { buildPlate, wellName } from "../../lib/plate";

const LINK = "a[data-switch]";

export function Switcher({
  projectId,
  endpoints,
  current,
  copiedAt,
  beside,
}: {
  projectId: string;
  endpoints: Endpoint[];
  current: string;
  copiedAt: string | null | undefined;
  /** Takes the height of the screen and scrolls; folded above it, it stays short. */
  beside: boolean;
}) {
  const [q, setQ] = useState("");
  const sessions = useQuery({ ...sessionsQuery(), refetchInterval: 4000 });
  const plate = buildPlate(endpoints, (sessions.data ?? []).filter((s) => s.project_id === projectId), copiedAt);
  const wells = new Map(plate.rows.flatMap((r) => r.wells).map((w) => [w.endpoint.id, w]));
  const shown = filterEndpoints(endpoints, q);

  const move = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const links = [...event.currentTarget.querySelectorAll<HTMLAnchorElement>(LINK)];
    const at = links.indexOf(document.activeElement as HTMLAnchorElement);
    const next = links[at + (event.key === "ArrowDown" ? 1 : -1)];
    if (!next) return;
    event.preventDefault();
    next.focus();
  };

  return (
    <nav aria-label="Endpoints of the project" onKeyDown={move} className="dense flex min-h-0 flex-col">
      <div className="shrink-0 border-b border-line p-2">
        <input
          type="search"
          className="input"
          aria-label="Filter the endpoint list"
          placeholder="Filter endpoints"
          value={q}
          onChange={(e) => setQ(e.target.value)}
        />
      </div>
      {sessions.isError && !sessions.data && (
        <ErrorNote className="m-2" error={sessions.error} onRetry={() => void sessions.refetch()} />
      )}
      <ul className={cx("min-h-0 flex-1 overflow-auto", !beside && "max-h-72")}>
        {shown.map((endpoint) => {
          const well = sessions.data ? wells.get(endpoint.id) : undefined;
          return (
            <li key={endpoint.id}>
              <Link
                data-switch
                to="/projects/$projectId/endpoint"
                params={{ projectId }}
                search={{ id: endpoint.id }}
                title={well ? wellName(well) : endpoint.id}
                aria-label={well ? wellName(well) : endpoint.id}
                aria-current={endpoint.id === current ? "page" : undefined}
                className={cx(
                  "row-link flex min-h-8 items-center gap-2 border-l-2 px-2 py-1",
                  endpoint.id === current ? "border-bone bg-raised" : "border-transparent",
                )}
              >
                {well ? <WellGlyph well={well} className="size-5" /> : <span className="size-5 shrink-0" />}
                <span className="min-w-0 font-mono text-xs [overflow-wrap:anywhere]">
                  <span className="text-ink-3">{endpoint.method}</span> {endpoint.path}
                </span>
              </Link>
            </li>
          );
        })}
      </ul>
      {!shown.length && <p className="px-3 py-3 text-sm text-ink-3">No endpoint matches.</p>}
    </nav>
  );
}
