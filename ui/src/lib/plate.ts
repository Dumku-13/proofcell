/**
 * A project as a plate: one well per endpoint, in rows by first path segment,
 * each showing what the last completed run of that endpoint established. Built
 * from the endpoint and session lists only.
 *
 * Nothing here may read as better than it is: an endpoint that was never tested,
 * one whose run failed, one whose checks mostly could not tell and one that was
 * only read from source each have a state of their own, none of which is "nothing
 * found".
 */
import type { Endpoint, Session, Severity, SeverityCounts } from "../api/types";
import { segmentOf } from "./endpoint";
import { isFinal, plural, SUITES } from "./format";
import { SEVERITIES, SEVERITY_LABEL, total } from "./severity";
import { doubtOf, onlyRead } from "./verdict";

export type WellState =
  /** No run at all. */
  | "untested"
  /** The last completed run has findings. */
  | "found"
  /** The last completed run sent requests, found nothing and could tell. */
  | "clear"
  /** It found nothing, but that says little: see `doubtOf`. */
  | "unproven"
  /** The last completed run only read the source; no request was sent. */
  | "read"
  /** Runs exist, but none completed. */
  | "unfinished"
  /** A run is going on. */
  | "running";

export type Well = {
  endpoint: Endpoint;
  state: WellState;
  /** The worst severity of the last completed run. */
  severity: Severity | null;
  /** The last completed run, if any. Its result is what the well shows. */
  completed: Session | null;
  /** The newest run of any status. */
  latest: Session | null;
  /** A run newer than the one shown failed or was cancelled. */
  later: "failed" | "cancelled" | null;
  /** The shown run tested an earlier copy of the code. */
  stale: boolean;
};

export type PlateRow = { segment: string; wells: Well[] };

export type Plate = {
  rows: PlateRow[];
  total: number;
  /** Endpoints in each state; the parts add up to `total`. */
  states: Record<WellState, number>;
};

export function worst(counts: SeverityCounts): Severity | null {
  return SEVERITIES.find((s) => counts[s] > 0) ?? null;
}

function wellOf(endpoint: Endpoint, runs: Session[], copiedAt: number): Well {
  // Newest first, whatever order they came in.
  const ordered = [...runs].sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at));
  const latest = ordered[0] ?? null;
  const completed = ordered.find((s) => s.status === "completed") ?? null;
  const running = ordered.some((s) => !isFinal(s.status));
  const severity = completed ? worst(completed.counts) : null;
  const later =
    latest && completed && latest !== completed && (latest.status === "failed" || latest.status === "cancelled")
      ? latest.status
      : null;
  // A note such as "no security headers" must not hide that the checks could not tell.
  const onlyNotes = severity === "info" && !!completed && !onlyRead(completed.suites) && !!doubtOf(completed);
  const state: WellState = running
    ? "running"
    : completed
      ? severity && !onlyNotes
        ? "found"
        : onlyRead(completed.suites)
          ? "read"
          : doubtOf(completed)
            ? "unproven"
            : "clear"
      : latest
        ? "unfinished"
        : "untested";
  return {
    endpoint,
    state,
    severity: running ? null : severity,
    completed,
    latest,
    later: running ? null : later,
    stale: !running && !!completed && Date.parse(completed.created_at) < copiedAt,
  };
}

/** `copiedAt` is `Project.copied_at`; runs before it tested older code. Unknown marks nothing. */
export function buildPlate(endpoints: Endpoint[], sessions: Session[], copiedAt?: string | null): Plate {
  const runs = new Map<string, Session[]>();
  for (const session of sessions) {
    const list = runs.get(session.endpoint_id);
    if (list) list.push(session);
    else runs.set(session.endpoint_id, [session]);
  }
  const copied = copiedAt ? Date.parse(copiedAt) : 0;
  const rows = new Map<string, Well[]>();
  const states: Plate["states"] = { untested: 0, found: 0, clear: 0, unproven: 0, read: 0, unfinished: 0, running: 0 };
  for (const endpoint of endpoints) {
    const well = wellOf(endpoint, runs.get(endpoint.id) ?? [], copied);
    states[well.state] += 1;
    const segment = segmentOf(endpoint.path);
    const row = rows.get(segment);
    if (row) row.push(well);
    else rows.set(segment, [well]);
  }
  return {
    total: endpoints.length,
    states,
    rows: [...rows]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([segment, wells]) => ({
        segment,
        wells: wells.sort(
          (a, b) => a.endpoint.path.localeCompare(b.endpoint.path) || a.endpoint.method.localeCompare(b.endpoint.method),
        ),
      })),
  };
}

const suites = (session: Session) => `${session.suites.length} of ${SUITES.length} suites`;

/** What a well says in words: its accessible name and the plate's readout. */
export function wellName(well: Well): string {
  const { completed, severity } = well;
  let text: string;
  switch (well.state) {
    case "untested":
      text = "never tested";
      break;
    case "running":
      text = "being tested now";
      break;
    case "unfinished":
      text = `no run has completed, the last one ${well.latest?.status === "cancelled" ? "was cancelled" : "failed"}`;
      break;
    case "found":
      text = `${severity} finding, ${plural(completed ? total(completed.counts) : 0, "finding")} in the last completed run`;
      break;
    case "read":
      text = "nothing found in the source, no request was sent";
      break;
    case "clear":
      text = `nothing found in the last completed run, ${completed ? suites(completed) : ""}`;
      break;
    case "unproven":
      text =
        completed && doubtOf(completed) === "Mostly inconclusive"
          ? `mostly inconclusive in the last completed run, not a clean result, ${suites(completed)}`
          : "how the checks of the last completed run ended is not recorded";
      break;
  }
  if (well.later) text += `; a later run ${well.later === "failed" ? "failed" : "was cancelled"}`;
  if (well.stale) text += "; the code was copied again since";
  return `${well.endpoint.id}: ${text}`;
}

/** The last result in a few words, for a list that already names the endpoint. */
export function wellResult(well: Well): string {
  switch (well.state) {
    case "untested":
      return "Never tested";
    case "running":
      return "Running now";
    case "unfinished":
      return well.latest?.status === "cancelled" ? "Run cancelled" : "Run failed";
    case "read":
      return "Source read, never run";
    case "clear":
      return "Nothing found";
    case "unproven":
      return (well.completed && doubtOf(well.completed)) ?? "Mostly inconclusive";
    case "found": {
      const counts = well.completed?.counts;
      return counts && well.severity ? `${SEVERITY_LABEL[well.severity]}, ${plural(total(counts), "finding")}` : "Findings";
    }
  }
}

/** The plate in one sentence, naming first what has not been looked at. */
export function coverage(plate: Plate): string {
  const { states, total: all } = plate;
  if (!all) return "No endpoints";
  const tested = states.found + states.clear;
  const parts = [`${tested} of ${plural(all, "endpoint")} tested`];
  if (states.untested) parts.push(`${states.untested} never tested`);
  if (states.unproven) parts.push(`${states.unproven} inconclusive or not recorded`);
  if (states.read) parts.push(`${states.read} only read from source`);
  if (states.unfinished) parts.push(`${states.unfinished} with no completed run`);
  if (states.running) parts.push(`${states.running} running now`);
  return parts.join(", ");
}
