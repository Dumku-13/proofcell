import { Link } from "@tanstack/react-router";
import { useState } from "react";
import type { Endpoint } from "../../api/types";
import { WellGlyph } from "../../components/Plate";
import { cx, Method, RoutePath } from "../../components/ui";
import { handlerPlace } from "../../lib/endpoint";
import { matchedFirst, shownMiddleware, unseenMatches } from "../../lib/filters";
import { paramPlace } from "../../lib/format";
import { wellResult, type Well } from "../../lib/plate";

/** The columns of the list, shared with its header. */
export const ROW_GRID = "lg:grid-cols-[13rem_minmax(0,5fr)_minmax(0,3fr)_minmax(0,3fr)_minmax(0,2fr)]";

/**
 * One endpoint, on one line on a wide screen. The whole row is a link. What a
 * line cannot hold is cut off for the eye only, so the link still says it all;
 * the other middlewares can be shown with the button beside the first.
 */
export function EndpointRow({
  projectId,
  endpoint,
  well,
  query,
  guards,
}: {
  projectId: string;
  endpoint: Endpoint;
  well: Well | undefined;
  query: string;
  /** What stands before a handler, in the plural of the project's stack. */
  guards: string;
}) {
  const [open, setOpen] = useState(false);
  const { file, line } = handlerPlace(endpoint);
  const slash = file.lastIndexOf("/") + 1;
  const { middlewares, params } = endpoint;
  const first = shownMiddleware(middlewares, query);
  const more = middlewares.length - 1;
  const unseen = unseenMatches(endpoint, query);
  const inputs = params.map((p) => `${p.name} ${paramPlace(p.location)}`).join(", ");

  return (
    <li className={cx("relative grid gap-x-3 has-[a:hover]:bg-raised", ROW_GRID)}>
      <Link
        data-endpoint
        to="/projects/$projectId/endpoint"
        params={{ projectId }}
        search={{ id: endpoint.id }}
        className="row-link col-span-full row-start-1 grid grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-3 px-4 py-1 focus-visible:bg-raised max-lg:py-1.5 lg:grid-cols-subgrid"
      >
        <span className="flex min-w-0 items-center gap-2 self-center">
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
        <span className="flex min-w-0 items-baseline gap-2 max-lg:order-first max-lg:col-span-2">
          <Method method={endpoint.method} />
          <span className="min-w-0 font-mono text-sm font-medium [overflow-wrap:anywhere]">
            <RoutePath path={endpoint.path} />
          </span>
        </span>
        {/* The folder gives way first: the file's name and line say more. */}
        <span className="flex min-w-0 font-mono text-xs text-ink-3" title={`${file}:${line}`}>
          {/* Nothing for a file without a folder: an empty box would set the line off its baseline. */}
          {slash > 0 && <span className="truncate">{file.slice(0, slash)}</span>}
          <span className="max-w-full shrink-0 truncate">
            {file.slice(slash)}:{line}
          </span>
        </span>
        <span
          className={cx(
            "min-w-0 font-mono text-xs text-ink-2 max-lg:sr-only",
            open ? "[overflow-wrap:anywhere]" : "truncate",
            more > 0 && "lg:pr-10",
          )}
          title={middlewares.join(", ") || undefined}
        >
          {middlewares.length ? (
            middlewares.map((name, i) => (
              <span key={`${i}-${name}`} className={cx(!open && i !== first && "sr-only")}>
                {i > 0 && <span className={cx(!open && "sr-only")}>, </span>}
                {name}
              </span>
            ))
          ) : (
            <span className="text-ink-3">none</span>
          )}
        </span>
        <span className={cx("min-w-0 text-xs text-ink-2 max-lg:sr-only", !open && "truncate")} title={inputs || undefined}>
          {params.length ? (
            matchedFirst(params, query).map((p, i) => (
              <span key={`${p.location}-${p.name}`}>
                {i > 0 && ", "}
                <span className="font-mono">{p.name}</span> <span className="text-ink-3">{paramPlace(p.location)}</span>
              </span>
            ))
          ) : (
            <span className="text-ink-3">none</span>
          )}
        </span>
        {/* For the eye, where the two columns above are not: the link says these already. */}
        {unseen.length > 0 && (
          <span aria-hidden className="col-span-2 min-w-0 font-mono text-xs text-ink-2 [overflow-wrap:anywhere] lg:hidden">
            <span className="font-sans text-ink-3">matched</span> {unseen.join(", ")}
          </span>
        )}
      </Link>
      {more > 0 && (
        <button
          type="button"
          aria-expanded={open}
          aria-label={open ? `Show less of ${endpoint.id}` : `+${more} more ${guards} of ${endpoint.id}`}
          onClick={() => setOpen(!open)}
          className="z-10 col-start-4 row-start-1 min-h-6 min-w-8 justify-self-end self-start rounded-sm font-mono text-xs text-ink-2 hover:bg-surface hover:text-ink max-lg:hidden lg:mt-0.5"
        >
          {open ? "less" : `+${more}`}
        </button>
      )}
    </li>
  );
}
