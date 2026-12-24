// Hook of the team's sessions (PostToolUse and Stop): asks for a fresh handoff in time, and at the limit does not let
// the session stop before it has handed over. It never blocks a tool.
import { existsSync, statSync } from "node:fs";
import { context, handoff, minutes, read, readyFile, waitFile, write, STATE } from "./lib.mjs";
import { join } from "node:path";

let text = "";
for await (const part of process.stdin) text += part;
const input = JSON.parse(text), role = process.env.PC_ROLE, event = input.hook_event_name;
const warn = Number(process.env.PC_WARN), rotate = Number(process.env.PC_ROTATE);
const saidFile = join(STATE, `said-${input.session_id}.json`), said = read(saidFile, { level: 0, blocks: 0, stale: 0 });
const percent = context(input.session_id, role)?.percent ?? 0;
const team = `node "${join(import.meta.dirname, "team.mjs").replaceAll("\\", "/")}"`;
const done = read(readyFile(role))?.session === input.session_id;
const age = () => { try { return minutes(statSync(handoff(role)).mtime); } catch { return Infinity; } };

const over = `Your context is ${percent}% full; the limit for this team is ${rotate}%. Hand over now: finish or safely pause what you are doing, `
  + `commit what is complete (explicit paths), bring ${handoff(role)} up to date in all sections A to G with the exact next action, `
  + `then run: ${team} ready ${role}. It checks the handoff and the watcher starts your successor. Start nothing new.`;
let say = null, block = null;
if (!done && percent >= rotate) {
  if (event === "Stop") { if (said.blocks < 3) { said.blocks++; block = over; } }
  else if (said.level < 2) { said.level = 2; say = over; }
} else if (!done && percent >= warn && said.level < 1 && event !== "Stop") {
  said.level = 1;
  say = `Your context is ${percent}% full. At ${rotate}% you hand over to a fresh session. Take no new large task, bring the current one to a clean commit, and update ${handoff(role)}.`;
} else if (event !== "Stop" && age() > 45 && minutes(said.stale) > 30) {
  said.stale = Date.now();
  say = `${handoff(role)} was last updated more than 45 minutes ago. Bring sections B to F up to date at the next sensible point.`;
}
// The lead would sleep for good if nothing were left to wake it.
if (!block && event === "Stop" && role === "lead" && !done && !input.stop_hook_active && !existsSync(join(import.meta.dirname, "STOP")) && !(minutes(read(waitFile)?.at ?? 0) < 2))
  block = `Nothing would wake you when a worker needs you. Start this in the background (run_in_background) and then end your turn: ${team} wait`;
if (say || block) write(saidFile, said);
if (block) console.log(JSON.stringify({ decision: "block", reason: block }));
else if (say) console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: event, additionalContext: say } }));
