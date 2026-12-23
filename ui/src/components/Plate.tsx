/**
 * The plate: a project's endpoints as wells, so what was never tested is as plain
 * as what was found. Every well is a link; hovering or focusing one reads it out.
 */
import { Link } from "@tanstack/react-router";
import { useState, type KeyboardEvent } from "react";
import type { Endpoint, Session, Severity } from "../api/types";
import { buildPlate, coverage, wellName, type Well, type WellState } from "../lib/plate";
import { SEVERITY_LABEL } from "../lib/severity";
import { cx } from "./ui";

const FILL: Record<Severity, string> = {
  critical: "var(--color-critical)",
  high: "var(--color-high)",
  medium: "var(--color-medium)",
  low: "var(--color-low)",
  info: "var(--color-info)",
};

type Mark = Pick<Well, "state" | "severity" | "later" | "stale">;

/** The drawing of one well. Shape carries the state; colour only repeats it. */
export function WellGlyph({ well, className }: { well: Mark; className?: string }) {
  const { state, severity } = well;
  return (
    <svg viewBox="0 0 28 28" aria-hidden className={cx("shrink-0", className ?? "size-7")}>
      {state === "untested" && <circle cx="14" cy="14" r="9.5" fill="var(--color-bg)" stroke="var(--color-edge)" strokeWidth="1.5" />}
      {state === "clear" && (
        <>
          <circle cx="14" cy="14" r="9.5" fill="none" stroke="var(--color-ink-3)" strokeWidth="1.5" />
          <circle cx="14" cy="14" r="2.5" fill="var(--color-ink-3)" />
        </>
      )}
      {state === "read" && (
        <>
          <circle cx="14" cy="14" r="9.5" fill="none" stroke="var(--color-ink-3)" strokeWidth="1.5" />
          <rect x="10" y="13" width="8" height="2" fill="var(--color-ink-3)" />
        </>
      )}
      {state === "unfinished" && (
        <circle cx="14" cy="14" r="9.5" fill="none" stroke="var(--color-ink-2)" strokeWidth="1.75" strokeDasharray="3.6 3.85" />
      )}
      {state === "running" && (
        <>
          <circle cx="14" cy="14" r="9.5" fill="none" stroke="var(--color-running)" strokeOpacity="0.3" strokeWidth="2.5" />
          <circle cx="14" cy="14" r="9.5" fill="none" stroke="var(--color-running)" strokeWidth="2.5" strokeDasharray="17 43" className="orbit" />
          <circle cx="14" cy="14" r="3" fill="var(--color-running)" />
        </>
      )}
      {state === "found" && severity && (
        <>
          <circle cx="14" cy="14" r="10.5" fill={FILL[severity]} />
          <text x="14" y="18.2" textAnchor="middle" fontSize="12" fontWeight="750" fill="var(--color-bg)">
            {SEVERITY_LABEL[severity].charAt(0)}
          </text>
        </>
      )}
      {/* Around the result: what has happened since. */}
      {well.later && (
        <circle cx="14" cy="14" r="13" fill="none" stroke="var(--color-ink-2)" strokeWidth="1.25" strokeDasharray="4 4" />
      )}
      {well.stale && !well.later && (
        <circle cx="14" cy="14" r="13" fill="none" stroke="var(--color-ink-3)" strokeWidth="1.5" strokeDasharray="0.1 4" strokeLinecap="round" />
      )}
    </svg>
  );
}

const WELL = "a[data-well]";

/** Arrows walk the wells; up and down go to the neighbouring rows. */
function move(event: KeyboardEvent<HTMLElement>) {
  const root = event.currentTarget;
  const wells = [...root.querySelectorAll<HTMLAnchorElement>(WELL)];
  const at = wells.indexOf(document.activeElement as HTMLAnchorElement);
  const current = wells[at];
  if (!current) return;
  const rows = [...root.querySelectorAll<HTMLElement>("[data-row]")];
  const row = rows.indexOf(current.closest<HTMLElement>("[data-row]") as HTMLElement);
  const inRow = (index: number) => rows[index]?.querySelector<HTMLAnchorElement>(WELL);
  const next =
    event.key === "ArrowRight"
      ? wells[at + 1]
      : event.key === "ArrowLeft"
        ? wells[at - 1]
        : event.key === "ArrowDown"
          ? inRow(row + 1)
          : event.key === "ArrowUp"
            ? inRow(row - 1)
            : event.key === "Home"
              ? wells[0]
              : event.key === "End"
                ? wells[wells.length - 1]
                : undefined;
  if (next === undefined) return;
  event.preventDefault();
  next?.focus();
}

export function Plate({
  projectId,
  projectName,
  endpoints,
  sessions,
  copiedAt,
  legend = true,
}: {
  projectId: string;
  projectName: string;
  endpoints: Endpoint[];
  sessions: Session[];
  /** When the project's code was last copied. */
  copiedAt: string;
  legend?: boolean;
}) {
  const plate = buildPlate(endpoints, sessions.filter((s) => s.project_id === projectId), copiedAt);
  const [read, setRead] = useState<Well | null>(null);
  // A few wells can be large; many are set small, in columns.
  const columns = plate.total > 24;
  // The row labels share one column, as wide as the longest segment.
  const label = `${Math.min(16, Math.max(...plate.rows.map((row) => row.segment.length)) + 1)}ch`;
  if (!plate.total) return <p className="text-sm text-ink-3">No Express routes were found, so there is nothing to test.</p>;
  return (
    <div className="space-y-2">
      <p className="text-sm text-ink-2">{coverage(plate)}</p>
      <div
        role="group"
        aria-label={`Plate of ${projectName}`}
        onKeyDown={move}
        onMouseLeave={() => setRead(null)}
        className={cx(columns && "columns-[19rem] gap-x-10")}
      >
        {plate.rows.map((row) => (
          <div
            key={row.segment}
            data-row
            className="grid break-inside-avoid gap-x-3 py-0.5 font-mono text-xs"
            style={{ gridTemplateColumns: `${label} minmax(0,1fr)` }}
          >
            <span className={cx("truncate text-ink-2", columns ? "pt-1.5" : "pt-2.5")} title={row.segment}>
              {row.segment}
            </span>
            <ul aria-label={row.segment} className="flex flex-wrap gap-1">
              {row.wells.map((well) => (
                <li key={well.endpoint.id}>
                  <WellLink projectId={projectId} well={well} onRead={setRead} size={columns ? "size-7" : "size-9"} />
                </li>
              ))}
            </ul>
          </div>
        ))}
      </div>
      <p aria-hidden className="min-h-5 truncate font-mono text-xs text-ink-2">
        {read ? wellName(read) : <span className="font-sans text-ink-3">Point at a well to read it; select it to open the endpoint.</span>}
      </p>
      {legend && <PlateLegend />}
    </div>
  );
}

function WellLink({
  projectId,
  well,
  onRead,
  size,
}: {
  projectId: string;
  well: Well;
  onRead: (well: Well) => void;
  size: string;
}) {
  const props = {
    "data-well": true,
    "data-state": well.state,
    "aria-label": wellName(well),
    title: wellName(well),
    onFocus: () => onRead(well),
    onMouseEnter: () => onRead(well),
    className: cx("grid place-items-center rounded-full hover:bg-raised", size),
  };
  const running = well.state === "running" && well.latest;
  return running ? (
    <Link {...props} to="/runs/$sessionId" params={{ sessionId: running.id }}>
      <WellGlyph well={well} className={size} />
    </Link>
  ) : (
    <Link {...props} to="/projects/$projectId/endpoint" params={{ projectId }} search={{ id: well.endpoint.id }}>
      <WellGlyph well={well} className={size} />
    </Link>
  );
}

const blank = { later: null, stale: false, severity: null } as const;
const state = (name: WellState): Mark => ({ ...blank, state: name });

const LEGEND: [Mark, string][] = [
  [state("untested"), "Never tested"],
  [{ ...blank, state: "found", severity: "critical" }, "Worst finding: critical"],
  [{ ...blank, state: "found", severity: "high" }, "High"],
  [{ ...blank, state: "found", severity: "medium" }, "Medium"],
  [{ ...blank, state: "found", severity: "low" }, "Low"],
  [{ ...blank, state: "found", severity: "info" }, "Info"],
  [state("clear"), "Tested, nothing found"],
  [state("read"), "Source read, never run"],
  [state("unfinished"), "No run completed"],
  [state("running"), "Running"],
  [{ ...state("clear"), later: "failed" }, "A later run did not finish"],
  [{ ...state("clear"), stale: true }, "Code copied since"],
];

export function PlateLegend() {
  return (
    <ul aria-label="Key to the plate" className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-ink-3">
      {LEGEND.map(([mark, label]) => (
        <li key={label} className="flex items-center gap-1.5">
          <WellGlyph well={mark} className="size-4" />
          {label}
        </li>
      ))}
    </ul>
  );
}
