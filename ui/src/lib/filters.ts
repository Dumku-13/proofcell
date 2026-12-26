import type { Endpoint, Finding, FindingSource, Severity, Session, SessionStatus } from "../api/types";
import { bySeverity, SEVERITIES } from "./severity";

const tokens = (query: string) => query.toLowerCase().split(/\s+/).filter(Boolean);

const matches = (haystack: (string | null | undefined)[], query: string) => {
  const text = haystack.filter(Boolean).join("\n").toLowerCase();
  return tokens(query).every((token) => text.includes(token));
};

/** Every word must appear in the method, path, file, handler, middleware or parameter names. */
export function filterEndpoints(endpoints: Endpoint[], query: string): Endpoint[] {
  if (!query.trim()) return endpoints;
  return endpoints.filter((e) =>
    matches([e.method, e.path, e.file, e.handler_file, e.handler, ...e.middlewares, ...e.params.map((p) => p.name)], query),
  );
}

/**
 * Which middleware to show when a row has room for one: the one the filter
 * asked for, so that a match is never among the hidden ones, else the first.
 */
export function shownMiddleware(middlewares: string[], query: string): number {
  const words = tokens(query);
  const match = middlewares.findIndex((name) => words.some((word) => name.toLowerCase().includes(word)));
  return Math.max(0, match);
}

/** The inputs with those the filter asked for first: a cut-off column must not hide them. */
export function matchedFirst<T extends { name: string }>(params: T[], query: string): T[] {
  const words = tokens(query);
  const hit = (p: T) => Number(words.some((word) => p.name.toLowerCase().includes(word)));
  return [...params].sort((a, b) => hit(b) - hit(a));
}

/**
 * The middlewares and inputs that are why a row is in a filtered list, where
 * method, path and file do not already show it: a narrow row has no room for
 * them otherwise, and would be there for no visible reason.
 */
export function unseenMatches(endpoint: Endpoint, query: string): string[] {
  const seen = [endpoint.method, endpoint.path, endpoint.handler_file ?? endpoint.file].join("\n").toLowerCase();
  const words = tokens(query).filter((word) => !seen.includes(word));
  const names = [...endpoint.middlewares, ...endpoint.params.map((p) => p.name)];
  return [...new Set(names.filter((name) => words.some((word) => name.toLowerCase().includes(word))))];
}

export type FindingFilter = {
  severity?: Severity[] | undefined;
  source?: FindingSource | undefined;
  project?: string | undefined;
  q?: string | undefined;
};

export function filterFindings(findings: Finding[], filter: FindingFilter): Finding[] {
  return findings
    .filter(
      (f) =>
        (!filter.severity?.length || filter.severity.includes(f.severity)) &&
        (!filter.source || f.source === filter.source) &&
        (!filter.project || f.project_id === filter.project) &&
        (!filter.q || matches([f.title, f.rule_id, f.cwe, f.file, f.endpoint_id, f.param], filter.q)),
    )
    .sort(bySeverity);
}

export type SessionFilter = {
  project?: string | undefined;
  status?: SessionStatus | undefined;
  q?: string | undefined;
};

export function filterSessions(sessions: Session[], filter: SessionFilter): Session[] {
  return sessions.filter(
    (s) =>
      (!filter.project || s.project_id === filter.project) &&
      (!filter.status || s.status === filter.status) &&
      (!filter.q || matches([s.endpoint_id, s.error], filter.q)),
  );
}

/* URL search parameters are typed by anyone. Keep only what is understood. */

export const str = (value: unknown): string | undefined =>
  typeof value === "string" && value !== "" ? value : typeof value === "number" ? String(value) : undefined;

export function oneOf<T extends string>(value: unknown, allowed: readonly T[]): T | undefined {
  return allowed.find((a) => a === value);
}

export function severityList(value: unknown): Severity[] | undefined {
  const parts = (Array.isArray(value) ? value : typeof value === "string" ? value.split(",") : []) as unknown[];
  const list = SEVERITIES.filter((s) => parts.includes(s));
  return list.length ? list : undefined;
}

/**
 * One row per problem, keeping the first of each. The server already does this; the
 * screen must not show a problem twice if a list ever holds two copies of it.
 */
export function onePerProblem(findings: Finding[]): Finding[] {
  const seen = new Set<string>();
  return findings.filter((f) => {
    const key = `${f.project_id}:${f.source === "static"}:${f.fingerprint}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}
