import type { SessionStatus, Suite, ParamLocation } from "../api/types";

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "-";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 100 ? value.toFixed(0) : value.toFixed(1)} ${units[unit] ?? "TiB"}`;
}

export function formatDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "-";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const seconds = ms / 1000;
  if (seconds < 60) return `${seconds.toFixed(seconds < 10 ? 1 : 0)} s`;
  const minutes = Math.floor(seconds / 60);
  return `${minutes} m ${String(Math.round(seconds % 60)).padStart(2, "0")} s`;
}

const pad = (n: number) => String(n).padStart(2, "0");

export function formatTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "-";
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function formatDateTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "-";
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function formatAgo(iso: string, now: number = Date.now()): string {
  const then = new Date(iso).getTime();
  if (Number.isNaN(then)) return "-";
  const seconds = Math.max(0, Math.round((now - then) / 1000));
  if (seconds < 45) return "just now";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.round(hours / 24);
  if (days < 30) return `${days} d ago`;
  return formatDateTime(iso).slice(0, 10);
}

export const plural = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

export const SUITES: { id: Suite; label: string; does: string }[] = [
  { id: "injection", label: "Injection", does: "SQL, NoSQL, command, path, template, script, redirect, header and request forgery payloads." },
  { id: "validation", label: "Input validation", does: "Left-out fields, broken and oversized bodies, prototype pollution and stack traces in errors." },
  { id: "authentication", label: "Authentication", does: "Requests with no credentials, and with made-up, empty or altered ones." },
  { id: "authorization", label: "Authorization", does: "Anonymous, user, another user and admin against the same resources." },
  { id: "canary", label: "Secret canaries", does: "Plants fake secrets and watches for them in responses, logs and callbacks." },
  { id: "static", label: "Source analysis", does: "Follows input to dangerous calls in the files this endpoint uses." },
];

export const suiteLabel = (suite: Suite) => SUITES.find((s) => s.id === suite)?.label ?? suite;

export const STATUS_LABEL: Record<SessionStatus, string> = {
  queued: "Queued",
  analyzing: "Analyzing",
  building: "Building",
  running: "Starting app",
  testing: "Testing",
  cleaning: "Cleaning up",
  completed: "Completed",
  failed: "Failed",
  cancelled: "Cancelled",
};

export const isFinal = (status: SessionStatus) =>
  status === "completed" || status === "failed" || status === "cancelled";

/** Where an input comes from, in the user's words: "file" beside an input would read as a source file. */
export const paramPlace = (location: ParamLocation) => (location === "file" ? "upload" : location);
