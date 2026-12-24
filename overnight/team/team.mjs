// The team of Claude Code sessions: who runs, how full each context is, and the handover to a fresh session.
//   node overnight/team/team.mjs status            one look
//   node overnight/team/team.mjs watch             live view; also carries out handovers (runs in its own tab)
//   node overnight/team/team.mjs start <role>      first session of a role
//   node overnight/team/team.mjs ready <role>      a session: my handoff is complete, replace me
//   node overnight/team/team.mjs ack <role> --code <code> --next "<first action>"    the successor: I took over
//   node overnight/team/team.mjs wait [seconds]    returns when a worker needs the lead
//                                    --hold <role,role>   these are idle on purpose; trouble and handovers still count
//                                    --off <role,role>    these are not running, on purpose
// Nothing is ever deleted. `claude stop` ends an old session only after its successor has taken over; its
// conversation is kept. A file named STOP in this folder keeps every start and handover from happening.
import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, readFileSync, rmSync, statSync, writeFileSync, appendFileSync } from "node:fs";
import { freemem, homedir } from "node:os";
import { join } from "node:path";
import { context, git, handoff, minutes, read, readyFile, ROLES, ROOT, ROTATE, sessions, STATE, teamFile, tree, waitFile, WARN, write } from "./lib.mjs";

const claude = join(homedir(), ".local/bin/claude.exe");
const [command = "status", ...rest] = process.argv.slice(2);
const option = (name) => { const at = rest.indexOf(`--${name}`); return at < 0 ? null : rest[at + 1]; };
const team = () => read(teamFile, {});
const save = (role, change) => { const all = team(); all[role] = { ...all[role], ...change }; write(teamFile, all); return all[role]; };
const log = (text) => { appendFileSync(join(STATE, "events.log"), `${new Date().toISOString()} ${text}\n`); };
const stopped = () => existsSync(join(import.meta.dirname, "STOP"));
const slash = (path) => path.replaceAll("\\", "/");
const need = (role) => { if (!ROLES[role]) throw new Error(`unknown role ${role}: use ${Object.keys(ROLES).join(", ")}`); return role; };
const SECTIONS = ["A", "B", "C", "D", "E", "F", "G"];
const ACK_MINUTES = 12, MAX_HANDOVERS = 4;

/** Settings only for the team's own sessions; the user's settings are not touched. */
function settings(role, generation) {
  const script = (name) => `node "${slash(join(import.meta.dirname, name))}"`;
  const hook = [{ hooks: [{ type: "command", command: script("guard.mjs"), timeout: 20 }] }];
  const file = join(STATE, `settings-${role}.json`), { warn = WARN, rotate = ROTATE } = role === "probe" && generation > 1 ? { warn: 90, rotate: 95 } : ROLES[role];
  write(file, {
    env: { PC_ROLE: role, PC_WARN: String(warn), PC_ROTATE: String(rotate) },
    statusLine: { type: "command", command: script("statusline.mjs"), refreshInterval: 60 },
    hooks: { PostToolUse: hook, Stop: hook },
  });
  return file;
}

function start(role, before = null) {
  if (stopped()) throw new Error("overnight/team/STOP exists: nothing is started");
  // A new session does not lift a usage limit; it would only add to it.
  const latest = Object.values(team()).map((m) => context(m.session, role)).filter((c) => c?.fiveHour).sort((a, b) => (a.at < b.at ? 1 : -1))[0];
  for (const [name, limit] of [["5 hour", latest?.fiveHour], ["weekly", latest?.week]])
    if (limit?.percent >= 95 && limit.resets * 1000 > Date.now()) throw new Error(`${name} limit at ${limit.percent}%, resets ${new Date(limit.resets * 1000).toLocaleString("sv").slice(0, 16)}: starting nothing`);
  const { model, effort } = ROLES[role], generation = (before?.generation ?? 0) + 1, name = `Proofcell ${role} ${generation}`;
  const files = `'${slash(join(ROOT, "overnight/roles/team.md"))}', then '${slash(handoff(role))}'`;
  const prompt = before
    ? `You are ${name}. You take over from a session whose context was full. Read ${files}. Compare the handoff with the real state (git status, git log, files). Then take over with the ack command the handoff ends with, and continue at section F.`
    : `You are ${name}. Read ${files}. Compare the handoff with the real state (git status, git log), then start at section F.`;
  // A session must not take itself for a child of the one that starts it.
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|PC_)/.test(k) || k === "CLAUDE_CODE_SUBAGENT_MODEL"));
  const known = new Set(sessions().keys());
  const said = execFileSync(claude, ["--bg", "--name", name, "--model", model, "--effort", effort, "--permission-mode", "auto",
    "--strict-mcp-config", "--settings", settings(role, generation), `--add-dir=${join(ROOT, "overnight")}`, prompt], { cwd: tree(role), env, encoding: "utf8", windowsHide: true });
  const id = said.replace(/\x1b\[[0-9;]*m/g, "").match(/\b[0-9a-f]{8}\b/)?.[0];
  const session = [...sessions().keys()].find((s) => s.startsWith(id ?? "-") && !known.has(s));
  if (!session) throw new Error(`the new session was not found; claude said: ${said}`);
  spawn(join(process.env.LOCALAPPDATA, "Microsoft/WindowsApps/wt.exe"), ["-w", "proofcell-team", "new-tab", "--title", name, "--suppressApplicationTitle", "-d", tree(role), claude, "attach", id], { env, detached: true, stdio: "ignore" }).unref();
  log(`${role}: started ${name} as ${session}`);
  return { session, name, generation, started: new Date().toISOString() };
}

/** What is wrong with a handoff; nothing when a fresh session can work from it. */
function faults(role) {
  if (!existsSync(handoff(role))) return [`${handoff(role)} does not exist`];
  const text = readFileSync(handoff(role), "utf8"), wrong = [];
  for (const s of SECTIONS) {
    const body = text.match(new RegExp(`^## ${s}\\.[^\\n]*\\n([\\s\\S]*?)(?=^## |$(?![\\s\\S]))`, "m"))?.[1]?.trim();
    if (body == null) wrong.push(`section "## ${s}. ..." is missing`); else if (body.length < 40) wrong.push(`section ${s} says almost nothing`);
  }
  const head = git(role, "rev-parse", "--short=7", "HEAD");
  if (!text.includes(head)) wrong.push(`the current commit ${head} is not named`);
  for (const line of git(role, "status", "--porcelain").split("\n").filter(Boolean)) { const path = line.slice(3).replaceAll('"', ""); if (!path.startsWith("overnight/handoffs/") && !text.includes(path)) wrong.push(`uncommitted: ${path} is not named`); }
  if (minutes(statSync(handoff(role)).mtime) > 20) wrong.push("it was not updated in the last 20 minutes");
  return wrong;
}

function ready(role) {
  const wrong = faults(role);
  if (wrong.length) { console.log(`The handoff is not complete:\n- ${wrong.join("\n- ")}\nMend it and run this again.`); process.exitCode = 1; return; }
  const code = randomBytes(3).toString("hex"), marker = "\n---\nTake over with: ";
  const text = readFileSync(handoff(role), "utf8").split(marker)[0].trimEnd();
  writeFileSync(handoff(role), `${text}\n${marker}\`node "${slash(join(import.meta.dirname, "team.mjs"))}" ack ${role} --code ${code} --next "<your first action, in your own words>"\`\n`);
  const session = team()[role]?.session;
  write(readyFile(role), { session, code, head: git(role, "rev-parse", "HEAD"), at: new Date().toISOString() });
  log(`${role}: ready to hand over (${session})`);
  console.log("The handoff is complete. The watcher starts your successor. Stop here: change nothing more, and end your turn.");
}

function ack(role) {
  const me = team()[role], ready = read(readyFile(role)), next = option("next");
  if (!me?.successor) throw new Error(`no handover of ${role} is waiting`);
  if (option("code") !== ready?.code) throw new Error("wrong code: it is in the last line of the handoff");
  if (!next || next.length < 15) throw new Error('say with --next "..." what you do first');
  save(role, { ...me.successor, successor: null, previous: me.session, next, taken: new Date().toISOString(), handovers: [...(me.handovers ?? []), Date.now()] });
  rmSync(readyFile(role)); // our own marker; the handoff itself stays
  log(`${role}: ${me.successor.name} took over; next: ${next}`);
  console.log(`You are now ${role}. The watcher stops the earlier session once it is idle; its conversation is kept.`);
}

/** One round of the watcher. */
function carryOut(live) {
  for (const [role, me] of Object.entries(team())) {
    const marker = read(readyFile(role));
    if (marker?.session === me.session && !me.successor && !me.failed) {
      if (stopped()) continue;
      const recent = (me.handovers ?? []).filter((t) => minutes(t) < 360);
      if (recent.length >= MAX_HANDOVERS) { save(role, { failed: `${MAX_HANDOVERS} handovers in 6 hours: something is wrong, look first` }); log(`${role}: too many handovers`); continue; }
      try { save(role, { successor: start(role, me), waiting: null }); }
      catch (error) { if (me.waiting !== error.message) { save(role, { waiting: error.message }); log(`${role}: ${error.message}`); } }
    } else if (me.successor && minutes(me.successor.started) > ACK_MINUTES && !me.failed) {
      save(role, { failed: `${me.successor.name} did not take over within ${ACK_MINUTES} minutes; ${me.name} is still there` }); log(`${role}: no takeover`);
    }
    // The user may still be reading or typing in the lead's session, so that one stays half an hour.
    // Only a session this tool replaced, only when it is idle, and it can be opened again. One the user opened (interactive) is the user's to close.
    const old = me.previous && live.get(me.previous);
    if (old && old.kind !== "interactive" && old.status === "idle" && minutes(me.taken) > (role === "lead" ? 30 : 1)) { execFileSync(claude, ["stop", old.id ?? me.previous.slice(0, 8)], { windowsHide: true, stdio: "ignore" }); log(`${role}: stopped the replaced session ${me.previous}`); }
  }
}

function table(live) {
  const rows = Object.entries(team()).map(([role, me]) => {
    const c = context(me.session, role), s = live.get(me.session), { warn = WARN, rotate = ROTATE } = ROLES[role];
    let age = "none"; try { age = `${Math.round(minutes(statSync(handoff(role)).mtime))} min`; } catch { /* none yet */ }
    const plan = me.failed ? `PROBLEM: ${me.failed}` : me.successor ? `${me.successor.name} is taking over` : me.waiting ? `waits: ${me.waiting}` : c?.percent >= rotate ? "must hand over" : c?.percent >= warn ? "finishing up" : "";
    let changes = "?"; try { changes = String(git(role, "status", "--porcelain").split("\n").filter(Boolean).length); } catch { /* no worktree */ }
    return { role, session: `${me.name} (${me.session.slice(0, 8)})`, model: (c?.model ?? "?").replace("claude-", ""), state: s ? s.status : "not running", context: c ? `${c.percent}%${c.measured ? "" : " (estimate)"}` : "?", tokens: c?.tokens ? `${Math.round(c.tokens / 1000)}K` : "?", uncommitted: changes, handoff: age, note: plan, limits: c?.fiveHour ? { fiveHour: c.fiveHour, week: c.week, at: c.at } : null };
  });
  const limits = rows.map((r) => r.limits).filter(Boolean).sort((a, b) => (a.at < b.at ? 1 : -1))[0];
  const widths = {}; const columns = ["role", "session", "model", "state", "context", "tokens", "uncommitted", "handoff", "note"];
  for (const k of columns) widths[k] = Math.max(k.length, ...rows.map((r) => String(r[k]).length));
  const line = (r) => columns.map((k) => String(r[k]).padEnd(widths[k])).join("  ").trimEnd();
  const until = (l) => (l?.resets ? ` (resets ${new Date(l.resets * 1000).toLocaleString("sv").slice(5, 16)})` : "");
  return [`Proofcell team, ${new Date().toLocaleTimeString("sv")}   hands over at ${ROTATE}%, warns at ${WARN}%${stopped() ? "   STOP file: no starts" : ""}`,
    `free memory ${(freemem() / 2 ** 30).toFixed(1)} GB   usage: 5 h ${limits?.fiveHour ? `${limits.fiveHour.percent}%${until(limits.fiveHour)}` : "?"}, week ${limits?.week ? `${limits.week.percent}%${until(limits.week)}` : "?"}`, "",
    line(Object.fromEntries(columns.map((k) => [k, k]))), ...rows.map(line)].join("\n");
}

const pause = (seconds) => new Promise((done) => setTimeout(done, seconds * 1000));
const heartbeat = join(STATE, "watcher.json");
switch (command) {
  case "status": console.log(table(sessions())); console.log(`\nwatcher: ${read(heartbeat) && minutes(read(heartbeat).at) < 2 ? "running" : "NOT RUNNING"}`); break;
  case "start": { const role = need(rest[0]); if (sessions().has(team()[role]?.session)) throw new Error(`${role} is running already`); save(role, { successor: null, failed: null, waiting: null, ...start(role) }); console.log(table(sessions())); break; }
  case "adopt": { const role = need(rest[0]); const session = [...sessions().keys()].find((s) => s.startsWith(rest[1])); if (!session) throw new Error("no such session"); const found = sessions().get(session); save(role, { session, name: found.name, generation: Number(option("generation") ?? 1), started: new Date(found.startedAt).toISOString() }); console.log(table(sessions())); break; }
  case "check": { const wrong = faults(need(rest[0])); console.log(wrong.length ? `- ${wrong.join("\n- ")}` : "complete"); break; }
  case "ready": ready(need(rest[0])); break;
  case "ack": ack(need(rest[0])); break;
  case "clear": save(need(rest[0]), { failed: null, waiting: null, successor: null }); break;
  case "watch": {
    const other = read(heartbeat); if (other && minutes(other.at) < 1) throw new Error(`a watcher is running already (${other.pid})`);
    for (;;) {
      let view; try { write(heartbeat, { pid: process.pid, at: new Date().toISOString() }); const live = sessions(); carryOut(live); view = table(live); } catch (error) { view = `could not look: ${error.message}`; log(`watcher: ${error.message}`); }
      let events = ""; try { events = readFileSync(join(STATE, "events.log"), "utf8").trim().split("\n").slice(-8).join("\n"); } catch { /* none yet */ }
      process.stdout.write(`\x1b[2J\x1b[H${view}\n\nLast events\n${events}\n`);
      await pause(15);
    }
  }
  case "wait": {
    // For the lead: comes back when a worker is idle, gone or in trouble, or a handover has finished.
    const [held, off] = ["hold", "off"].map((name) => (option(name) ?? "").split(",").filter(Boolean).map(need));
    const until = Date.now() + (Number(rest[0]) || 3300) * 1000, seen = new Map(), first = JSON.stringify(Object.fromEntries(Object.entries(team()).map(([r, m]) => [r, m.session])));
    while (Date.now() < until) {
      write(waitFile, { pid: process.pid, at: new Date().toISOString() });
      const live = sessions(), news = [];
      for (const [role, me] of Object.entries(team())) {
        if (role === "lead" || role === "probe" || off.includes(role)) continue;
        const status = live.get(me.session)?.status ?? "gone", idle = status !== "busy" && !me.successor && !(held.includes(role) && status !== "gone");
        // "shell": its turn is over and a command of its own still runs, which wakes it up. Not for ever.
        seen.set(role, idle ? (seen.get(role) ?? 0) + 1 : 0);
        if (me.failed) news.push(`${role}: ${me.failed}`); else if (seen.get(role) >= (status === "shell" ? 45 : 3)) news.push(`${role}: ${status}`);
      }
      if (JSON.stringify(Object.fromEntries(Object.entries(team()).map(([r, m]) => [r, m.session]))) !== first) news.push("a session was replaced");
      if (!read(heartbeat) || minutes(read(heartbeat).at) > 3) news.push("the watcher does not run");
      if (news.length) { console.log(news.join("\n")); break; }
      await pause(20);
    }
    console.log(table(sessions())); break;
  }
  default: throw new Error(`unknown command ${command}`);
}
