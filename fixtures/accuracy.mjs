// Measures the findings on the sample apps against accuracy.json: right, missed, false and
// inconclusive per endpoint, and whether every live finding replays. Needs Docker.
//
//   node fixtures/accuracy.mjs                    every app (long: one sandbox per endpoint and replay)
//   node fixtures/accuracy.mjs try-jwt try-sqlite only these
//   --no-replay                                   leave the replays out
//   --out <file>                                  also write the measurements as JSON
//   --self-check                                  check the judging itself; no server, no Docker
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { finished, leftovers, root, startServer } from "../scripts/server.mjs";

const expected = JSON.parse(readFileSync(join(import.meta.dirname, "accuracy.json"), "utf8"));
delete expected._;
const suites = ["injection", "validation", "authentication", "authorization", "canary", "static"];

const matches = (patterns, rule) => patterns.some((p) => (p.endsWith("*") ? rule.startsWith(p.slice(0, -1)) : p === rule));
// `static` is the check that sums up the source scan, which needs no running app.
const fromSource = (rule) => rule === "static" || rule.startsWith("static.");

/** What one run showed, against what the endpoint should show. */
function judge(want, session, result) {
  const found = result.findings.filter((f) => f.severity !== "info");
  const live = result.checks.filter((c) => !fromSource(c.rule_id));
  const open = live.filter((c) => c.outcome === "inconclusive").map((c) => c.rule_id);
  const completed = session.status === "completed";

  if (want.fails) {
    const clear = !completed && (session.error ?? "").includes(want.fails) && !live.some((c) => c.outcome === "passed");
    return { rows: [{ what: "stops and says why", verdict: clear ? "right" : "missed", by: [] }], wrong: found };
  }

  const flaws = Object.entries(want.flaws ?? {});
  const known = [...flaws.flatMap(([, rules]) => rules), ...(want.also ?? [])];
  const wrong = found.filter((f) => !matches(known, f.rule_id));
  const rows = flaws.map(([what, rules]) => {
    const by = found.filter((f) => matches(rules, f.rule_id)).map((f) => f.rule_id);
    // A rule that only reads the source does not prove that the running app does it.
    const verdict = by.some((r) => !fromSource(r))
      ? "right"
      : by.length
        ? "source only"
        : !completed || open.some((r) => matches(rules, r))
          ? "inconclusive"
          : "missed";
    return { what, verdict, by: [...new Set(by)] };
  });
  // A safe twin is only right when nothing was found and nothing stayed open.
  if (!flaws.length && !wrong.length) {
    const verdict = completed && !open.length ? "right" : "inconclusive";
    rows.push({ what: "nothing to find", verdict, by: completed ? open : [session.status] });
  }
  return { rows, wrong };
}

function selfCheck() {
  const finding = (rule_id, severity = "high") => ({ rule_id, severity });
  const check = (rule_id, outcome) => ({ rule_id, outcome });
  const done = { status: "completed" };
  const one = (want, findings, checks = [], session = done) => judge(want, session, { findings, checks });
  const sql = { flaws: { sql: ["sqli.error-based", "static.sqli"] } };
  const verdicts = (got) => got.rows.map((r) => r.verdict);

  assert.deepEqual(verdicts(one(sql, [finding("sqli.error-based"), finding("static.sqli")])), ["right"]);
  assert.deepEqual(verdicts(one(sql, [finding("static.sqli")])), ["source only"]);
  assert.deepEqual(verdicts(one(sql, [], [check("sqli.error-based", "passed")])), ["missed"]);
  assert.deepEqual(verdicts(one(sql, [], [check("sqli.error-based", "inconclusive")])), ["inconclusive"]);
  assert.deepEqual(verdicts(one(sql, [], [], { status: "failed" })), ["inconclusive"]);
  assert.equal(one(sql, [finding("xss.reflected")]).wrong.length, 1);
  assert.equal(one({ ...sql, also: ["static.secret.*"] }, [finding("static.secret.jwt")]).wrong.length, 0);

  assert.deepEqual(verdicts(one({}, [], [check("xss.reflected", "passed")])), ["right"]);
  assert.deepEqual(verdicts(one({}, [finding("static.missing-security-headers", "info")])), ["right"]);
  assert.deepEqual(verdicts(one({}, [], [check("xss.reflected", "inconclusive")])), ["inconclusive"]);
  assert.deepEqual(verdicts(one({}, [], [], { status: "failed" })), ["inconclusive"]);
  const unsafe = one({}, [finding("xss.reflected")]);
  assert.deepEqual([unsafe.rows.length, unsafe.wrong.length], [0, 1]);

  const crash = { fails: "Cannot find module" };
  const stopped = { status: "failed", error: "Error: Cannot find module './x'" };
  assert.deepEqual(verdicts(one(crash, [], [], stopped)), ["right"]);
  assert.deepEqual(verdicts(one(crash, [], [check("static", "passed")], stopped)), ["right"]);
  assert.deepEqual(verdicts(one(crash, [], [check("xss.reflected", "passed")], stopped)), ["missed"]);
  assert.deepEqual(verdicts(one(crash, [])), ["missed"]);
  console.log("judging: ok");
}

async function measure(apps, replay) {
  const { api, stop } = await startServer();
  const measured = [];
  try {
    if (!(await api("GET", "/health")).docker) throw new Error("Docker is not running");
    for (const app of apps) {
      const project = await api("POST", "/projects", { path: join(root, "fixtures", app) });
      const listed = (await api("GET", `/projects/${project.id}/endpoints`)).map((e) => e.id);
      for (const id of listed.filter((id) => !expected[app][id])) console.log(`${app} ${id}: NOT IN accuracy.json`);
      for (const [endpoint_id, want] of Object.entries(expected[app])) {
        const name = `${app} ${endpoint_id}`;
        if (!listed.includes(endpoint_id)) {
          measured.push({ name, rows: [{ what: "endpoint found by analysis", verdict: "missed", by: [] }], wrong: [], replays: [] });
          console.log(`${name}: the analysis does not list it`);
          continue;
        }
        const started = Date.now();
        let session = await api("POST", "/sessions", { project_id: project.id, endpoint_id, suites });
        while (!finished(session)) {
          await new Promise((r) => setTimeout(r, 500));
          session = await api("GET", `/sessions/${session.id}`);
        }
        const result = await api("GET", `/sessions/${session.id}/result`);
        const { rows, wrong } = judge(want, session, result);
        const replays = [];
        for (const f of replay ? result.findings.filter((f) => f.severity !== "info" && f.source !== "static") : []) {
          const answer = await api("POST", `/findings/${f.id}/replay`).catch((e) => ({ error: e.message }));
          const verdict = answer.reproduced === true ? "confirmed" : answer.reproduced === false ? "said gone" : "not judged";
          replays.push({ rule: f.rule_id, verdict, error: answer.error });
        }
        const left = leftovers(session.id);
        measured.push({
          name,
          rows,
          wrong: wrong.map((f) => ({ rule: f.rule_id, param: f.param, file: f.file, line: f.line })),
          replays,
          seconds: Math.round((Date.now() - started) / 1000),
          left,
        });
        console.log(`${name} (${measured.at(-1).seconds} s${session.status === "completed" ? "" : `, ${session.status}: ${session.error}`})`);
        for (const r of rows) console.log(`  ${r.verdict.padEnd(13)} ${r.what}${r.by.length ? ` [${r.by.join(", ")}]` : ""}`);
        for (const f of wrong) console.log(`  FALSE         ${f.rule_id} (${f.param ?? ""} ${f.file ?? ""}:${f.line ?? ""})`);
        for (const r of replays) console.log(`  replay        ${r.rule}: ${r.verdict}${r.error ? ` (${r.error})` : ""}`);
        if (left) console.log(`  LEFT BEHIND   ${left}`);
      }
      await api("DELETE", `/projects/${project.id}`);
    }
  } finally {
    await stop();
  }
  return measured;
}

const args = process.argv.slice(2);
if (args.includes("--self-check")) {
  selfCheck();
  process.exit(0);
}
const at = args.indexOf("--out");
const out = at < 0 ? null : args.splice(at, 2)[1];
const replay = !args.includes("--no-replay");
const apps = args.filter((a) => a !== "--no-replay");
for (const app of apps) if (!expected[app]) throw new Error(`no expectations for ${app}; known: ${Object.keys(expected).join(", ")}`);

const measured = await measure(apps.length ? apps : Object.keys(expected), replay);
const count = (list) => list.reduce((n, v) => ({ ...n, [v]: (n[v] ?? 0) + 1 }), {});
const totals = {
  endpoints: measured.length,
  expectations: count(measured.flatMap((m) => m.rows.map((r) => r.verdict))),
  false_findings: measured.reduce((n, m) => n + m.wrong.length, 0),
  replays: count(measured.flatMap((m) => m.replays.map((r) => r.verdict))),
  left_behind: measured.filter((m) => m.left).length,
};
console.log(`\n${JSON.stringify(totals)}`);
if (out) writeFileSync(out, `${JSON.stringify({ totals, measured }, null, 2)}\n`);
// Inconclusive is reported, not failed: it is an honest answer. A wrong one fails.
process.exit(totals.false_findings || totals.expectations.missed || totals.replays["said gone"] || totals.left_behind ? 1 : 0);
