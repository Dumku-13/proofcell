// Full run against a real server and Docker: imports the sample apps, tests endpoints, and
// checks findings, clean-up and isolation. Starts two servers per fixture, side by side, each with a throwaway data folder.
//
//   node scripts/e2e.mjs                 every endpoint of both stacks
//   node scripts/e2e.mjs --fastapi       one stack, so that the two can run side by side (or --express)
//   node scripts/e2e.mjs "GET /users/search"   only this one
import { join } from "node:path";
import { finished, leftovers, root, startServer } from "./server.mjs";

const flags = ["--express", "--fastapi"], asked = flags.filter((f) => process.argv.includes(f));
const stacks = (asked.length ? asked : flags).map((f) => f.slice(2));
const only = process.argv.slice(2).filter((a) => !flags.includes(a));
const suites = ["injection", "validation", "authentication", "authorization", "canary", "static"];
const problems = [];
const check = (ok, text) => { if (!ok) problems.push(text); return ok; };

async function test(api, project, endpoint) {
  const started = Date.now();
  let session = await api("POST", "/sessions", { project_id: project.id, endpoint_id: endpoint.id, suites });
  while (!finished(session)) {
    await new Promise((r) => setTimeout(r, 400));
    session = await api("GET", `/sessions/${session.id}`);
  }
  const result = await api("GET", `/sessions/${session.id}/result`);
  const name = `${project.name} ${endpoint.id}`;
  check(session.status === "completed", `${name}: ${session.status}: ${session.error}`);
  check(result.sandbox?.internet_access === false, `${name}: isolation was not confirmed`);
  check(leftovers(session.id) === "", `${name}: containers or networks were left behind`);
  const real = result.findings.filter((f) => f.severity !== "info");
  const count = (o) => result.checks.filter((c) => c.outcome === o).length;
  console.log(
    `${name.padEnd(46)} ${session.status.padEnd(9)} ${((Date.now() - started) / 1000).toFixed(1).padStart(5)}s ` +
      `req ${String(result.request_count).padStart(3)}  pass ${count("passed")} fail ${count("failed")} inconclusive ${count("inconclusive")} skipped ${count("skipped")}  ` +
      (process.env.VERBOSE ? `[${result.checks.filter((c) => c.outcome === "inconclusive").map((c) => `${c.rule_id}: ${c.note}`).join(" | ")}] ` : "") +
      (real.map((f) => `${f.rule_id}:${f.severity}`).join(", ") || "-"),
  );
  return real;
}

// `part` of `parts`: the endpoints are shared out, because one server runs one test at a time.
async function fixture(name, part, parts) {
  const { api, stop } = await startServer();
  try {
    if (!(await api("GET", "/health")).docker) throw new Error("Docker is not running");
    const project = await api("POST", "/projects", { path: join(root, "fixtures", name) });
    const endpoints = (await api("GET", `/projects/${project.id}/endpoints`)).filter((e) => !only.length || only.includes(e.id)).filter((_, i) => i % parts === part);
    check(endpoints.length > 0 || only.length > 0, `${name}: no endpoints`);
    for (const endpoint of endpoints) {
      const found = await test(api, project, endpoint);
      if (name.startsWith("vuln-")) check(found.length > 0, `${name} ${endpoint.id}: nothing found`);
      else check(found.length === 0, `${name} ${endpoint.id}: false positives: ${found.map((f) => `${f.rule_id} (${f.param ?? f.file})`)}`);
    }
  } catch (e) {
    problems.push(`${name}: ${e.message}`);
  } finally {
    await stop();
  }
}

// One stack after the other: four servers at a time are enough for the machine.
for (const stack of stacks) await Promise.all([`vuln-${stack}`, `fixed-${stack}`].flatMap((name) => [fixture(name, 0, 2), fixture(name, 1, 2)]));
console.log(problems.length ? `\nFAILED\n- ${problems.join("\n- ")}` : "\nOK");
process.exit(problems.length ? 1 : 0);
