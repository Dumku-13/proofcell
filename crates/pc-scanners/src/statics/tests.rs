//! Each case is a tiny project: a flow that must be found, or a safe form that
//! must not be.

use super::*;

fn scan(files: &[(&str, &str)]) -> Vec<Finding> {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let full = dir.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert!(
        scan.skipped.is_empty(),
        "unexpected skip: {:?}",
        scan.skipped
    );
    scan.findings
        .into_iter()
        .filter(|f| f.rule_id != "static.missing-security-headers")
        .collect()
}

fn rules(body: &str) -> Vec<String> {
    let source = format!(
        r#"const express = require("express");
const fs = require("node:fs");
const path = require("node:path");
const cp = require("node:child_process");
const db = require("./db");
const app = express();
app.post("/x/:id", async (req, res) => {{
{body}
}});
"#
    );
    let mut ids: Vec<String> = scan(&[("app.js", &source), ("db.js", "module.exports = {};")])
        .into_iter()
        .map(|f| f.rule_id)
        .filter(|r| r != "static.dangerous-call")
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

#[track_caller]
fn found(body: &str, rule: &str) {
    assert_eq!(rules(body), [rule], "should report: {body}");
}

#[track_caller]
fn quiet(body: &str) {
    assert_eq!(rules(body), Vec::<String>::new(), "should be quiet: {body}");
}

#[test]
fn sql() {
    found(
        r#"const { name } = req.body; let q = "SELECT * FROM u WHERE n='"; q += name; db.query(q + "'");"#,
        "static.sqli",
    );
    found(
        r#"db.prepare(`SELECT * FROM u WHERE id = ${req.params.id}`).get();"#,
        "static.sqli",
    );
    quiet(r#"db.query("SELECT * FROM u WHERE id = ?", [req.params.id]);"#);
    quiet(r#"db.query(`SELECT * FROM u WHERE id = ${Number(req.params.id)}`);"#);
    quiet(
        r#"const id = req.query.id; if (!/^\d+$/.test(id)) return res.sendStatus(400); db.query("SELECT * FROM u WHERE id=" + id);"#,
    );
    quiet(
        r#"const sort = req.query.sort; const col = ["name","age"].includes(sort) ? sort : "name"; db.query("SELECT * FROM u ORDER BY " + col);"#,
    );
    quiet(r#"await db.query(sql`SELECT * FROM u WHERE id = ${req.params.id}`);"#);
}

#[test]
fn commands() {
    found(
        r#"cp.exec("ping -c 1 " + req.body.host);"#,
        "static.command-injection",
    );
    found(
        r#"const { exec } = require("child_process"); exec(`ls ${req.query.d}`);"#,
        "static.command-injection",
    );
    found(
        r#"cp.spawn("sh", ["-c", "ls " + req.query.d]);"#,
        "static.command-injection",
    );
    quiet(r#"cp.execFile("ping", ["-c", "1", req.body.host]);"#);
    quiet(
        r#"const h = req.body.host; if (typeof h !== "string" || !/^[a-z0-9.-]+$/.test(h)) return; cp.exec("ping " + h);"#,
    );
    quiet(r#"/x/.exec(req.query.s);"#);
}

#[test]
fn code_and_require() {
    found(r#"eval(req.body.expr);"#, "static.code-injection");
    found(
        r#"const f = new Function("a", "return " + req.body.expr); f(1);"#,
        "static.code-injection",
    );
    found(
        r#"require("./plugins/" + req.query.name);"#,
        "static.dynamic-require",
    );
    found(
        r#"const r = new RegExp(req.query.q);"#,
        "static.regex-injection",
    );
    quiet(r#"const r = new RegExp(req.query.q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));"#);
    quiet(r#"JSON.parse(req.body.text);"#);
    // Object.keys()/values() conservatively carry the object's own taint,
    // deliberately: see the long comment on this in calls.rs. A fixture
    // that builds new Function's parameter names this way (templates.js)
    // is given a genuinely different, safe renderer instead of asking the
    // taint engine to tell this case apart from a spread of req.body.
    found(
        r#"const data = { name: req.query.name };
        const fn = new Function(...Object.keys(data), "return 1;");
        fn(...Object.values(data));"#,
        "static.code-injection",
    );
    found(
        r#"db.query(Object.keys(req.body).join(","));"#,
        "static.sqli",
    );
}

#[test]
fn paths() {
    found(
        r#"fs.readFile(path.join(__dirname, req.query.f), () => {});"#,
        "static.path-traversal",
    );
    found(r#"res.sendFile(req.query.f);"#, "static.path-traversal");
    quiet(r#"fs.readFile(path.join(__dirname, path.basename(req.query.f)), () => {});"#);
    quiet(r#"res.sendFile(req.query.f, { root: __dirname });"#);
    quiet(
        r#"const full = path.resolve("/srv", req.query.f); if (!full.startsWith("/srv/")) return res.sendStatus(403); fs.readFileSync(full);"#,
    );
}

#[test]
fn html() {
    found(r#"res.send("<p>" + req.query.n + "</p>");"#, "static.xss");
    found(
        r#"const n = req.query.n || "x"; res.status(200).send(`<b>${n}</b>`);"#,
        "static.xss",
    );
    quiet(r#"res.json({ n: req.query.n });"#);
    quiet(r#"res.send({ n: req.query.n });"#);
    quiet(r#"res.send(req.body);"#);
    quiet(r#"res.type("text/plain").send("hi " + req.query.n);"#);
    quiet(r#"res.setHeader("Content-Type", "application/json"); res.end(req.query.n);"#);
    quiet(
        r#"const n = String(req.query.n).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`); res.send(`<b>${n}</b>`);"#,
    );
}

#[test]
fn redirects_requests_and_headers() {
    found(r#"res.redirect(req.query.to);"#, "static.open-redirect");
    found(
        r#"res.redirect(302, `${req.query.to}/home`);"#,
        "static.open-redirect",
    );
    quiet(r#"res.redirect("/users/" + req.params.id);"#);
    for backslash in [r#"t.includes("\\")"#, r#"t.startsWith("/\\")"#] {
        quiet(&format!(
            r#"const t = String(req.query.to); if (!t.startsWith("/") || t.startsWith("//") || {backslash}) return res.redirect("/"); res.redirect(t);"#
        ));
    }
    // `/\host` passes this check, and browsers take it for `//host`.
    found(
        r#"const t = String(req.query.to); if (!t.startsWith("/") || t.startsWith("//")) return res.redirect("/"); res.redirect(t);"#,
        "static.open-redirect",
    );
    found(r#"await fetch(req.body.url);"#, "static.ssrf");
    quiet(r#"await fetch(`https://api.internal/v1/users/${req.params.id}`);"#);
    quiet(
        r#"const u = new URL(req.body.url); if (u.hostname !== "api.example.com") return res.sendStatus(400); await fetch(u);"#,
    );
    found(
        r#"res.setHeader("Set-Cookie", "t=" + req.query.t);"#,
        "static.header-injection",
    );
    quiet(r#"res.setHeader("Set-Cookie", "t=" + encodeURIComponent(req.query.t));"#);
}

#[test]
fn nosql() {
    found(
        r#"await db.users.findOne({ name: req.body.name, pin: req.body.pin });"#,
        "static.nosqli",
    );
    found(r#"await Users.find(req.body);"#, "static.nosqli");
    quiet(r#"await Users.findOne({ name: String(req.body.name) });"#);
    quiet(r#"await Users.findOne({ _id: req.params.id });"#);
    quiet(r#"const list = [1]; list.find((x) => x === req.body.id);"#);
    // Sequelize's and TypeORM's own `{ where: {...} }` convention: SQL, not
    // a MongoDB-style operator object, regardless of whether a string
    // operator like `$ne` would ever reach it -- a SQL ORM compares it as
    // a plain string or rejects it by the column's type.
    quiet(
        r#"await AddressModel.findOne({ where: { id: req.params.id, UserId: req.body.UserId } });"#,
    );
    quiet(r#"await UserModel.findOne({ where: { id: req.body.id, role: "admin" } });"#);
    // A `$`-prefixed key sitting next to `where` is not a shape either
    // ORM's own options object has: kept flagged rather than trusting the
    // `where` key alone, since this scanner cannot yet trace the call's
    // receiver back to confirm it really is a SQL ORM model.
    found(
        r#"await Model.findOne({ where: { id: 1 }, $where: req.body.x });"#,
        "static.nosqli",
    );
}

#[test]
fn nosql_is_quiet_in_a_file_that_imports_a_sql_only_query_builder() {
    // Even without a `where` key (e.g. a primary-key lookup), find/findOne
    // on a model from a SQL-only query builder (no official MongoDB
    // connector, unlike Sequelize's and TypeORM's own) is that builder's
    // own API.
    quiet(
        r#"const knex = require("knex")({ client: "pg" });
await knex("users").find(req.query);"#,
    );
    // Not exempt when the file also imports a MongoDB-style driver: the
    // two models are not necessarily the same one, and this scanner
    // cannot yet trace a call's receiver back to which import defined it.
    found(
        r#"const knex = require("knex")({ client: "pg" });
const mongoose = require("mongoose");
await Other.find(req.body);"#,
        "static.nosqli",
    );
}

#[test]
fn nosql_without_a_where_key_still_flags_sequelize_and_typeorm_files() {
    // Sequelize and TypeORM both have their own MongoDB connector, so
    // unlike knex they are not exempt file-wide: only their own `where`
    // convention (checked in `nosql`) is trusted, and only a call that
    // actually uses it. `AddressModel` stands in for a local class
    // extending `Model` the same way an app's own model file would --
    // calling `.findOne` directly on the package's own import, as these
    // two otherwise would, takes a different path entirely in `calls.rs`,
    // one this check does not run on either.
    found(
        r#"const { Model } = require("sequelize");
const AddressModel = {};
await AddressModel.findOne(req.body);"#,
        "static.nosqli",
    );
    found(
        r#"const { getRepository } = require("typeorm");
const AddressModel = {};
await AddressModel.find(req.query);"#,
        "static.nosqli",
    );
}

#[test]
fn nosql_where_key_is_not_trusted_in_a_prisma_file() {
    // Prisma uses the same `where: {...}` convention as Sequelize and
    // TypeORM, but can itself target MongoDB, where it can matter.
    found(
        r#"const { PrismaClient } = require("@prisma/client");
await prisma.user.findMany({ where: { token: req.body.token } });"#,
        "static.nosqli",
    );
}

#[test]
fn follows_functions_and_imports_across_files() {
    let findings = scan(&[
        (
            "routes/users.js",
            r#"const { findUser } = require("../services/users");
const router = require("express").Router();
router.get("/u", (req, res) => { findUser(req.query.name); });
module.exports = router;"#,
        ),
        (
            "services/users.js",
            r#"const repo = require("../repo");
function where(name) { return "name = '" + name + "'"; }
exports.findUser = (name) => repo.run(where(name));"#,
        ),
        (
            "repo.js",
            r#"const db = require("./db");
module.exports = { run(clause) { return db.query(`SELECT * FROM users WHERE ${clause}`); } };"#,
        ),
        ("db.js", "module.exports = {};"),
    ]);
    let sql: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.rule_id == "static.sqli")
        .collect();
    assert_eq!(sql.len(), 1, "{findings:#?}");
    let trace = &sql[0].evidence.trace;
    assert_eq!(sql[0].file.as_deref(), Some("repo.js"));
    assert_eq!(sql[0].param.as_deref(), Some("name"));
    assert_eq!(trace.first().unwrap().file, "routes/users.js");
    assert!(
        trace.iter().any(|s| s.file == "services/users.js"),
        "{trace:#?}"
    );
}

#[test]
fn follows_esm_typescript_and_named_handlers() {
    let findings = scan(&[
        (
            "src/routes.ts",
            r#"import { Router } from "express";
import { search } from "./handlers";
export const router = Router();
router.get("/s", search);"#,
        ),
        (
            "src/handlers.ts",
            r#"import { exec } from "node:child_process";
import type { Request, Response } from "express";
export async function search(req: Request, res: Response): Promise<void> {
  const term = req.query.term as string;
  exec(`grep ${term} log.txt`);
}"#,
        ),
    ]);
    assert_eq!(findings.len(), 1, "{findings:#?}");
    assert_eq!(findings[0].rule_id, "static.command-injection");
    assert_eq!(findings[0].line, Some(5));
}

#[test]
fn weak_configuration() {
    let ids = |source: &str| -> Vec<String> {
        scan(&[("a.js", source)])
            .into_iter()
            .map(|f| f.rule_id)
            .collect()
    };
    assert_eq!(
        ids(r#"new https.Agent({ rejectUnauthorized: false });"#),
        ["static.tls-verification-disabled"]
    );
    assert_eq!(
        ids(r#"const resetToken = Math.random().toString(36);"#),
        ["static.insecure-random"]
    );
    assert!(ids(r#"const delay = Math.random() * 100;"#).is_empty());
    assert_eq!(
        ids(r#"const passwordHash = crypto.createHash("md5").update(password).digest("hex");"#),
        ["static.weak-password-hash"]
    );
    assert!(ids(r#"const etag = crypto.createHash("md5").update(body).digest("hex");"#).is_empty());
    assert_eq!(
        ids(r#"res.cookie("session", id);"#),
        ["static.insecure-cookie"]
    );
    assert!(ids(r#"res.cookie("session", id, { httpOnly: true, secure: true });"#).is_empty());
    assert!(ids(r#"res.cookie("theme", "dark");"#).is_empty());
    assert_eq!(
        ids(r#"app.use(cors({ origin: true, credentials: true }));"#),
        ["static.cors-credentials"]
    );
    assert!(ids(r#"app.use(cors({ origin: "*" }));"#).is_empty());
    assert_eq!(
        ids(r#"jwt.sign(claims, "s3cr3t");"#),
        ["static.jwt-literal-secret"]
    );
    assert!(ids(r#"jwt.verify(token, process.env.KEY, { algorithms: ["HS256"] });"#).is_empty());
}

/// A `verify` elsewhere in the file says nothing about the token this one only decodes.
#[test]
fn jwt_decode_is_judged_by_the_function_it_is_in() {
    let not_verified = ["static.jwt-not-verified"];
    let ids = |source: &str| -> Vec<String> {
        let found = scan(&[("a.js", source)]).into_iter();
        found.map(|f| f.rule_id).collect()
    };
    assert_eq!(
        ids(
            r#"function weak(req) { return jwt.decode(req.headers.authorization); }
function strong(req) { return jwt.verify(req.headers.authorization, KEY); }"#
        ),
        not_verified
    );
    assert_eq!(
        ids(
            r#"app.get("/a", (req, res) => res.json(jwt.decode(req.query.t)));
app.get("/b", (req, res) => res.json(jwt.verify(req.query.t, KEY)));"#
        ),
        not_verified
    );
    // Read first to choose the key, then verified.
    for fine in [
        r#"function f(t) { const d = jwt.decode(t); return jwt.verify(t, keys[d.iss]); }"#,
        r#"function f(t, done) { const d = jwt.decode(t); load(d, (key) => done(jwt.verify(t, key))); }"#,
        r#"const kid = (t) => jwt.decode(t, { complete: true }).header.kid;
const check = (t) => jwt.verify(t, keys[kid(t)]);"#,
    ] {
        assert!(ids(fine).is_empty(), "{fine}");
    }
}

#[test]
fn jwt_literal_secret_is_masked_in_evidence() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("auth.js"),
        r#"const jwt = require("jsonwebtoken");
jwt.sign({ id: 1 }, "s3cr3t-signing-key-not-real");"#,
    )
    .unwrap();
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    let found = scan
        .findings
        .iter()
        .find(|f| f.rule_id == "static.jwt-literal-secret")
        .expect("expected a jwt-literal-secret finding");
    let trace = found
        .evidence
        .trace
        .first()
        .expect("finding should carry a trace line");
    assert!(
        !trace.code.contains("s3cr3t-signing-key-not-real"),
        "secret leaked into evidence: {}",
        trace.code
    );
    assert!(trace.code.contains("jwt.sign"), "{}", trace.code);
}

#[test]
fn unreadable_and_invalid_utf8_files_are_skipped_not_silently_dropped() {
    let dir = tempfile::tempdir().unwrap();
    // Invalid UTF-8: a lone continuation byte is never silently discarded.
    std::fs::write(
        dir.path().join("bad.js"),
        [b'c', b'o', b'n', b's', b't', b' ', b'x', 0xFF, b';'],
    )
    .unwrap();
    std::fs::write(
        dir.path().join("good.js"),
        r#"require("fs").readFile(require("express")().get("/x", (req, res) => req.query.f));"#,
    )
    .unwrap();
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert!(scan.files_read.contains(&"good.js".to_owned()));
    // The bad file is either decoded lossily and read, or explicitly skipped
    // with a reason -- never silently vanished, which would read as a pass.
    assert!(
        scan.files_read.contains(&"bad.js".to_owned())
            || scan.skipped.iter().any(|(f, _)| f == "bad.js"),
        "bad.js neither read nor skipped: {:?} / {:?}",
        scan.files_read,
        scan.skipped
    );
}

#[test]
fn deeply_nested_source_is_bounded_not_a_stack_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let open = "(".repeat(4000);
    let close = ")".repeat(4000);
    std::fs::write(
        dir.path().join("deep.js"),
        format!(
            r#"require("express")().get("/x", (req, res) => {{
    require("node:child_process").exec({open}req.query.cmd{close});
}});"#
        ),
    )
    .unwrap();
    // Must return, not crash the process, and must say the file was not
    // fully analyzed rather than silently reading as a clean pass.
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert!(
        scan.skipped.iter().any(|(f, _)| f == "deep.js"),
        "expected deep.js to be reported as not fully analyzed: {:?}",
        scan.skipped
    );
}

#[test]
fn literal_concatenation_is_bounded_not_exponential() {
    let dir = tempfile::tempdir().unwrap();
    let mut body = String::from("let a = \"x\";\n");
    for _ in 0..60 {
        body.push_str("a = a + a;\n");
    }
    body.push_str(r#"require("node:fs").writeFileSync("/tmp/out", a);"#);
    std::fs::write(dir.path().join("grow.js"), &body).unwrap();
    // 2^60 characters would never finish (or fit in memory) if concatenation
    // of two plain literals were not capped like every other taint text is.
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert!(scan.files_read.contains(&"grow.js".to_owned()));
}

#[test]
fn a_call_that_overflows_the_depth_budget_is_reported_not_memoized_as_clean() {
    // A chain of calls deeper than MAX_DEPTH, ending in a sink. The first
    // call into the chain must not come back as "clean" and get cached that
    // way for use elsewhere: the file must show up as not fully analyzed.
    let mut chain = String::new();
    for n in 0..30 {
        chain.push_str(&format!("function f{n}(x) {{ return f{}(x); }}\n", n + 1));
    }
    chain.push_str("function f30(x) { require(\"node:child_process\").exec(x); }\n");
    chain.push_str(r#"require("express")().get("/x", (req, res) => { f0(req.query.cmd); });"#);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("chain.js"), &chain).unwrap();
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert!(
        scan.skipped.iter().any(|(f, _)| f == "chain.js"),
        "expected chain.js to be reported as not fully analyzed: {:?}",
        scan.skipped
    );
}

#[test]
fn an_oversized_config_file_is_skipped_with_a_reason_not_silently_dropped() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("app.js"), "require('express')();").unwrap();
    std::fs::write(
        dir.path().join("huge.json"),
        format!("{{\"a\":\"{}\"}}", "x".repeat(600_000)),
    )
    .unwrap();
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert!(
        scan.skipped
            .iter()
            .any(|(f, reason)| f == "huge.json" && reason.contains("512")),
        "expected huge.json to be reported as skipped: {:?}",
        scan.skipped
    );
}

#[test]
fn a_utf16_config_file_is_skipped_not_garbled_into_a_false_pass() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("app.js"), "require('express')();").unwrap();
    // UTF-16LE with a BOM: plain ASCII-looking JSON, but every other byte is 0.
    let key = concat!("sk_", "live_51FixtureOnlyNotARealKey9Qx7");
    let text = format!(r#"{{"token":"{key}"}}"#);
    let mut utf16 = vec![0xFFu8, 0xFE];
    for unit in text.encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(dir.path().join("config.json"), &utf16).unwrap();
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert!(
        scan.skipped
            .iter()
            .any(|(f, reason)| f == "config.json" && reason.contains("UTF-16")),
        "expected config.json to be reported as skipped: {:?}",
        scan.skipped
    );
    assert!(
        scan.findings
            .iter()
            .all(|f| f.file.as_deref() != Some("config.json")),
        "a garbled decode must not quietly pass either: {:?}",
        scan.findings
    );
}

#[test]
fn a_utf16_source_file_is_skipped_not_scanned_as_garbled_utf8() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("app.js"), "require('express')();").unwrap();
    let text =
        r#"app.get("/x", (req, res) => db.query("SELECT * FROM u WHERE y=" + req.query.q));"#;
    let mut utf16 = vec![0xFFu8, 0xFE];
    for unit in text.encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(dir.path().join("routes.js"), &utf16).unwrap();
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert!(
        scan.skipped
            .iter()
            .any(|(f, reason)| f == "routes.js" && reason.contains("UTF-16")),
        "expected routes.js to be reported as skipped: {:?}",
        scan.skipped
    );
    assert!(
        !scan.files_read.contains(&"routes.js".to_owned()),
        "a UTF-16 file must not also be listed as read"
    );
}

#[test]
fn config_scan_on_a_large_file_stays_fast() {
    // config::scan() used to call SourceFile::line_text for every node it
    // visited, not only the rare one that becomes a finding; line_text
    // itself rescans from the start of the file each call, so a large file
    // made the whole walk quadratic in its size. Compares two sizes, because the time
    // itself depends on how busy the machine is: four times the lines take about four
    // times as long, and took sixteen times as long before.
    let scan = |lines: usize| {
        let body: String = (0..lines)
            .map(|i| format!("const o{i} = {{ a: {i}, b: 'x', c: {{ nested: {i} }} }};\n"))
            .collect();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("big.js"), body).unwrap();
        let start = std::time::Instant::now();
        let scan = run_static(dir.path(), Uuid::nil()).unwrap();
        assert!(scan.skipped.is_empty(), "{:?}", scan.skipped);
        start.elapsed()
    };
    // Something else may slow down one of them, but hardly every time.
    assert!(
        (0..4).any(|_| scan(4000) < scan(1000) * 9),
        "config::scan should stay roughly linear in file size"
    );
}

#[test]
fn a_finding_in_a_test_file_is_kept_at_info_with_the_reason_noted() {
    let findings = scan(&[(
        "test/api/login.test.ts",
        r#"app.post("/x", (req, res) => db.query("SELECT * FROM u WHERE y=" + req.query.q));"#,
    )]);
    let found = findings
        .iter()
        .find(|f| f.rule_id == "static.sqli")
        .expect("expected a static.sqli finding in the test file");
    assert_eq!(found.severity, Severity::Info);
    assert!(
        found.description.contains("test file"),
        "description should name the reason: {:?}",
        found.description
    );
}

#[test]
fn repeats_of_one_rule_in_a_non_code_file_collapse_to_one() {
    let findings = scan(&[
        ("app.js", r#"require("express")().listen(3000);"#),
        (
            "config.yml",
            "password: \"aB3!xZ9pLk\"\npassword: \"qR7#mN2wTy\"\npassword: \"zX5@vC8uHb\"\n",
        ),
    ]);
    let matches: Vec<_> = findings
        .iter()
        .filter(|f| {
            f.rule_id == "static.secret.assignment" && f.file.as_deref() == Some("config.yml")
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "three matches in one non-code file should collapse to one: {matches:?}"
    );
    let merged = matches[0];
    assert!(
        merged.description.contains('3')
            && merged.description.to_ascii_lowercase().contains("found"),
        "description should name the count: {:?}",
        merged.description
    );
    assert_eq!(
        merged.evidence.trace.len(),
        3,
        "nothing dropped: all three originals should still be in the trace"
    );
}

#[test]
fn is_test_file_matches_every_named_pattern() {
    for path in [
        "test/api/foo.js",
        "tests/foo.js",
        "__tests__/foo.js",
        "src/foo.spec.ts",
        "src/foo.test.ts",
        "test/cypress/e2e/foo.spec.ts",
        "cypress/support/foo.ts",
    ] {
        assert!(is_test_file(path), "{path} should be a test file");
    }
    for path in ["routes/login.ts", "lib/insecurity.ts", "server.ts"] {
        assert!(!is_test_file(path), "{path} should not be a test file");
    }
}

#[test]
fn collapsed_findings_of_different_secret_kinds_stay_apart() {
    // Both static.secret.token, but one AWS key and one GitHub token --
    // merging them under one title would hide that there are two
    // different kinds of credential here, not one repeated twice.
    let findings = scan(&[
        ("app.js", r#"require("express")().listen(3000);"#),
        (
            "config.yml",
            concat!(
                "aws: AKIA",
                "ABCDEFGHIJKLMNOP\ngh: ghp",
                "_abcdefghijklmnopqrstuvwxyz0123456789\n"
            ),
        ),
    ]);
    let matches: Vec<_> = findings
        .iter()
        .filter(|f| f.rule_id == "static.secret.token" && f.file.as_deref() == Some("config.yml"))
        .collect();
    assert_eq!(
        matches.len(),
        2,
        "an AWS key and a GitHub token must not merge into one finding: {matches:?}"
    );
    assert_ne!(matches[0].title, matches[1].title);
}

/// Fingerprints of the hard-coded credentials in one `users.yml`.
fn credentials_in(users: &str) -> Vec<String> {
    scan(&[
        ("app.js", r#"require("express")().listen(3000);"#),
        ("users.yml", users),
    ])
    .into_iter()
    .filter(|f| f.rule_id == "static.secret.assignment")
    .map(|f| f.fingerprint)
    .collect()
}

#[test]
fn a_merged_finding_keeps_its_identity_until_the_last_member_is_gone() {
    let three = credentials_in(
        "password: \"aB3!xZ9pLk\"\npassword: \"qR7#mN2wTy\"\npassword: \"zX5@vC8uHb\"\n",
    );
    assert_eq!(three.len(), 1);
    // A comparison would call a changed identity "fixed", with secrets still there.
    let two = credentials_in("password: \"aB3!xZ9pLk\"\npassword: \"qR7#mN2wTy\"\n");
    let one = credentials_in("password: \"aB3!xZ9pLk\"\n");
    let moved = credentials_in(
        "# a comment\n\npassword: \"aB3!xZ9pLk\"\npassword: \"qR7#mN2wTy\"\npassword: \"zX5@vC8uHb\"\n",
    );
    assert_eq!(three, two, "one of three removed: still open");
    assert_eq!(three, one, "two of three removed: still open");
    assert_eq!(three, moved, "only the lines moved");
    assert!(credentials_in("password: from-env\n").is_empty());
}

#[test]
fn differently_named_secrets_in_one_file_are_fixed_one_by_one() {
    let before = credentials_in("password: \"aB3!xZ9pLk\"\ntoken: \"qR7#mN2wTy\"\n");
    let after = credentials_in("password: \"aB3!xZ9pLk\"\nsecret: \"different!9Val\"\n");
    assert_eq!((before.len(), after.len()), (2, 2));
    let kept = before.iter().filter(|p| after.contains(p)).count();
    assert_eq!(
        kept, 1,
        "the password stays open, the token is gone, the secret is new"
    );
}

#[test]
fn a_helper_declared_beside_the_routes_is_followed() {
    let app = |helper: &str, sql: &str, args: &str| {
        let source = format!(
            r#"const app = require("express")();
async function main() {{
  const db = await open();
  {helper}
  app.get("/s", (req, res) => {{
    const q = String(req.query.q ?? "");
    res.json(rows({sql}, {args}));
  }});
}}
main();
"#
        );
        let found = scan(&[("app.js", &source)]);
        found.into_iter().map(|f| f.rule_id).collect::<Vec<_>>()
    };
    let declared = "function rows(sql, params) { return db.prepare(sql).all(params); }";
    let arrow = "const rows = (sql, params) => db.prepare(sql).all(params);";
    for helper in [declared, arrow] {
        let built = app(helper, "`SELECT 1 FROM t WHERE a = '${q}'`", "[]");
        assert_eq!(built, ["static.sqli"], "{helper}");
        let bound = app(helper, "'SELECT 1 FROM t WHERE a = ?'", "[q]");
        assert!(bound.is_empty(), "{helper}: {bound:?}");
    }
}

#[test]
fn a_shared_helper_blames_only_the_routes_that_misuse_it() {
    let source = r#"const app = require("express")();
function rows(sql, params) {
  return db.prepare(sql).all(params);
}
app.get("/v1/a", (req, res) => {
  res.json(rows(`SELECT 1 FROM t WHERE a = '${req.query.q}'`, []));
});
app.get("/v1/b", (req, res) => {
  res.json(rows(`SELECT 2 FROM t WHERE a = '${req.query.q}'`, []));
});
app.get("/v2/a", (req, res) => {
  res.json(rows("SELECT 1 FROM t WHERE a = ?", [req.query.q]));
});
"#;
    let found = scan(&[("app.js", source)]);
    let mut routes: Vec<_> = found
        .iter()
        .map(|f| {
            (
                f.rule_id.as_str(),
                f.endpoint_id.as_deref().unwrap(),
                f.line,
            )
        })
        .collect();
    routes.sort();
    let at = |route| ("static.sqli", route, Some(3));
    assert_eq!(routes, [at("GET /v1/a"), at("GET /v1/b")]);
    assert_ne!(found[0].fingerprint, found[1].fingerprint);
}

#[test]
fn a_check_kept_in_a_constant_counts() {
    const CHECK: &str = r#"to.startsWith("/") && !to.startsWith("//") && !to.includes("\\")"#;
    let redirect = "static.open-redirect";
    let code = |rest: &str| format!("let to = String(req.query.to); {rest}");
    quiet(&code(&format!(
        r#"const ok = {CHECK}; res.redirect(ok ? to : "/");"#
    )));
    quiet(&code(&format!(
        r#"const ok = {CHECK}; if (!ok) {{ return res.sendStatus(400); }} res.redirect(to);"#
    )));
    for wrong in [
        // The other way round, half a check, not a constant, and another value after the check.
        format!(r#"const ok = {CHECK}; res.redirect(ok ? "/" : to);"#),
        r#"const ok = to.startsWith("/"); res.redirect(ok ? to : "/");"#.into(),
        format!(r#"let ok = {CHECK}; ok = true; res.redirect(ok ? to : "/");"#),
        format!(r#"const ok = {CHECK}; to = req.query.next; res.redirect(ok ? to : "/");"#),
        format!(
            r#"const ok = {CHECK}; {{ const {{ to }} = req.query; res.redirect(ok ? to : "/"); }}"#
        ),
    ] {
        found(&code(&wrong), redirect);
    }
}

#[test]
fn an_upload_stored_under_the_clients_name_is_reported() {
    let storage = |option: &str| {
        let source = format!(
            r#"const multer = require("multer"); multer({{ storage: multer.diskStorage({{ destination: "up", {option} }}) }});"#
        );
        let found = scan(&[("app.ts", &source)]);
        found
            .iter()
            .any(|f| f.rule_id == "static.upload-client-name")
    };
    for flawed in [
        "filename: (req, file, cb) => cb(null, file.originalname)",
        "filename: function (_, f, done) { done(null, f.originalname); }",
        "filename(req: Request, file: Express.Multer.File, cb: Callback) { cb(null, file.originalname) }",
    ] {
        assert!(storage(flawed), "{flawed}");
    }
    for fine in [
        "filename: (req, file, cb) => cb(null, crypto.randomUUID() + path.extname(file.originalname))",
        "filename: (req, file, cb) => { log(null, file.originalname); cb(null, id()); }",
        "other: (req, file, cb) => cb(null, file.originalname)",
    ] {
        assert!(!storage(fine), "{fine}");
    }
}

#[test]
fn a_redirect_checked_by_looking_for_a_part_of_the_url_is_reported() {
    let server = r#"import express from "express";
import { a, b, c, d } from "./routes";
const app = express();
app.get("/a", a()); app.post("/b", b);
app.get("/c", c);
app.get("/d", d);
"#;
    let list = r#"export const list = new Set(["https://a.example/x"]);
export const partly = (url: string) => { let ok = false; for (const one of list) { ok = ok || url.includes(one); } return ok; };
export const exactly = (url: string) => list.has(url);
"#;
    // Handlers that take the request apart, in a factory and as they are.
    let routes = r#"import * as lib from "./list";
export function a() {
  return ({ query }: Request, res: Response) => {
    if (lib.partly(query.to)) res.redirect(query.to);
  };
}
export const b = async ({ body: { to } }, res) => {
  res.redirect(to);
};
export const c = ({ query }, res) => { if (lib.exactly(query.to)) res.redirect(query.to); };
export const d = ({ query }, other) => { other.redirect(query.to); };
"#;
    let found = scan(&[("app.ts", server), ("list.ts", list), ("routes.ts", routes)]);
    let found: Vec<_> = found
        .iter()
        .map(|f| (f.rule_id.as_str(), f.line, f.endpoint_id.as_deref()))
        .collect();
    // Each belongs to the endpoint whose handler it is in, not to the whole file.
    assert_eq!(
        found,
        [
            ("static.open-redirect", Some(4), Some("GET /a")),
            ("static.open-redirect", Some(8), Some("POST /b")),
        ]
    );
}

#[test]
fn a_name_without_a_separator_stays_in_its_folder() {
    quiet(
        r#"const f = req.query.f; if (!f.includes("/")) res.sendFile(path.resolve("keys/", f));"#,
    );
    found(
        r#"const f = req.query.f; if (!f.includes("~")) res.sendFile(path.resolve("keys/", f));"#,
        "static.path-traversal",
    );
}

#[test]
fn a_join_of_sql_models_is_no_operator_injection() {
    quiet(
        "await Answer.findOne({ include: [{ model: User, where: { email: req.body.email } }] });",
    );
    found(
        "await Answer.findOne({ include: req.body.email });",
        "static.nosqli",
    );
}

#[test]
fn an_unsafe_upload_belongs_to_the_only_route_that_uses_it() {
    let owner = |second: &str| {
        let source = format!(
            r#"const express = require("express"); const multer = require("multer");
const app = express();
const keep = multer({{ storage: multer.diskStorage({{
  filename: (req, file, cb) => cb(null, file.originalname),
}}) }});
const other = multer();
app.post("/a", keep.single("f"), (req, res) => res.end());
app.post("/b", {second}.single("f"), (req, res) => res.end());
"#
        );
        let found = scan(&[("app.js", &source)]);
        let found = found.iter().find(|f| f.rule_id == config::UPLOAD_NAME);
        found.unwrap().endpoint_id.clone()
    };
    assert_eq!(owner("other").as_deref(), Some("POST /a"));
    assert_eq!(owner("keep"), None);
}

/// A check that only some routes run says nothing about the others in the same file.
#[test]
fn an_unverified_token_in_a_middleware_belongs_to_the_routes_that_run_it() {
    let found = scan(&[(
        "app.js",
        r#"const express = require("express"); const jwt = require("jsonwebtoken");
const app = express();
function weak(req, res, next) { req.claims = jwt.decode(req.headers.authorization); next(); }
function strong(req, res, next) { req.claims = jwt.verify(req.headers.authorization, KEY); next(); }
app.get("/v1/a", weak, (req, res) => res.json(req.claims));
app.get("/v1/b", weak, (req, res) => res.json(req.claims));
app.get("/v2/a", strong, (req, res) => res.json(req.claims));
"#,
    )]);
    let found = found
        .iter()
        .filter(|f| f.rule_id == "static.jwt-not-verified");
    let found: Vec<_> = found.collect();
    let owners: Vec<_> = found.iter().map(|f| f.endpoint_id.as_deref()).collect();
    assert_eq!(owners, [Some("GET /v1/a"), Some("GET /v1/b")]);
    assert_ne!(found[0].fingerprint, found[1].fingerprint);
}

/// Where it is not certain which routes run the check, the finding stays with the project.
#[test]
fn an_unverified_token_is_given_to_routes_only_when_that_is_certain() {
    let owners = |files: &[(&str, &str)]| -> Vec<Option<String>> {
        let found = scan(files).into_iter();
        let found = found.filter(|f| f.rule_id == config::JWT_NOT_VERIFIED);
        found.map(|f| f.endpoint_id).collect()
    };
    let app = |routes: &str| {
        format!(
            r#"const express = require("express"); const jwt = require("jsonwebtoken");
const app = express();
{routes}
"#
        )
    };
    let weak = "function requireAuth(req, res, next) { req.claims = jwt.decode(req.headers.authorization); next(); }";
    let route = r#"app.get("/a", requireAuth, (req, res) => res.json(req.claims));"#;

    // Another file has a check of the same name, and that one is safe.
    let one = app(&format!("{weak}\n{route}"));
    let other = app(
        r#"function requireAuth(req, res, next) { req.claims = jwt.verify(req.headers.authorization, KEY); next(); }
app.get("/b", requireAuth, (req, res) => res.json(req.claims));"#,
    );
    assert_eq!(owners(&[("a.js", &one), ("b.js", &other)]), [None]);

    // Also called by another function, or used for more than the routes that name it.
    for more in [
        r#"app.get("/b", (req, res) => requireAuth(req, res, () => res.end()));"#,
        "function twice(req, res, next) { requireAuth(req, res, next); }",
        "app.use(requireAuth);",
        "module.exports = requireAuth;",
    ] {
        let source = app(&format!("{weak}\n{route}\n{more}"));
        assert_eq!(owners(&[("a.js", &source)]), [None], "{more}");
    }

    // The function around the line has no name of its own; a variable inside it is no check.
    let inner = app(r#"const requireAuth = (req) => req;
module.exports.check = (req, res, next) => { const requireAuth = jwt.decode(req.query.t); next(); };
app.get("/a", requireAuth, (req, res) => res.end());"#);
    assert_eq!(owners(&[("a.js", &inner)]), [None]);

    // Defined once, imported by name, and nothing but a route's middleware.
    let auth = format!(
        r#"const jwt = require("jsonwebtoken");
{weak}
module.exports = {{ requireAuth }};"#
    );
    let routes = app(&format!(
        "const {{ requireAuth }} = require(\"./auth\");\n{route}"
    ));
    assert_eq!(
        owners(&[("auth.js", &auth), ("app.js", &routes)]),
        [Some("GET /a".to_owned())]
    );

    let jwt_app = include_str!("../../../../fixtures/try-jwt/server.js");
    assert_eq!(
        owners(&[("server.js", jwt_app)]),
        [
            Some("GET /v1/profile".to_owned()),
            Some("GET /v1/admin/users".to_owned())
        ]
    );
}

#[test]
fn a_secret_one_route_reads_belongs_to_that_route() {
    let owner = |declare: &str, after: &str| {
        let source = format!(
            r#"const express = require("express"); const jwt = require("jsonwebtoken");
const app = express();
{declare}
app.post("/a", (req, res) => res.send(jwt.sign({{}}, KEY_SECRET)));
app.get("/b", (req, res) => res.send("b"));
{after}
"#
        );
        let found = scan(&[("app.js", &source)]);
        let found = found
            .iter()
            .find(|f| f.rule_id.starts_with("static.secret."));
        found.unwrap().endpoint_id.clone()
    };
    let constant = r#"const KEY_SECRET = "dev-signing-value-1";"#;
    assert_eq!(owner(constant, "").as_deref(), Some("POST /a"));
    // Handed on, or read by something that is not a route: every route of the file keeps it.
    for after in [
        "module.exports = { KEY_SECRET };",
        "exports.key = KEY_SECRET;",
        "app.use(check(KEY_SECRET));",
        "export { KEY_SECRET };",
    ] {
        assert_eq!(owner(constant, after), None, "{after}");
    }
    let exported = format!("export {constant}");
    assert_eq!(owner(&exported, ""), None);
}
