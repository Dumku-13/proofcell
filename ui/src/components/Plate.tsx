/**
 * The plate: a project's endpoints as wells, so what was never tested is as plain
 * as what was found. Every well is a link. A small project names each well; a
 * large one is bare wells, read out on hover and focus, unless names are asked for.
 */
import { Link } from "@tanstack/react-router";
import { useState, type KeyboardEvent, type ReactNode } from "react";
import type { Severity } from "../api/types";
import { coverage, wellName, type Plate as PlateData, type Well, type WellState } from "../lib/plate";
import { SEVERITY_LABEL } from "../lib/severity";
import { cx, RoutePath } from "./ui";

/** Above this many endpoints the wells are too many to name. */
const NAMED = 30;

const FILL: Record<Severity, string> = {
  critical: "var(--color-critical)",
  high: "var(--color-high)",
  medium: "var(--color-medium)",
  low: "var(--color-low)",
  info: "var(--color-info)",
};

/**
 * The severity's initial, drawn: as text it would count as words of the link that
 * its name does not say.
 */
const INITIAL: Record<Severity, string> = {
  critical: "M17 10.5a4.5 4.5 0 1 0 0 7",
  high: "M10.75 9.5v9M17.25 9.5v9M10.75 14h6.5",
  medium: "M9.75 18.5v-9l4.25 5 4.25-5v9",
  low: "M11.5 9.5v9h6",
  info: "M14 9.5v9M11.75 9.5h4.5M11.75 18.5h4.5",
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
      {state === "unproven" && (
        <>
          <circle cx="14" cy="14" r="10" fill="none" stroke="var(--color-medium)" strokeWidth="1.5" />
          {/* A question mark, drawn. */}
          <path d="M11.25 11.5a2.75 2.75 0 1 1 3.9 2.5c-.8.4-1.15.95-1.15 1.9v.35M14 19v.5" fill="none" stroke="var(--color-medium)" strokeWidth="2" strokeLinecap="round" />
        </>
      )}
      {state === "read" && (
        <>
          <circle cx="14" cy="14" r="9.5" fill="none" stroke="var(--color-ink-3)" strokeWidth="1.5" />
          <rect x="9.5" y="12.75" width="9" height="2.5" fill="var(--color-ink-3)" />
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
          <path d={INITIAL[severity]} fill="none" stroke="var(--color-bg)" strokeWidth="2.25" />
        </>
      )}
      {/* A run since did not finish: a dashed ring around the older result. */}
      {well.later && (
        <circle cx="14" cy="14" r="13" fill="none" stroke="var(--color-ink-2)" strokeWidth="1.25" strokeDasharray="4 4" />
      )}
      {/* The code was copied since: a flag on the corner. */}
      {well.stale && <path d="M22 0l6 6-6 6-6-6z" fill="var(--color-bone)" stroke="var(--color-bg)" strokeWidth="1.5" />}
    </svg>
  );
}

const WELL = "a[data-well]";

/** Arrows walk the wells; up and down go to the neighbouring groups. */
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
  plate,
  about = plate,
  named = false,
}: {
  projectId: string;
  projectName: string;
  plate: PlateData;
  /** The whole project, when `plate` shows only a part of it: the sentence above the wells is about this. */
  about?: PlateData;
  /** Name every well, however many there are. */
  named?: boolean;
}) {
  if (!about.total) return <p className="text-sm text-ink-3">No Express routes were found, so there is nothing to test.</p>;
  const props = { projectId, projectName, plate };
  return (
    <div className="space-y-2">
      <p className="text-sm text-ink-2">{coverage(about)}</p>
      {about.total <= NAMED ? <NamedPlate {...props} /> : named ? <NamedPlate {...props} dense /> : <BarePlate {...props} />}
    </div>
  );
}

type Props = { projectId: string; projectName: string; plate: PlateData };

/**
 * A column per path group, each well with its method and path. A large plate
 * runs its groups on through the columns, so that no space is left under a short one.
 */
function NamedPlate({ projectId, projectName, plate, dense = false }: Props & { dense?: boolean }) {
  return (
    <div
      role="group"
      aria-label={`Plate of ${projectName}`}
      data-plate="named"
      onKeyDown={move}
      className={dense ? "columns-[17rem] gap-x-6" : "grid grid-cols-[repeat(auto-fill,minmax(14rem,1fr))] gap-x-4 gap-y-3"}
    >
      {plate.rows.map((row) => (
        <div key={row.segment} data-row className={cx("min-w-0", dense && "pb-2")}>
          <p className="break-after-avoid border-b border-line pb-0.5 font-mono text-xs text-ink-3">{row.segment}</p>
          <ul aria-label={row.segment} className="pt-1">
            {row.wells.map((well) => (
              <li key={well.endpoint.id} className="break-inside-avoid">
                <WellLink
                  projectId={projectId}
                  well={well}
                  className={cx("flex items-center gap-2 rounded-sm pr-1 hover:bg-raised", dense ? "min-h-6" : "min-h-8")}
                >
                  <WellGlyph well={well} {...(dense && { className: "size-5" })} />
                  <span className="dense min-w-0 font-mono text-xs [overflow-wrap:anywhere]">
                    <span className="text-ink-3">{well.endpoint.method}</span> <RoutePath path={well.endpoint.path} />
                  </span>
                </WellLink>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </div>
  );
}

/** A group this large would be a tall sliver in one column. */
const WIDE = 20;

/** Rows of wells in columns, with one readout for whatever is pointed at. */
function BarePlate({ projectId, projectName, plate }: Props) {
  const [read, setRead] = useState<Well | null>(null);
  // The row labels share one column, as wide as the longest segment.
  const label = `${Math.min(16, Math.max(...plate.rows.map((row) => row.segment.length)) + 1)}ch`;
  return (
    <>
      <div
        role="group"
        aria-label={`Plate of ${projectName}`}
        data-plate="bare"
        onKeyDown={move}
        onMouseLeave={() => setRead(null)}
        className="columns-[19rem] gap-x-8"
      >
        {plate.rows.map((row) => (
          <div
            key={row.segment}
            data-row
            className={cx("grid break-inside-avoid gap-x-3 py-0.5 font-mono text-xs", row.wells.length > WIDE && "[column-span:all]")}
            style={{ gridTemplateColumns: `${label} minmax(0,1fr)` }}
          >
            <span className="truncate pt-1.5 text-ink-2" title={row.segment}>
              {row.segment}
            </span>
            <ul aria-label={row.segment} className="flex flex-wrap gap-1">
              {row.wells.map((well) => (
                <li key={well.endpoint.id}>
                  <WellLink projectId={projectId} well={well} onRead={setRead} className="grid size-7 place-items-center rounded-full hover:bg-raised">
                    <WellGlyph well={well} />
                  </WellLink>
                </li>
              ))}
            </ul>
          </div>
        ))}
      </div>
      <p aria-hidden className="min-h-5 truncate font-mono text-xs text-ink-2">
        {read ? wellName(read) : <span className="font-sans text-ink-3">Point at a well to read it; select it to open the endpoint.</span>}
      </p>
    </>
  );
}

function WellLink({
  projectId,
  well,
  onRead,
  className,
  children,
}: {
  projectId: string;
  well: Well;
  onRead?: (well: Well) => void;
  className: string;
  children: ReactNode;
}) {
  const props = {
    "data-well": true,
    "data-state": well.state,
    "aria-label": wellName(well),
    title: wellName(well),
    onFocus: () => onRead?.(well),
    onMouseEnter: () => onRead?.(well),
    className,
  };
  const running = well.state === "running" && well.latest;
  return running ? (
    <Link {...props} to="/runs/$sessionId" params={{ sessionId: running.id }}>
      {children}
    </Link>
  ) : (
    <Link {...props} to="/projects/$projectId/endpoint" params={{ projectId }} search={{ id: well.endpoint.id }}>
      {children}
    </Link>
  );
}

const blank = { later: null, stale: false, severity: null } as const;
const found = (severity: Severity): Mark => ({ ...blank, state: "found", severity });
const state = (name: WellState): Mark => ({ ...blank, state: name });

const KEY: { label: string; mark: Mark; shown: (well: Well) => boolean }[] = [
  { label: "Never tested", mark: state("untested"), shown: (w) => w.state === "untested" },
  ...(["critical", "high", "medium", "low", "info"] as const).map((severity) => ({
    label: `Worst finding ${SEVERITY_LABEL[severity].toLowerCase()}`,
    mark: found(severity),
    shown: (w: Well) => w.state === "found" && w.severity === severity,
  })),
  { label: "Tested, nothing found", mark: state("clear"), shown: (w) => w.state === "clear" },
  { label: "Inconclusive or not recorded", mark: state("unproven"), shown: (w) => w.state === "unproven" },
  { label: "Source read, never run", mark: state("read"), shown: (w) => w.state === "read" },
  { label: "No run completed", mark: state("unfinished"), shown: (w) => w.state === "unfinished" },
  { label: "Running", mark: state("running"), shown: (w) => w.state === "running" },
  { label: "A later run did not finish", mark: { ...state("clear"), later: "failed" }, shown: (w) => w.later !== null },
  { label: "Code copied since the test", mark: { ...state("clear"), stale: true }, shown: (w) => w.stale },
];

/** Explains only what the wells on screen actually show. */
export function PlateLegend({ plates }: { plates: PlateData[] }) {
  const wells = plates.flatMap((p) => p.rows.flatMap((r) => r.wells));
  const present = KEY.filter((entry) => wells.some(entry.shown));
  if (!present.length) return null;
  return (
    <ul aria-label="Key to the plate" className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-ink-3">
      {present.map(({ label, mark }) => (
        <li key={label} className="flex items-center gap-1.5">
          <WellGlyph well={mark} className="size-4" />
          {label}
        </li>
      ))}
    </ul>
  );
}
