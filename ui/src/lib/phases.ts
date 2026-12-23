import type { SessionStatus } from "../api/types";

export const PHASES = ["queued", "analyzing", "building", "running", "testing", "cleaning"] as const;

export type PhaseState = "done" | "active" | "pending" | "stopped";
export type Phase = { id: (typeof PHASES)[number]; state: PhaseState; ms: number | null };

/**
 * Where a run is, and how long each step took, from its status changes. `now`
 * times the step still in progress. `left` says the clean-up failed, and whether
 * that was the only thing to go wrong.
 */
export function phases(history: { status: SessionStatus; ts: string }[], now: number, left?: { onlyCleanup: boolean }): Phase[] {
  const at = new Map<SessionStatus, number>();
  // A step ends where the next status begins. Order decides, not time: two
  // changes can fall within the same millisecond.
  const end = new Map<SessionStatus, number>();
  history.forEach((entry, i) => {
    if (at.has(entry.status)) return;
    at.set(entry.status, Date.parse(entry.ts));
    const next = history[i + 1];
    if (next) end.set(entry.status, Date.parse(next.ts));
  });
  const last = history[history.length - 1]?.status;
  const ended = last === "completed" || last === "failed" || last === "cancelled";
  // The furthest step reached before the run ended.
  let reached = -1;
  PHASES.forEach((id, i) => {
    if (at.has(id)) reached = i;
  });
  // `cleaning` runs after a failure too; the step that broke is the one before it.
  const broken = last === "failed" || last === "cancelled" ? PHASES.reduce((b, id, i) => (id !== "cleaning" && at.has(id) ? i : b), -1) : -1;

  return PHASES.map((id, i): Phase => {
    const start = at.get(id);
    const next = end.get(id);
    const ms = start === undefined ? null : next !== undefined ? next - start : ended ? null : Math.max(0, now - start);
    let state: PhaseState;
    if (last === "completed") state = "done";
    else if (ended) {
      // Steps after the one that broke never ran, except the cleanup.
      state = i === broken ? "stopped" : i < broken || (id === "cleaning" && at.has(id)) ? "done" : "pending";
    } else state = i < reached ? "done" : i === reached ? "active" : "pending";
    if (left && ended) {
      // Removing the sandbox is what failed; the step before it was not at fault if nothing else was.
      if (id === "cleaning") state = "stopped";
      else if (left.onlyCleanup && at.has(id)) state = "done";
    }
    return { id, state, ms };
  });
}
