import type { Evidence, HttpRequest } from "../api/types";

export type Segment = { text: string; hit: boolean };

const MIN = 4;

/**
 * Strings worth marking in a response: whatever the server named as proof, and
 * otherwise the values the test sent that came back unchanged.
 */
export function proofNeedles(evidence: Evidence): string[] {
  const named = (evidence as Evidence & { highlights?: unknown }).highlights;
  if (Array.isArray(named)) {
    const strings = named.filter((n): n is string => typeof n === "string" && n !== "");
    if (strings.length) return unique(strings);
  }
  return evidence.request ? unique(sentValues(evidence.request).filter((v) => v.length >= MIN)) : [];
}

function sentValues(request: HttpRequest): string[] {
  const values: string[] = [];
  const [path = "", query = ""] = request.path.split("?", 2);
  for (const [, value] of new URLSearchParams(query)) values.push(value);
  for (const segment of path.split("/")) {
    const decoded = safeDecode(segment);
    // Only encoded segments carry payloads; plain ones are route names.
    if (decoded !== segment) values.push(decoded);
  }
  if (request.body) {
    try {
      collect(JSON.parse(request.body), values);
    } catch {
      for (const [, value] of new URLSearchParams(request.body)) values.push(value);
    }
  }
  return values;
}

function collect(value: unknown, into: string[]): void {
  if (typeof value === "string") into.push(value);
  else if (value && typeof value === "object") for (const child of Object.values(value)) collect(child, into);
}

const safeDecode = (text: string) => {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
};

const unique = (values: string[]) => [...new Set(values)];

/** Splits `text` so that every occurrence of any needle is its own marked segment. */
export function segments(text: string, needles: string[]): Segment[] {
  const ranges: [number, number][] = [];
  for (const needle of needles) {
    if (!needle) continue;
    let from = text.indexOf(needle);
    while (from !== -1 && ranges.length < 500) {
      ranges.push([from, from + needle.length]);
      from = text.indexOf(needle, from + needle.length);
    }
  }
  if (!ranges.length) return text ? [{ text, hit: false }] : [];
  ranges.sort((a, b) => a[0] - b[0]);
  const merged: [number, number][] = [];
  for (const [start, end] of ranges) {
    const last = merged[merged.length - 1];
    if (last && start <= last[1]) last[1] = Math.max(last[1], end);
    else merged.push([start, end]);
  }
  const out: Segment[] = [];
  let at = 0;
  for (const [start, end] of merged) {
    if (start > at) out.push({ text: text.slice(at, start), hit: false });
    out.push({ text: text.slice(start, end), hit: true });
    at = end;
  }
  if (at < text.length) out.push({ text: text.slice(at), hit: false });
  return out;
}
