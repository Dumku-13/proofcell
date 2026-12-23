/**
 * Text that came out of a tested application. It is only ever rendered as text,
 * and characters that could reorder or hide what the reader sees are spelled out.
 */

// C0/C1 controls except tab and newline, plus zero-width and bidirectional controls.
// eslint-disable-next-line no-control-regex
const HIDDEN = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2060-\u2069\ufeff]/g;

export function reveal(text: string): string {
  return text.replace(HIDDEN, (char) =>
    char === "\r" ? "\\r" : char === "\u001b" ? "\\e" : `\\u${char.charCodeAt(0).toString(16).padStart(4, "0")}`,
  );
}

export type Span = { text: string; code: boolean };

/** Balanced single backticks become code spans. Everything else stays as written. */
export function inlineCode(text: string): Span[] {
  const spans: Span[] = [];
  let at = 0;
  for (const match of text.matchAll(/(?<!`)`([^`\n]+)`(?!`)/g)) {
    if (match.index > at) spans.push({ text: text.slice(at, match.index), code: false });
    spans.push({ text: match[1] ?? "", code: true });
    at = match.index + match[0].length;
  }
  if (at < text.length) spans.push({ text: text.slice(at), code: false });
  return spans;
}

// Lines of a stack trace that say where, not what.
const NOISE = /^(at\s|\^+$|~+$|throw\b|node:|file:\/\/|\/\S+:\d+|Node\.js v|[{}[\]()]+,?$)/;

/** A stack trace in one line: what happened, and the error itself. */
export function errorHeadline(text: string, max = 200): string {
  const lines = text.split("\n").map((l) => l.trim()).filter(Boolean);
  const telling = lines.filter((l) => !NOISE.test(l));
  const [first = lines[0] ?? "", second] = telling;
  const cause = telling.slice(1).find((l) => /^(\w*Error\b|error:)/.test(l));
  // A first line that ends in a colon only announces what follows.
  const rest = cause ?? (first.endsWith(":") ? second : undefined);
  const headline = rest ? `${first} ${rest}` : first;
  return headline.length > max ? `${headline.slice(0, max)}...` : headline;
}

export function clip(text: string, max: number): { text: string; clipped: boolean } {
  return text.length > max ? { text: text.slice(0, max), clipped: true } : { text, clipped: false };
}

/** Strips terminal colour codes from log lines before showing them. */
// eslint-disable-next-line no-control-regex
export const stripAnsi = (line: string) => line.replace(/\u001b\[[0-9;?]*[A-Za-z]/g, "");
