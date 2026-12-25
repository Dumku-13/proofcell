// Runs at most one build (cargo) and one other heavy command at a time on this machine,
// whichever session asks:
//   node "C:/Projects/cybersec project/overnight/heavy.mjs" cargo test --workspace -j6
// Waits for its turn, passes output and exit code through. For builds, Docker suites and Playwright runs.
import { spawn } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { freemem, homedir } from "node:os";
import { join, resolve } from "node:path";

const [command, ...args] = process.argv.slice(2);
if (!command) throw new Error("usage: heavy.mjs <command> [arguments]");
const lock = resolve(import.meta.dirname, `../.proofcell/heavy-${command === "cargo" ? "build" : "run"}.lock`);
mkdirSync(resolve(lock, ".."), { recursive: true });
const holder = () => { try { return JSON.parse(readFileSync(lock, "utf8")); } catch { return null; } };
const alive = (pid) => { try { process.kill(pid, 0); return true; } catch (e) { return e.code === "EPERM"; } };

let said = "";
for (let unreadable = 0; ; ) {
  try { writeFileSync(lock, JSON.stringify({ pid: process.pid, command: [command, ...args].join(" "), cwd: process.cwd(), since: new Date().toISOString() }), { flag: "wx" }); break; }
  catch (e) { if (e.code !== "EEXIST") throw e; }
  const now = holder();
  // Unreadable: just being written, unless it stays that way.
  unreadable = now ? 0 : unreadable + 1;
  if (now ? !alive(now.pid) : unreadable > 5) { rmSync(lock, { force: true }); continue; }
  if (now && said !== now.since) { said = now.since; console.error(`heavy: waiting for "${now.command}" (${now.cwd}, since ${now.since})`); }
  await new Promise((r) => setTimeout(r, 1000 + Math.random() * 1000));
}
const release = () => { if (holder()?.pid === process.pid) rmSync(lock, { force: true }); };
process.on("exit", release);
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => process.exit(130));

// A build that starts without memory is killed halfway, and takes others with it. Waits at most three minutes: then the
// memory is not coming back by itself, and the command shows what is wrong.
const NEEDS_MB = command === "cargo" ? 700 : 400;
for (let waited = 0; freemem() / 2 ** 20 < NEEDS_MB && waited < 180; waited += 3) {
  if (waited === 0) console.error(`heavy: ${Math.round(freemem() / 2 ** 20)} MB free, waiting for ${NEEDS_MB}`);
  await new Promise((r) => setTimeout(r, 3000));
}

const extra = [join(homedir(), ".cargo", "bin"), "C:\\Program Files\\Docker\\Docker\\resources\\bin", "C:\\Windows\\System32"];
const path = Object.keys(process.env).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
const env = { ...process.env, [path]: [...extra, process.env[path]].join(";") };
// pnpm is a .cmd file, which Windows only starts through a shell.
const child = command === "pnpm" ? spawn("C:\\Windows\\System32\\cmd.exe", ["/d", "/s", "/c", [command, ...args].join(" ")], { stdio: "inherit", env }) : spawn(command, args, { stdio: "inherit", env });
child.on("error", (e) => { console.error(`heavy: ${e.message}`); process.exit(127); });
child.on("exit", (code) => process.exit(code ?? 1));
