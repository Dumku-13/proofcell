// Status line of the team's sessions: records the exact context use and shows it.
import { contextFile, read, write } from "./lib.mjs";
let text = "";
for await (const part of process.stdin) text += part;
const s = JSON.parse(text), c = s.context_window ?? {};
const role = process.env.PC_ROLE ?? "?", limits = s.rate_limits ?? {};
const used = (w) => (w?.used_percentage == null ? null : { percent: Math.round(w.used_percentage), resets: w.resets_at });
const before = read(contextFile(s.session_id), {});
const now = {
  role, session: s.session_id, model: s.model?.id, at: new Date().toISOString(),
  tokens: c.total_input_tokens ?? before.tokens ?? null,
  // Claude Code counts the percentage against the auto-compact window, which is the one that matters here.
  percent: c.used_percentage == null ? (before.percent ?? null) : Math.round(c.used_percentage),
  window: c.context_window_size ?? null,
  fiveHour: used(limits.five_hour) ?? before.fiveHour ?? null, week: used(limits.seven_day) ?? before.week ?? null,
};
write(contextFile(s.session_id), now);
const warn = Number(process.env.PC_WARN), rotate = Number(process.env.PC_ROTATE);
const mark = now.percent >= rotate ? "  HAND OVER NOW" : now.percent >= warn ? "  finish up" : "";
console.log(`${role} | context ${now.percent ?? "?"}%${mark} | 5 h limit ${now.fiveHour?.percent ?? "?"}% | week ${now.week?.percent ?? "?"}%`);
