/**
 * The checks of a run drawn as lanes, one mark per request. The answer is shown
 * by the mark's height as well as its colour.
 */
import type { ReactNode } from "react";
import { suiteLabel, plural } from "../lib/format";
import { ANSWER_LABEL, laneNote, laneSummary, marks, MAX_MARKS, untried, type Answer, type Lane, type SuiteLanes } from "../lib/lanes";
import { cx, OutcomeTag, Prose } from "./ui";

/** Position and height of a mark in a lane 16 units high. */
const SHAPE: Record<Answer, { y: number; h: number; fill: string }> = {
  ok: { y: 3, h: 10, fill: "var(--color-ink-2)" },
  turned: { y: 8, h: 5, fill: "var(--color-edge)" },
  error: { y: 0, h: 16, fill: "var(--color-high)" },
  none: { y: 13, h: 3, fill: "var(--color-danger)" },
  waiting: { y: 3, h: 10, fill: "var(--color-running)" },
};

function Track({ lane }: { lane: Lane }) {
  const drawn = marks(lane.answers);
  return (
    <svg
      role="img"
      aria-label={laneSummary(lane)}
      viewBox={`0 0 ${MAX_MARKS} 16`}
      preserveAspectRatio="none"
      className="block h-4 w-full"
    >
      {/* The lane itself, dashed where nothing was tried. */}
      <line
        x1="0"
        x2={MAX_MARKS}
        y1="15.5"
        y2="15.5"
        stroke="var(--color-line)"
        vectorEffect="non-scaling-stroke"
        {...(untried(lane) ? { strokeDasharray: "3 4", stroke: "var(--color-edge)" } : {})}
      />
      {drawn.marks.map((answer, i) => (
        <rect key={i} data-answer={answer} x={i} width="0.68" y={SHAPE[answer].y} height={SHAPE[answer].h} fill={SHAPE[answer].fill} />
      ))}
    </svg>
  );
}

function Key({ each }: { each: number }) {
  return (
    <p className="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-1.5 text-xs text-ink-3">
      {(["ok", "turned", "error", "none"] as const).map((answer) => (
        <span key={answer} className="flex items-center gap-1.5">
          <svg aria-hidden viewBox="0 0 4 16" className="h-4 w-1">
            <rect x="0" width="4" y={SHAPE[answer].y} height={SHAPE[answer].h} fill={SHAPE[answer].fill} />
          </svg>
          {ANSWER_LABEL[answer]}
        </span>
      ))}
      <span>
        {each > 1
          ? `In long lanes one mark stands for up to ${plural(each, "request")}, showing the most notable answer.`
          : "One mark per request, in the order sent."}
      </span>
    </p>
  );
}

const GRID = "grid grid-cols-[minmax(0,1fr)_auto] items-start gap-x-3 px-4 py-1.5 sm:grid-cols-[minmax(11rem,17rem)_minmax(0,1fr)_7.5rem]";

export function Lanes({
  groups,
  running,
  onPick,
  picked,
  completed,
}: {
  groups: SuiteLanes[];
  /** The run went to its end, so nothing in it is still to come. */
  completed?: boolean;
  /** The rule whose requests are being sent now. */
  running?: string | undefined;
  /** Lane names become buttons that show the lane's requests. */
  onPick?: ((rule: string) => void) | undefined;
  picked?: string | undefined;
}) {
  const longest = Math.max(0, ...groups.flatMap((g) => g.lanes.map((l) => l.answers.length)));
  return (
    <div className="dense">
      <Key each={Math.max(1, Math.ceil(longest / MAX_MARKS))} />
      {groups.map((group) => (
        <section key={group.suite} aria-label={suiteLabel(group.suite)}>
          <h3 className="border-y border-line bg-surface px-4 py-0.5 text-xs text-ink-2">{suiteLabel(group.suite)}</h3>
          <ul className="divide-y divide-line/60">
            {group.lanes.map((lane) => (
              <LaneRow key={lane.rule} lane={lane} running={lane.rule === running} completed={completed ?? false} onPick={onPick} picked={lane.rule === picked} />
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}

function LaneRow({
  lane,
  running,
  completed,
  onPick,
  picked,
}: {
  lane: Lane;
  running: boolean;
  completed: boolean;
  onPick: ((rule: string) => void) | undefined;
  picked: boolean;
}) {
  const note = laneNote(lane);
  const name: ReactNode = (
    <>
      <span className="block text-sm leading-5 [overflow-wrap:anywhere]">
        <Prose text={lane.title} />
      </span>
      {!lane.baseline && lane.title !== lane.rule && (
        <span className="block font-mono text-xs text-ink-3 [overflow-wrap:anywhere]">{lane.rule}</span>
      )}
    </>
  );
  return (
    <li data-rule={lane.rule} data-outcome={lane.outcome ?? "none"} className={cx(GRID, picked && "bg-raised")}>
      <div className="min-w-0">
        {onPick && lane.answers.length > 0 ? (
          <button
            type="button"
            aria-pressed={picked}
            onClick={() => onPick(lane.rule)}
            className="block min-h-6 w-full cursor-pointer text-left hover:underline hover:underline-offset-2"
          >
            {name}
            <span className="sr-only">, show its requests</span>
          </button>
        ) : (
          name
        )}
      </div>
      <div className="min-w-0 max-sm:order-3 max-sm:col-span-2">
        <div className="pt-0.5">
          <Track lane={lane} />
        </div>
        {note && (
          <p className="mt-0.5 text-xs text-ink-2 [overflow-wrap:anywhere]">
            <Prose text={note} />
          </p>
        )}
      </div>
      <div className="justify-self-end">
        {lane.outcome ? (
          <OutcomeTag outcome={lane.outcome} />
        ) : running ? (
          <span className="flex items-center gap-1.5 text-xs font-semibold text-running">
            <span aria-hidden className="running-dot size-2 rounded-full bg-running" />
            Running
          </span>
        ) : (
          <span className="text-xs text-ink-3">{completed ? "No verdict of its own" : "Not finished"}</span>
        )}
      </div>
    </li>
  );
}
