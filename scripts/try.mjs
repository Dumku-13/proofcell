// Tests endpoints of any project folder on a real server and Docker, and prints what happened.
// The folder is only read.
//
//   node scripts/try.mjs <folder> "GET /path" ["POST /other" ...]
//   LOG=40 also prints the last lines of each run's log
import { resolve } from "node:path";
import { finished, leftovers, startServer } from "./server.mjs";

const [folder, ...endpoints] = process.argv.slice(2);
if (!folder || !endpoints.length) throw new Error('usage: node scripts/try.mjs <folder> "GET /path" ...');
const suites = ["injection", "validation", "authentication", "authorization", "canary", "static"];
const { api, stop } = await startServer();
let failed = false;
try {
  const project = await api("POST", "/projects", { path: resolve(folder) });
  console.log(`${project.name}: ${project.endpoint_count} endpoints`);
  for (const endpoint_id of endpoints) {
    const started = Date.now();
    let session = await api("POST", "/sessions", { project_id: project.id, endpoint_id, suites });
    while (!finished(session)) {
      await new Promise((r) => setTimeout(r, 500));
      session = await api("GET", `/sessions/${session.id}`);
    }
    const result = await api("GET", `/sessions/${session.id}/result`);
    failed ||= session.status !== "completed";
    console.log(`\n== ${endpoint_id}: ${session.status} in ${Math.round((Date.now() - started) / 1000)} s, ${result.request_count} requests, left behind: ${leftovers(session.id) || "nothing"}`);
    if (session.error) console.log(session.error);
    for (const w of session.warnings) console.log("WARNING", w);
    for (const line of result.sandbox?.mocked ?? []) console.log(`  mocked       ${line}`);
    for (const c of result.checks) console.log(`  ${c.outcome.padEnd(12)} ${c.rule_id.padEnd(26)} ${c.note ?? ""}`);
    for (const f of result.findings) console.log(`  FINDING ${f.severity} ${f.rule_id} (${f.source}) ${f.title} | ${f.param ?? ""} ${f.file ?? ""}:${f.line ?? ""}`);
    if (process.env.LOG) {
      const events = await api("GET", `/sessions/${session.id}/events?after=0`);
      const lines = events.filter((e) => e.kind === "log").map((e) => `${e.data.stream}| ${e.data.line}`);
      console.log(lines.slice(-Number(process.env.LOG)).join("\n"));
    }
  }
} finally {
  await stop();
}
process.exit(failed ? 1 : 0);
