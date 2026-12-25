// The parts around a test run, against a real server and Docker, side by side:
// - fix an app, copy it again, compare, replay the old finding, export the reports
// - replace a vulnerable app with its fixed twin: every finding must be confirmed as fixed
// - cancel a run while it builds and while it tests, then the kill switch
//
//   node scripts/controls.mjs             everything
//   node scripts/controls.mjs --fastapi   only the twin of the FastAPI app (or --express: all but that)
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { docker, finished, leftovers, root, startServer } from "./server.mjs";

const problems = [];
const check = (ok, text) => { console.log(`${ok ? "ok    " : "FAILED"} ${text}`); if (!ok) problems.push(text); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const suites = ["authentication", "authorization"];
const orders = "GET /orders/:id";
const fails = (promise, status) => promise.then(() => false, (e) => e.message.includes(`: ${status} `));

async function until(api, id, done) {
  for (;;) {
    const session = await api("GET", `/sessions/${id}`);
    if (done(session) || finished(session)) return session;
    await sleep(100);
  }
}

async function fixAndCompare() {
  const { api, stop, token, port } = await startServer();
  const app = mkdtempSync(join(tmpdir(), "proofcell-app-"));
  try {
    cpSync(join(root, "fixtures", "vuln-express"), app, { recursive: true, filter: (f) => !f.includes("node_modules") });
    const project = await api("POST", "/projects", { path: app, name: "shop" });
    const run = async () => until(api, (await api("POST", "/sessions", { project_id: project.id, endpoint_id: orders, suites })).id, () => false);

    const before = await run();
    const found = (await api("GET", `/sessions/${before.id}/result`)).findings.find((f) => f.rule_id === "authz.idor");
    check(before.status === "completed" && !!found, "the planted flaw is found");
    const same = await api("POST", `/findings/${found.id}/replay`);
    check(same.response.status === 200, "replay before the fix still gets the other user's order");
    check(same.reproduced === true, `replay before the fix says it is reproduced (says ${same.reproduced})`);

    const file = join(app, "server.js");
    const source = readFileSync(file, "utf8");
    const fixed = source.replace("if (!order)", "if (!order || order.user_id !== req.user.id)");
    if (fixed === source) throw new Error("the fixture changed: nothing to fix");
    const other = await api("POST", "/sessions", { project_id: project.id, endpoint_id: orders, suites: ["authentication"] });
    await until(api, other.id, () => false);
    check((await api("GET", "/findings")).some((f) => f.rule_id === "authz.idor"), "a run that does not test for it leaves it open");
    writeFileSync(file, fixed);
    await api("POST", `/projects/${project.id}/sync`);
    const after = await run();
    const diff = await api("GET", `/sessions/${after.id}/diff?before=${before.id}`);
    check(diff.fixed.some((f) => f.rule_id === "authz.idor"), "after the fix the comparison says fixed");
    const open = async () => (await api("GET", "/findings")).filter((f) => f.rule_id === "authz.idor").length;
    check((await open()) === 0, "and it is no longer an open finding");
    check(!diff.new.some((f) => f.severity !== "info"), "the fix brings no new finding");
    const again = await api("POST", `/findings/${found.id}/replay`);
    check(again.response.status === 404, "replay after the fix is refused by the app");
    check(again.reproduced === false, `replay after the fix says it is gone (says ${again.reproduced})`);

    for (const [format, type, sign] of [["json", "application/json", '"authz.idor"'], ["md", "text/markdown", "# "], ["html", "text/html", "<html"]]) {
      const response = await fetch(`http://127.0.0.1:${port}/api/sessions/${before.id}/report?format=${format}`, { headers: { authorization: `Bearer ${token}` } });
      const text = await response.text();
      check(response.ok && response.headers.get("content-type")?.startsWith(type) && text.includes(sign) && text.includes(orders), `${format} report (${text.length} characters)`);
    }
    check(leftovers(before.id) + leftovers(after.id) === "", "nothing left behind");
    const images = () => docker("images", "-q", "--filter", `label=proofcell.project=${project.id}`).split("\n").filter(Boolean).length;
    const had = images();
    await api("DELETE", `/projects/${project.id}`);
    check(had > 0 && images() === 0, `deleting the project removes its ${had} images`);
    check((await api("GET", "/projects")).length === 0 && readFileSync(file, "utf8") === fixed, "deleting the project leaves the original folder alone");
  } catch (e) {
    check(false, `fix and compare: ${e.message}`);
  } finally {
    await stop();
    rmSync(app, { recursive: true, force: true });
  }
}

async function stopping() {
  const { api, stop } = await startServer();
  try {
    const project = await api("POST", "/projects", { path: join(root, "fixtures", "vuln-express") });
    const start = () => api("POST", "/sessions", { project_id: project.id, endpoint_id: orders, suites: [...suites, "injection"] });
    for (const status of ["building", "testing"]) {
      const { id } = await start();
      const reached = await until(api, id, (s) => s.status === status);
      const asked = Date.now();
      await api("POST", `/sessions/${id}/cancel`);
      const end = await until(api, id, () => false);
      check(reached.status === status && end.status === "cancelled", `cancel while ${status}: ${end.status} after ${Date.now() - asked} ms`);
      check(leftovers(id) === "", `cancel while ${status}: nothing left behind`);
    }

    const { id } = await start();
    const waiting = await start();
    await until(api, id, (s) => s.status === "testing");
    const asked = Date.now();
    await api("POST", "/kill", { engaged: true });
    const [end, queued] = [await until(api, id, () => false), await until(api, waiting.id, () => false)];
    check(end.status === "cancelled" && queued.status === "cancelled", `kill switch stops the running and the waiting test (${end.status}, ${queued.status}) after ${Date.now() - asked} ms`);
    check(leftovers(id) + leftovers(waiting.id) === "", "kill switch: nothing left behind");
    const sent = async () => (await api("GET", "/audit?limit=1000")).filter((l) => l.sandbox === id && l.allowed && / \//.test(l.action)).length;
    const count = await sent();
    await sleep(1500);
    check(count > 0 && (await sent()) === count, "kill switch: no request is sent afterwards");
    check(await fails(start(), 423) || await fails(start(), 409), "kill switch: a new test is refused");
    await api("POST", "/kill", { engaged: false });
    const next = await until(api, (await start()).id, () => false);
    check(next.status === "completed", "after the release tests run again");
  } catch (e) {
    check(false, `stopping: ${e.message}`);
  } finally {
    await stop();
  }
}

async function everythingFixed(stack) {
  const { api, stop } = await startServer();
  const app = mkdtempSync(join(tmpdir(), "proofcell-twin-"));
  const use = (name) => cpSync(join(root, "fixtures", name), app, { recursive: true, force: true, filter: (f) => !/node_modules|__pycache__/.test(f) });
  try {
    use(`vuln-${stack}`);
    const project = await api("POST", "/projects", { path: app, name: "twin" });
    const run = async (endpoint) => {
      const { id } = await api("POST", "/sessions", { project_id: project.id, endpoint_id: endpoint, suites: ["injection", "validation", "authentication", "authorization", "canary", "static"] });
      const done = await until(api, id, () => false);
      check(done.status === "completed", `${stack} ${endpoint} ${done.status}${done.error ? `: ${done.error.slice(0, 600)}` : ""}`);
      return done;
    };
    const endpoints = ["GET /users/search", "GET /debug"];
    const before = {};
    for (const e of endpoints) before[e] = await run(e);
    const marked = (await api("GET", `/findings?session=${before["GET /debug"].id}`)).find((f) => f.rule_id === "canary.leak");
    check(marked?.evidence.highlights?.length > 0 && marked.evidence.response.body.includes(marked.evidence.highlights[0]), "the evidence marks the proof inside the response");
    use(`fixed-${stack}`);
    await api("POST", `/projects/${project.id}/sync`);
    for (const e of endpoints) {
      const diff = await api("GET", `/sessions/${(await run(e)).id}/diff?before=${before[e].id}`);
      const real = (list) => list.filter((f) => f.severity !== "info").map((f) => f.rule_id);
      check(real(diff.fixed).length > 0 && !real(diff.unverified).length && !real(diff.remaining).length, `${stack} ${e}: all fixed (${real(diff.fixed)}), unverified (${real(diff.unverified)}), remaining (${real(diff.remaining)})`);
    }
    const open = (await api("GET", "/findings")).filter((f) => f.severity !== "info");
    check(open.length === 0, `${stack}: no open finding is left (${open.map((f) => f.rule_id)})`);
  } catch (e) {
    check(false, `${stack}, everything fixed: ${e.message}`);
  } finally {
    await stop();
    rmSync(app, { recursive: true, force: true });
  }
}

const only = (stack) => process.argv.includes(`--${stack}`);
if (!only("fastapi")) await Promise.all([fixAndCompare(), everythingFixed("express"), stopping()]);
if (!only("express")) await everythingFixed("fastapi");
console.log(problems.length ? `\nFAILED\n- ${problems.join("\n- ")}` : "\nOK");
process.exit(problems.length ? 1 : 0);
