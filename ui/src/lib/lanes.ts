/**
 * A run as lanes: one per check, holding one mark per request in the order sent,
 * classed by how the app answered. A check that sent nothing keeps its lane, so
 * what was not tried is visible as empty.
 */
import type { CheckOutcome, CheckResult, Suite } from "../api/types";
import type { Exchange } from "../live/reducer";
import { plural, SUITES } from "./format";

/** How the app answered one request. */
export type Answer = "ok" | "turned" | "error" | "none" | "waiting";

export const ANSWER_LABEL: Record<Answer, string> = {
  ok: "2xx",
  turned: "3xx or 4xx",
  error: "5xx",
  none: "no response",
  waiting: "waiting",
};

export function answerOf(exchange: Pick<Exchange, "response" | "error">): Answer {
  if (exchange.error) return "none";
  if (!exchange.response) return "waiting";
  const { status } = exchange.response;
  return status >= 500 ? "error" : status < 300 ? "ok" : "turned";
}

export type Lane = {
  rule: string;
  suite: Suite;
  title: string;
  /** `null` while the check is running, and for requests that belong to no check. */
  outcome: CheckOutcome | null;
  note: string | null;
  /** In the order they were sent. */
  answers: Answer[];
  /** What the check reports it sent; more than `answers` if the requests were not kept. */
  requests: number;
  /** Sample requests sent before any check, to learn how the app answers. */
  baseline: boolean;
};

export type SuiteLanes = { suite: Suite; lanes: Lane[] };

const BASELINE = "baseline";

export function buildLanes(exchanges: Exchange[], checks: CheckResult[]): SuiteLanes[] {
  const lanes = new Map<string, Lane>();
  const order: Lane[] = [];
  const lane = (rule: string, suite: Suite) => {
    let found = lanes.get(rule);
    if (!found) {
      const baseline = rule === BASELINE;
      found = {
        rule,
        suite,
        title: baseline ? "Sample request, before the checks" : rule,
        outcome: null,
        note: null,
        answers: [],
        requests: 0,
        baseline,
      };
      lanes.set(rule, found);
      order.push(found);
    }
    return found;
  };
  for (const exchange of [...exchanges].sort((a, b) => a.n - b.n)) {
    lane(exchange.rule_id, exchange.suite).answers.push(answerOf(exchange));
  }
  for (const check of checks) {
    const at = lane(check.rule_id, check.suite);
    Object.assign(at, { suite: check.suite, title: check.title, outcome: check.outcome, note: check.note, requests: check.requests });
  }
  // Suites in their usual order; inside one, lanes in the order they first appeared.
  return SUITES.map((suite) => ({ suite: suite.id, lanes: order.filter((l) => l.suite === suite.id) })).filter(
    (group) => group.lanes.length > 0,
  );
}

/** Marks drawn per lane at most. */
export const MAX_MARKS = 100;

/** What is most worth seeing when several requests share one mark. */
const NOTABLE: Answer[] = ["error", "none", "waiting", "ok", "turned"];

export function marks(answers: Answer[], max = MAX_MARKS): { marks: Answer[]; each: number } {
  const each = Math.max(1, Math.ceil(answers.length / max));
  if (each === 1) return { marks: answers, each };
  const out: Answer[] = [];
  for (let at = 0; at < answers.length; at += each) {
    const slice = answers.slice(at, at + each);
    out.push(NOTABLE.find((a) => slice.includes(a)) ?? "waiting");
  }
  return { marks: out, each };
}

/** A lane's requests in words, such as "12 requests: 10 2xx, 2 5xx". */
export function laneSummary(lane: Lane): string {
  if (!lane.answers.length) return lane.requests ? `${plural(lane.requests, "request")}, not recorded` : "No requests";
  const parts = (Object.keys(ANSWER_LABEL) as Answer[])
    .map((answer) => [lane.answers.filter((a) => a === answer).length, ANSWER_LABEL[answer]] as const)
    .filter(([n]) => n > 0)
    .map(([n, label]) => `${n.toLocaleString("en-US")} ${label}`);
  return `${plural(lane.answers.length, "request")}: ${parts.join(", ")}`;
}

/** Checks that judge what others sent, and on what. */
const JUDGED: Record<string, string> = {
  "canary.leak": "Judged from every response, log line and callback of the run.",
  "auth.missing": "Judged from the anonymous request.",
};

/** A check that reports nothing was tried: its lane is drawn as not tested. */
export const untried = (lane: Lane) =>
  !lane.answers.length && !lane.requests && (lane.outcome === "skipped" || lane.outcome === "inconclusive" || lane.outcome === null);

/** Why a lane is empty or how to read its outcome, in words. */
export function laneNote(lane: Lane): string | null {
  if (lane.note) return lane.note;
  if (lane.answers.length || lane.outcome === null) return null;
  // Sent, but not in what was kept: an empty lane must not read as "nothing was tried".
  if (lane.requests) return `${plural(lane.requests, "request")}, not recorded.`;
  if (lane.suite === "static") return "Reads the source and sends nothing.";
  if (lane.outcome === "passed" || lane.outcome === "failed") return JUDGED[lane.rule] ?? "Judged from requests other checks sent.";
  return null;
}
