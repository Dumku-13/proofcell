// Shared by the recorder, the hook and the team tool. State lives in .proofcell/team (not committed).
import { execFileSync } from "node:child_process";
import { closeSync, existsSync, fstatSync, mkdirSync, openSync, readFileSync, readSync, readdirSync, renameSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

export const ROOT = resolve(import.meta.dirname, "../..");
export const STATE = join(ROOT, ".proofcell/team");
export const HANDOFFS = join(ROOT, "overnight/handoffs");
mkdirSync(STATE, { recursive: true });

/** Who works where. `window` is the auto-compact window of the model, against which Claude Code counts the percentage; only
 * a fallback for a session that does not report its own figure. */
export const ROLES = {
  lead: { tree: ".", model: "opus", effort: "high", window: 500_000 },
  // Set to Opus by the user in the engine tab on 2026-12-24.
  engine: { tree: ".claude/worktrees/engine-ac21cc", model: "opus", effort: "high", window: 500_000 },
  scanners: { tree: ".claude/worktrees/scanners", model: "sonnet", effort: "high", window: 400_000 },
  ui: { tree: ".claude/worktrees/ui-51aae2", model: "sonnet", effort: "high", window: 400_000 },
  // Only for testing the rollover itself, with thresholds it reaches at once.
  probe: { tree: ".claude/worktrees/tester", model: "haiku", effort: "low", window: 1_000_000, warn: 1, rotate: 2 },
};
export const WARN = 50, ROTATE = 55;

export const read = (file, fallback = null) => { try { return JSON.parse(readFileSync(file, "utf8")); } catch { return fallback; } };
/** Readers never see half a file. */
export const write = (file, value) => { const part = `${file}.${process.pid}.part`; writeFileSync(part, JSON.stringify(value, null, 1)); renameSync(part, file); };
export const teamFile = join(STATE, "team.json");
export const contextFile = (session) => join(STATE, `context-${session}.json`);
export const waitFile = join(STATE, "waiting.json");
export const readyFile = (role) => join(STATE, `ready-${role}.json`);
export const handoff = (role) => join(HANDOFFS, `${role}.md`);
export const tree = (role) => resolve(ROOT, ROLES[role].tree);
export const git = (role, ...args) => execFileSync("git", ["-C", tree(role), ...args], { encoding: "utf8" }).trimEnd();
export const minutes = (time) => (Date.now() - new Date(time).getTime()) / 60_000;

/** The transcript of a session, wherever Claude Code filed it. */
export function transcript(session) {
  const projects = join(homedir(), ".claude/projects");
  for (const dir of readdirSync(projects)) { const file = join(projects, dir, `${session}.jsonl`); if (existsSync(file)) return file; }
  return null;
}

/** Input tokens of the last answer: the same figure the status line reports. */
function fromTranscript(session) {
  const file = transcript(session);
  if (!file) return null;
  const handle = openSync(file, "r");
  try {
    const { size } = fstatSync(handle), length = Math.min(size, 3_000_000), buffer = Buffer.alloc(length);
    readSync(handle, buffer, 0, length, size - length);
    for (const line of buffer.toString("utf8").split("\n").reverse()) {
      let entry; try { entry = JSON.parse(line); } catch { continue; }
      const usage = entry.message?.usage;
      if (entry.type !== "assistant" || entry.isSidechain || !usage || entry.message.model === "<synthetic>") continue;
      return { tokens: usage.input_tokens + (usage.cache_read_input_tokens ?? 0) + (usage.cache_creation_input_tokens ?? 0), model: entry.message.model, at: entry.timestamp };
    }
  } finally { closeSync(handle); }
  return null;
}

/** Context use of a session: measured by its own status line, else worked out from its transcript and said to be so. */
export function context(session, role) {
  const own = read(contextFile(session));
  if (own?.percent != null) return { ...own, measured: true };
  const seen = fromTranscript(session);
  if (!seen) return null;
  const window = ROLES[role]?.window ?? 400_000;
  return { ...seen, window, percent: Math.round((seen.tokens / window) * 100), measured: false };
}

/** The sessions Claude Code knows of, by full id. */
export function sessions() {
  const out = execFileSync(join(homedir(), ".local/bin/claude.exe"), ["agents", "--json"], { encoding: "utf8", windowsHide: true, timeout: 30_000 });
  return new Map(JSON.parse(out).map((s) => [s.sessionId, s]));
}
