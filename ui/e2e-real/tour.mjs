// A tour of the real application: a real server with a data folder of its own, real Docker
// sandboxes and a Chrome window you can watch. It takes pictures at desktop and phone width and
// fails on page errors, console errors and HTTP errors nobody expects.
//
//   pnpm build                              the server serves ui/dist
//   node e2e-real/tour.mjs                  visible Chrome, slowed down
//   node e2e-real/tour.mjs --headless       no window
//   node e2e-real/tour.mjs --large <dir>    also imports a large project and looks at it
//   node e2e-real/tour.mjs --fastapi        the first-time walk with the FastAPI sample instead
//
// PC_SERVER names the server program (default: target/debug), PROOFCELL_TOUR the folder for the
// pictures (default: ui/test-results/tour). Only the sample apps are run.
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { chromium } from "@playwright/test";
import { finished, leftovers, root, startServer } from "../../scripts/server.mjs";

const args = process.argv.slice(2);
const headless = args.includes("--headless");
const large = args.includes("--large") ? args[args.indexOf("--large") + 1] : null;
const fastapi = args.includes("--fastapi");
const out = resolve(process.env.PROOFCELL_TOUR ?? join(root, "ui", "test-results", "tour"));
mkdirSync(out, { recursive: true });
// PROOFCELL_TOUR may name a folder that holds other things: only the pictures of an earlier tour go.
for (const entry of readdirSync(out, { withFileTypes: true })) {
  if (entry.isFile() && /^\d{2,}-.+-(desk|phone)\.png$/.test(entry.name)) rmSync(join(out, entry.name));
}

const DESK = { width: 1440, height: 900 };
const PHONE = { width: 390, height: 844 };
const problems = [];
const notes = [];
/** Endpoints and paths that rightly answer with an error: no earlier run to compare with. */
const expected = (status, path) => status === 404 && /\/api\/sessions\/[^/]+\/diff$/.test(path);

const server = await startServer();
const { api, token, port } = server;
// The host name the server moves a browser to: its sign-in cookie belongs to that name only.
const base = `http://proofcell.localhost:${port}`;
const browser = await chromium.launch({ channel: "chrome", headless, slowMo: headless ? 0 : 150 });
const context = await browser.newContext({ viewport: DESK, acceptDownloads: true });
const page = await context.newPage();
const sandboxes = new Set();

// The browser raises this on the window only: it is neither a page error nor a console line.
await context.addInitScript(() => window.addEventListener("error", (e) => String(e.message).startsWith("ResizeObserver") && console.error(e.message)));
page.on("pageerror", (e) => problems.push(`page error on ${where()}: ${e.message}`));
page.on("console", (m) => {
  // The browser reports every failed request here too; those are judged by status below.
  if (m.type() === "error" && !m.text().startsWith("Failed to load resource")) problems.push(`console error on ${where()}: ${m.text().slice(0, 300)}`);
});
page.on("response", (r) => {
  const path = new URL(r.url()).pathname;
  if (r.status() >= 400 && !expected(r.status(), path)) problems.push(`HTTP ${r.status()} ${r.request().method()} ${path} on ${where()}`);
});

function where() {
  const url = new URL(page.url());
  return url.pathname + url.search.replace(/token=\w+/, "");
}

async function settled() {
  // Never "networkidle": a live run keeps a stream open.
  await page.waitForFunction(() => !document.querySelector(".skeleton"), null, { timeout: 60_000 }).catch(() => notes.push(`still loading after 60 s: ${where()}`));
  await page.waitForTimeout(600);
}

let pictures = 0;
/** A picture at the current size; says so when the page is wider than the window. */
async function shot(name) {
  await settled();
  const size = page.viewportSize().width < 500 ? "phone" : "desk";
  const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
  if (over > 1) problems.push(`${over} px wider than the window: ${name} (${size})`);
  await page.screenshot({ path: join(out, `${String(++pictures).padStart(2, "0")}-${name}-${size}.png`) });
}

async function step(name, work) {
  const started = Date.now();
  try {
    await work();
    console.log(`ok    ${name} (${((Date.now() - started) / 1000).toFixed(1)} s)`);
  } catch (e) {
    problems.push(`step "${name}": ${String(e.message).split("\n").slice(0, 6).join(" | ")}`);
    console.log(`FAIL  ${name}`);
    await shot(`failed-${name.replaceAll(" ", "-")}`).catch(() => {});
    await page.keyboard.press("Escape").catch(() => {});
    return false;
  }
  return true;
}

/** Without these the rest of the tour would only repeat the same failure. */
async function must(name, work) {
  if (!(await step(name, work))) throw new Error(`the tour cannot go on without "${name}"`);
}

async function importFolder(folder) {
  await page.goto(`${base}/import`);
  await page.getByLabel("Folder path").fill(folder);
  await page.getByRole("button", { name: "Import", exact: true }).click();
  await page.waitForURL(/\/projects\/[0-9a-f-]{36}/, { timeout: 180_000 });
  return new URL(page.url()).pathname.split("/")[2];
}

/** Only the person knows it: no constant in the source is the value itself. */
const GATE_CODE = "tour-000000000001";

/**
 * An app of the tour's own, whose one endpoint refuses anything Proofcell can
 * make up, with a flaw behind the refusal. Its packages are those of try-values.
 */
function gatedApp() {
  const folder = join(out, "gated-app");
  mkdirSync(folder, { recursive: true });
  for (const file of ["package.json", "package-lock.json", "proofcell.json"]) {
    writeFileSync(join(folder, file), readFileSync(join(root, "fixtures", "try-values", file)));
  }
  writeFileSync(
    join(folder, "server.js"),
    `const express = require("express");
const app = express();

app.get("/gate", (req, res) => {
  const code = String(req.query.code ?? "");
  if (code.length !== ${GATE_CODE.length} || !code.startsWith("tour-")) return res.status(400).send("unknown code");
  res.send("<h1>" + (req.query.label ?? "") + "</h1>");
});

app.listen(process.env.PORT || 3000);
`,
  );
  return folder;
}

const endpointUrl = (project, endpoint) => `${base}/projects/${project}/endpoint?id=${encodeURIComponent(endpoint)}`;
const runId = () => new URL(page.url()).pathname.split("/")[2];

async function startRun(project, endpoint) {
  await page.goto(endpointUrl(project, endpoint));
  await page.getByRole("button", { name: "Start test" }).click({ timeout: 60_000 });
  await page.waitForURL(/\/runs\//);
  sandboxes.add(runId());
  return runId();
}

async function waitForEnd(id) {
  await page.getByRole("link", { name: "View result" }).waitFor({ timeout: 420_000 });
  const session = await api("GET", `/sessions/${id}`);
  if (!finished(session)) throw new Error(`the screen says the run is over, the server says ${session.status}`);
  return session;
}

/** Every screen worth a picture, for the second pass at phone width. */
const screens = [];
async function visit(name, url, ready) {
  await page.goto(url);
  if (ready) await ready();
  await shot(name);
  screens.push([name, url, ready]);
}
const heading = (name) => () => page.getByRole("heading", { level: 1, name }).waitFor();
/** The map is drawn from 700 px on; a phone gets the table that says the same. */
const mapShown = () => page.locator(page.viewportSize().width < 700 ? "main table" : ".react-flow__node").first().waitFor({ timeout: 60_000 });

/** Each report format, downloaded through the page and read. */
async function reports(run, path) {
  await page.goto(`${base}/runs/${run}/result`);
  for (const [label, format] of [["Markdown", "md"], ["HTML", "html"], ["JSON", "json"]]) {
    const [download] = await Promise.all([page.waitForEvent("download"), page.getByRole("link", { name: `Export ${label}` }).click()]);
    const file = join(out, `tour-report.${format}`);
    await download.saveAs(file);
    const text = readFileSync(file, "utf8");
    if (!text.includes(path)) throw new Error(`the ${label} report does not name the endpoint`);
    if (format === "json") JSON.parse(text);
    if (format === "html" && /<script[\s>]|\bsrc=["']https?:/i.test(text)) throw new Error("the HTML report runs a script or loads from elsewhere");
    notes.push(`${download.suggestedFilename()}: ${text.length} characters`);
  }
  const report = await context.newPage();
  await report.setContent(readFileSync(join(out, "tour-report.html"), "utf8"));
  await report.screenshot({ path: join(out, "tour-report-html.png") });
  await report.close();
}

/** Sends the request of the first finding that has one again, in a fresh sandbox. */
async function replay(run) {
  const result = await api("GET", `/sessions/${run}/result`);
  const finding = result.findings.find((f) => f.source === "dynamic" && f.evidence.request);
  if (!finding) throw new Error("no finding with a request to replay");
  await visit("finding", `${base}/runs/${run}/result?finding=${finding.id}`, () => page.getByRole("button", { name: "Replay request" }).waitFor());
  await page.getByRole("button", { name: "Replay request" }).click();
  await page.getByRole("button", { name: "Replaying..." }).waitFor();
  await shot("finding-replaying");
  const said = page.getByText(/Still reproduces|Did not reproduce|Could not judge/);
  await said.waitFor({ timeout: 420_000 });
  await said.scrollIntoViewIfNeeded();
  await shot("finding-replayed");
  const text = await said.innerText();
  if (!text.startsWith("Still reproduces")) problems.push(`replay of ${finding.rule_id} said: ${text}`);
}

async function lists() {
  await visit("overview", base, heading("Overview"));
  await visit("projects", `${base}/projects`, heading("Projects"));
  await visit("findings", `${base}/findings`, () => page.getByRole("button", { name: /^High \d/ }).waitFor());
  await visit("history", `${base}/history`, heading("History"));
  await visit("audit", `${base}/audit`, () => page.locator("table.data tbody tr").first().waitFor());
}

/** What a person does the first time, with a FastAPI app: the sample, a run, a finding, a retest, a report. */
async function fastapiWalk() {
  const endpoint = "GET /users/search";
  let project, run;
  await step("empty installation", async () => {
    await visit("overview-empty", base);
    screens.pop(); // Not empty any more at the second pass.
    await page.goto(`${base}/findings`);
    await shot("findings-empty");
    await page.goto(`${base}/history`);
    await shot("history-empty");
    await page.goto(`${base}/import`);
    await shot("import");
  });

  await must("import the sample", async () => {
    await page.goto(base);
    await page.getByRole("button", { name: "Import the FastAPI sample" }).click();
    await page.waitForURL(/\/projects\/[0-9a-f-]{36}/, { timeout: 180_000 });
    project = new URL(page.url()).pathname.split("/")[2];
    await shot("project-imported");
    await page.goto(base);
    await shot("overview-nothing-tested");
  });

  await step("project screens", async () => {
    const at = `${base}/projects/${project}`;
    await visit("project-endpoints", at);
    await visit("project-plate", `${at}?view=plate`);
    await visit("project-files", `${at}?tab=files&file=app%2Fmain.py`, () => page.locator(".monaco-editor .view-line").first().waitFor());
    // Without the network check: it would send package names to a public service.
    await visit("project-dependencies", `${at}?tab=dependencies`);
    await visit("project-settings", `${at}?tab=settings`, () => page.locator(".monaco-editor .view-line").first().waitFor());
    await page.goto(`${at}?tab=scan`);
    // Semgrep is used if this machine has it already. It is never installed from here.
    const semgrep = (await api("GET", "/semgrep")).state;
    notes.push(`semgrep: ${semgrep}`);
    if (semgrep === "ready") {
      await page.getByRole("button", { name: "Scan whole project" }).click();
      await page.getByText(/^Scan finished/).waitFor({ timeout: 300_000 });
    }
    await shot("project-scan");
  });

  await step("endpoint and map", async () => {
    await visit("endpoint", endpointUrl(project, endpoint), mapShown);
    const box = page.locator('.react-flow__node[data-id^="file:"]').first();
    await box.focus();
    await page.keyboard.press("Enter");
    await shot("endpoint-box-by-keyboard");
    if (!(await box.evaluate((el) => el.classList.contains("selected")))) problems.push("Enter on a box of the map did not select it");
  });

  await must("run", async () => {
    run = await startRun(project, endpoint);
    await page.locator("li[data-rule]").first().waitFor({ timeout: 300_000 }).catch(() => notes.push("no lane appeared while the run was watched"));
    await shot("run-live");
    const session = await waitForEnd(run);
    if (session.status !== "completed") throw new Error(`the run ${session.status}: ${session.error}`);
    await visit("run-done", `${base}/runs/${run}`, () => page.getByRole("link", { name: "View result" }).waitFor());
  });

  await step("result tabs", async () => {
    for (const tab of ["findings", "checks", "matrix", "changes", "environment"]) {
      await visit(`result-${tab}`, `${base}/runs/${run}/result?tab=${tab}`, () => page.getByRole("tabpanel").waitFor());
    }
  });
  await step("finding and replay", () => replay(run));
  await step("report downloads", () => reports(run, "/users/search"));

  await step("run again and compare", async () => {
    await page.goto(`${base}/runs/${run}/result`);
    await page.getByRole("button", { name: "Run again" }).click();
    await page.waitForURL((url) => url.pathname.startsWith("/runs/") && !url.pathname.includes(run));
    const second = runId();
    sandboxes.add(second);
    await waitForEnd(second);
    await visit("result-changes-second", `${base}/runs/${second}/result?tab=changes`, () => page.getByText("Compared with the run of").waitFor());
  });

  await step("lists and audit log", lists);
  await step("phone", phonePass);
}

async function phonePass() {
  await page.setViewportSize(PHONE);
  for (const [name, url, ready] of screens) {
    await page.goto(url);
    if (ready) await ready();
    await shot(name);
  }
  await page.setViewportSize(DESK);
}

try {
  if (!(await api("GET", "/health")).docker) throw new Error("Docker is not running");
  let vuln, upload, big, redirect;
  await must("sign in", async () => {
    await page.goto(`${base}/?token=${token}`);
    await page.getByRole("heading", { level: 1, name: "Import a project to start" }).waitFor();
  });

  if (fastapi) {
    await fastapiWalk();
  } else {
  await step("empty installation", async () => {
    await visit("overview-empty", base);
    screens.pop(); // Not empty any more at the second pass.
    await page.goto(`${base}/projects`);
    await shot("projects-empty");
    await page.goto(`${base}/audit`);
    await shot("audit-empty");
  });

  await must("import", async () => {
    await page.goto(`${base}/import`);
    await shot("import");
    upload = await importFolder(join(root, "fixtures", "try-upload"));
    vuln = await importFolder(join(root, "fixtures", "vuln-express"));
    await shot("project-imported");
  });

  await step("project screens", async () => {
    const project = `${base}/projects/${vuln}`;
    await visit("project-endpoints", project);
    await visit("project-plate", `${project}?view=plate`);
    await visit("project-files", `${project}?tab=files&file=server.js`, () => page.locator(".monaco-editor .view-line").first().waitFor());
    // Without the network check: it would send package names to a public service.
    await visit("project-dependencies", `${project}?tab=dependencies`);
    await visit("project-settings", `${project}?tab=settings`, () => page.locator(".monaco-editor .view-line").first().waitFor());
    await page.goto(`${project}?tab=scan`);
    await page.getByRole("button", { name: "Scan whole project" }).click();
    await page.getByText("Scan finished:").waitFor({ timeout: 60_000 });
    await shot("project-scan");
  });

  await step("endpoint and map", async () => {
    await visit("endpoint", endpointUrl(vuln, "GET /tools/go"), mapShown);
  });

  await step("live run", async () => {
    redirect = await startRun(vuln, "GET /tools/go");
    await page.locator("li[data-rule]").first().waitFor({ timeout: 300_000 }).catch(() => notes.push("no lane appeared while the run was watched"));
    await shot("run-live");
    const session = await waitForEnd(redirect);
    if (session.status !== "completed") throw new Error(`the run ${session.status}: ${session.error}`);
    await visit("run-done", `${base}/runs/${redirect}`, () => page.getByRole("link", { name: "View result" }).waitFor());
  });

  await step("result tabs", async () => {
    for (const tab of ["findings", "checks", "matrix", "changes", "environment"]) {
      await visit(`result-${tab}`, `${base}/runs/${redirect}/result?tab=${tab}`, () => page.getByRole("tabpanel").waitFor());
    }
  });

  await step("finding and replay", () => replay(redirect));

  await step("report downloads", () => reports(redirect, "/tools/go"));

  await step("run again and compare", async () => {
    await page.goto(`${base}/runs/${redirect}/result`);
    await page.getByRole("button", { name: "Run again" }).click();
    await page.waitForURL((url) => url.pathname.startsWith("/runs/") && !url.pathname.includes(redirect));
    const second = runId();
    sandboxes.add(second);
    await waitForEnd(second);
    await visit("result-changes-second", `${base}/runs/${second}/result?tab=changes`, () => page.getByRole("tabpanel").waitFor());
  });

  await step("inconclusive run", async () => {
    const id = await startRun(upload, "GET /v2/files/:id");
    await waitForEnd(id);
    await shot("run-inconclusive");
    await visit("result-inconclusive", `${base}/runs/${id}/result`, () => page.getByRole("tabpanel").waitFor());
  });

  await step("a request that works", async () => {
    const gate = await importFolder(gatedApp());
    const first = await startRun(gate, "GET /gate");
    await waitForEnd(first);
    await page.goto(`${base}/runs/${first}/result`);
    await page.getByRole("button", { name: "Give a request that works" }).click();
    const dialog = page.getByRole("dialog", { name: "A request that works" });
    await dialog.getByLabel("code", { exact: true }).fill(GATE_CODE);
    await shot("request-form");
    await dialog.getByRole("button", { name: "Save and test again" }).click();
    await page.waitForURL((url) => url.pathname.startsWith("/runs/") && !url.pathname.includes(first), { timeout: 60_000 });
    const second = runId();
    sandboxes.add(second);
    await waitForEnd(second);
    const reflected = async (id) => (await api("GET", `/sessions/${id}/result`)).findings.some((f) => f.source === "dynamic" && f.param === "label");
    if (await reflected(first)) throw new Error("the refused run already proved the flaw: the value was not needed");
    if (!(await reflected(second))) throw new Error("with a request that works, the flaw behind the guard was still not found");
    await page.goto(`${base}/runs/${second}/result`);
    await shot("request-worked");
  });

  await step("command palette", async () => {
    await page.goto(base);
    await page.keyboard.press("Control+K");
    await page.getByRole("combobox").fill("users");
    await shot("palette");
    await page.keyboard.press("Escape");
  });

  await step("kill switch", async () => {
    const id = await startRun(vuln, "GET /users/search");
    await page.getByRole("button", { name: "Kill switch", exact: true }).click();
    await shot("kill-ask");
    await page.getByRole("button", { name: "Engage kill switch" }).click();
    await page.getByText("Kill switch engaged.").waitFor();
    const session = await waitForEnd(id);
    if (session.status !== "cancelled") problems.push(`the run under the kill switch ended as ${session.status}`);
    await shot("kill-engaged-run");
    await page.goto(endpointUrl(vuln, "GET /tools/go"));
    await page.getByRole("button", { name: "Start test" }).waitFor();
    if (await page.getByRole("button", { name: "Start test" }).isEnabled()) problems.push("a test can be started while the kill switch is engaged");
    await shot("kill-engaged-endpoint");
    await page.getByRole("button", { name: /Kill switch engaged|Engaged/ }).click();
    await page.getByRole("button", { name: "Release kill switch" }).click();
    await page.getByText("Kill switch engaged.").waitFor({ state: "detached" });
    const left = leftovers(id);
    if (left) problems.push(`left behind after the kill switch: ${left}`);
  });

  await step("lists and audit log", async () => {
    await visit("overview", base, heading("Overview"));
    await visit("projects", `${base}/projects`, heading("Projects"));
    await visit("findings", `${base}/findings`, () => page.getByRole("button", { name: /^High \d/ }).waitFor());
    await visit("history", `${base}/history`, heading("History"));
    await visit("audit", `${base}/audit`, () => page.locator("table.data tbody tr").first().waitFor());
    await visit("audit-refused", `${base}/audit?refused=true`, heading("Audit log"));
    notes.push(`audit log lines: ${(await api("GET", "/audit?limit=500")).length}`);
  });

  if (large) {
    await step("large project", async () => {
      const started = Date.now();
      big = await importFolder(resolve(large));
      notes.push(`large import: ${((Date.now() - started) / 1000).toFixed(1)} s`);
      const project = `${base}/projects/${big}`;
      await visit("large-endpoints", project);
      await visit("large-plate", `${project}?view=plate`);
      const endpoints = await api("GET", `/projects/${big}/endpoints`);
      const picked = endpoints.find((e) => e.id === "GET /rest/products/search") ?? endpoints[0];
      await visit("large-endpoint", endpointUrl(big, picked.id), mapShown);
      await visit("large-overview", base, heading("Overview"));
    });
  }

  await step("phone", phonePass);
  }
} catch (e) {
  problems.push(e.message);
} finally {
  for (const id of sandboxes) {
    const left = leftovers(id);
    if (left) problems.push(`containers or networks left behind by ${id}: ${left}`);
  }
  await browser.close();
  await server.stop();
}

console.log(`\n${pictures} pictures in ${out}`);
for (const note of notes) console.log(`  ${note}`);
console.log(problems.length ? `\nFAILED\n- ${[...new Set(problems)].join("\n- ")}` : "\nOK");
process.exit(problems.length ? 1 : 0);
