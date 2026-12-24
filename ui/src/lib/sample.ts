/** The request that works: what the form holds, and how it becomes a `Sample`. */
import type { Endpoint, HttpRequest, Sample, SessionEvent } from "../api/types";

/** `added` marks a row the user put there, whose name can be typed. */
export type Row = { name: string; value: string; examples: string[]; added?: boolean };
export type SampleForm = { params: Row[]; query: Row[]; headers: Row[]; body: string; takesBody: boolean };

/** What Proofcell sent first, and what the app said to it. */
export type Refused = { request: HttpRequest; status: number | null };

/**
 * The ordinary request of a run: the first one it sent. Later baseline requests try other
 * values or identities.
 */
export function refusedRequest(events: SessionEvent[]): Refused | null {
  const sent = events.find((e) => e.kind === "request" && (e.data as { rule_id?: string }).rule_id === "baseline");
  if (!sent) return null;
  const { n, request } = sent.data as { n: number; request: HttpRequest };
  const answer = events.find((e) => e.kind === "response" && (e.data as { n: number }).n === n);
  const response = (answer?.data as { response?: { status: number } | null } | undefined)?.response;
  return { request, status: response?.status ?? null };
}

const pathNames = (template: string) =>
  template.split("/").map((segment) => /^:(\w+)/.exec(segment)?.[1] ?? null);

function decoded(text: string): string {
  try {
    return decodeURIComponent(text);
  } catch {
    // A probe can send a broken escape; it is shown as it was.
    return text;
  }
}

/** A sent request taken apart into the places a sample names. */
function readRequest(template: string, request: HttpRequest) {
  const [path = "", ...rest] = request.path.split("?");
  const segments = path.split("/");
  const params: Record<string, string> = {};
  pathNames(template).forEach((name, i) => {
    const segment = segments[i];
    if (name && segment) params[name] = decoded(segment);
  });
  const query = Object.fromEntries(new URLSearchParams(rest.join("?")));
  const headers = Object.fromEntries(Object.entries(request.headers).map(([k, v]) => [k.toLowerCase(), v]));
  let body: unknown;
  try {
    body = request.body ? (JSON.parse(request.body) as unknown) : undefined;
  } catch {
    // Multipart or another format: nothing to fill the form with.
  }
  return { params, query, headers, body };
}

/**
 * Field by field: what is saved, else what was sent and refused, else empty.
 * `blocked` names headers that carry a sign-in; a sample is no place for them.
 */
export function formFor(endpoint: Endpoint, saved: Sample | null, refused: HttpRequest | null, blocked: string[]): SampleForm {
  const sent = refused ? readRequest(endpoint.path, refused) : null;
  const barred = new Set(["authorization", "cookie", ...blocked.map((h) => h.toLowerCase())]);
  const examples = (name: string, location: string) =>
    endpoint.params.find((p) => p.name === name && p.location === location)?.examples ?? [];
  const inputs = (location: string) => endpoint.params.filter((p) => p.location === location).map((p) => p.name);
  const unique = (names: string[]) => [...new Set(names)];
  const body: unknown = saved?.body ?? sent?.body;
  return {
    params: unique(pathNames(endpoint.path).filter((n) => n !== null)).map((name) => ({
      name,
      value: saved?.params[name] ?? sent?.params[name] ?? "",
      examples: examples(name, "path"),
    })),
    query: unique([...inputs("query"), ...Object.keys(saved?.query ?? {})]).map((name) => ({
      name,
      value: saved?.query[name] ?? sent?.query[name] ?? "",
      examples: examples(name, "query"),
    })),
    headers: unique([
      ...inputs("header").filter((n) => !barred.has(n.toLowerCase())),
      // Whatever is saved stays visible, or saving would drop it unseen.
      ...Object.keys(saved?.headers ?? {}),
    ]).map((name) => ({
      name,
      value: saved?.headers[name] ?? sent?.headers[name.toLowerCase()] ?? "",
      examples: examples(name, "header"),
    })),
    body: body === undefined || body === null ? "" : JSON.stringify(body, null, 2),
    takesBody:
      ["POST", "PUT", "PATCH"].includes(endpoint.method.toUpperCase()) ||
      endpoint.params.some((p) => p.location === "body" || p.location === "file") ||
      (saved?.body ?? null) !== null,
  };
}

/** Empty fields are left out, so that Proofcell picks a value for them. */
export function toSample(form: SampleForm): { sample: Sample; empty: boolean } | { error: string } {
  const filled = (rows: Row[]) =>
    Object.fromEntries(rows.filter((r) => r.name.trim() && r.value !== "").map((r) => [r.name.trim(), r.value]));
  let body: unknown = null;
  if (form.takesBody && form.body.trim()) {
    try {
      body = JSON.parse(form.body);
    } catch (error) {
      return { error: `The body is not valid JSON. ${error instanceof Error ? error.message : ""}`.trim() };
    }
  }
  const sample: Sample = { params: filled(form.params), query: filled(form.query), headers: filled(form.headers), body };
  const empty = body === null && [sample.params, sample.query, sample.headers].every((part) => !Object.keys(part).length);
  return { sample, empty };
}
