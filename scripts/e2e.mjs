// Full run against a real server and Docker: imports both fixtures, tests endpoints, and
// checks findings, clean-up and isolation. Starts one server per fixture, side by side, each with a throwaway data folder.
//
//   node scripts/e2e.mjs                 every endpoint of both fixtures
//   node scripts/e2e.mjs "GET /users/search"   only this one
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const only = process.argv.slice(2);
const root = resolve(import.meta.dirname, "..");
const exe = join(root, "target", process.env.PROFILE ?? "debug", process.platform === "win32" ? "pc-server.exe" : "pc-server");
const suites = ["injection", "validation", "authentication", "authorization", "canary", "static"];
const problems = [];
const check = (ok, text) => { if (!ok) problems.push(text); return ok; };
const docker = (...args) => execFileSync("docker", args, { encoding: "utf8" }).trim();
// Only this run's sandbox: other Proofcell instances may be running on this machine.
const leftovers = (id) => ["ps -aq", "network ls -q"].map((c) => docker(...c.split(" "), "--filter", `label=proofcell.sandbox=${id}`)).join("").trim();

async function startServer(port) {
  const data = mkdtempSync(join(tmpdir(), "proofcell-e2e-"));
  const server = spawn(exe, ["--port", port, "--data", data], { cwd: root });
  let output = "";
  for (const stream of [server.stdout, server.stderr]) stream.on("data", (d) => (output += d));
  const token = await new Promise((done, fail) => {
    const timer = setInterval(() => {
      const found = output.match(/token=(\w+)/);
      if (found) { clearInterval(timer); done(found[1]); }
    }, 100);
    server.on("exit", () => { clearInterval(timer); fail(new Error(`server stopped:\n${output}`)); });
  });
  return {
    async api(method, path, body) {
      const response = await fetch(`http://127.0.0.1:${port}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${token}`, ...(body && { "content-type": "application/json" }) },
        body: body && JSON.stringify(body),
      });
      const text = await response.text();
      if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text}`);
      return text ? JSON.parse(text) : null;
    },
    async stop() {
      server.removeAllListeners("exit");
      server.kill();
      await new Promise((r) => setTimeout(r, 500));
      rmSync(data, { recursive: true, force: true });
    },
  };
}

async function test(api, project, endpoint) {
  const started = Date.now();
  let session = await api("POST", "/sessions", { project_id: project.id, endpoint_id: endpoint.id, suites });
  while (!["completed", "failed", "cancelled"].includes(session.status)) {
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
      (real.map((f) => `${f.rule_id}:${f.severity}`).join(", ") || "-"),
  );
  return real;
}

async function fixture(name, port) {
  const { api, stop } = await startServer(port);
  try {
    if (!(await api("GET", "/health")).docker) throw new Error("Docker is not running");
    const project = await api("POST", "/projects", { path: join(root, "fixtures", name) });
    const endpoints = (await api("GET", `/projects/${project.id}/endpoints`)).filter((e) => !only.length || only.includes(e.id));
    check(endpoints.length > 0, `${name}: no endpoints`);
    for (const endpoint of endpoints) {
      const found = await test(api, project, endpoint);
      if (name === "vuln-express") check(found.length > 0, `${name} ${endpoint.id}: nothing found`);
      else check(found.length === 0, `${name} ${endpoint.id}: false positives: ${found.map((f) => `${f.rule_id} (${f.param ?? f.file})`)}`);
    }
  } catch (e) {
    problems.push(`${name}: ${e.message}`);
  } finally {
    await stop();
  }
}

await Promise.all([fixture("vuln-express", 7898), fixture("fixed-express", 7899)]);
console.log(problems.length ? `\nFAILED\n- ${problems.join("\n- ")}` : "\nOK");
process.exit(problems.length ? 1 : 0);
