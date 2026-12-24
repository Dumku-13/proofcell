//! Which values the analysis finds for an input, over whole projects.

use crate::testing::project;
use pc_core::{Endpoint, ParamLocation};

/// The examples of `name` in an app of one route: `handler` answers `method /x/:id`.
fn found(before: &str, handler: &str, name: &str) -> Vec<String> {
    let app = format!(
        "const express = require('express');\nconst app = express();\n{before}\n\
         app.post('/x/:id', {handler});\napp.listen(3000);\n"
    );
    let dir = project(&[("package.json", "{}"), ("server.js", &app)]);
    of(&crate::list_endpoints(dir.path()).unwrap(), name)
}

fn of(endpoints: &[Endpoint], name: &str) -> Vec<String> {
    let params = endpoints.iter().flat_map(|e| &e.params);
    let param = params.into_iter().find(|p| p.name == name);
    param.map(|p| p.examples.clone()).unwrap_or_default()
}

#[test]
fn values_come_from_what_the_handler_compares_with() {
    let cases = [
        // Refused unless it is one of these.
        (
            "",
            "if (!['asc', 'desc'].includes(req.query.v)) return res.status(400).end();",
            "asc,desc",
        ),
        (
            "const ALL = ['a', 'b'];",
            "if (!ALL.includes(req.body.v)) { throw new Error('no'); }",
            "a,b",
        ),
        (
            "const ALL = new Set(['s', 'm']);",
            "if (!ALL.has(req.body.v)) return res.sendStatus(422);",
            "s,m",
        ),
        (
            "const T = { usd: 1, eur: 2 };",
            "const rate = T[req.query.v];",
            "eur,usd",
        ),
        (
            "const T = { usd: 1 };",
            "if (!(req.query.v in T)) return next(new Error('x'));",
            "usd",
        ),
        (
            "",
            "const all = ['x']; const v = String(req.query.v ?? ''); if (all.indexOf(v) < 0) return; if (!all.includes(v)) return;",
            "x",
        ),
        // A case of its own.
        (
            "",
            "if (req.body.v === 'card') pay(); else if (req.body.v === 'wallet') take();",
            "card,wallet",
        ),
        (
            "",
            "switch (req.body.v) { case 'in': a(); break; case 'out': b(); break; default: res.status(400).end(); }",
            "in,out",
        ),
        (
            "",
            "const { v } = req.body; if (v !== 'yes') return res.status(400).end();",
            "yes",
        ),
        // Defaults, numbers and limits.
        ("", "const { v = 'red' } = req.query;", "red"),
        ("", "const v = Number(req.query.v) || 20;", "20,1"),
        (
            "",
            "const n = parseInt(req.query.v, 10); if (n < 10 || n > 50) return res.status(400).end();",
            "1,10,50",
        ),
        // Texts and patterns.
        (
            "",
            "if (!String(req.query.v ?? '').startsWith('/')) return res.status(400).end();",
            "/",
        ),
        (
            "",
            "if (!/^\\d+$/.test(req.query.v)) return res.status(422).end();",
            "1",
        ),
        (
            "const RE = /^[A-Z]{2}\\d$/;",
            "if (!RE.test(req.body.v)) return res.status(422).end();",
            "AA1",
        ),
        // In a helper.
        (
            "const ok = (to) => to.startsWith('/') && !to.startsWith('//');",
            "if (!ok(req.query.v)) return res.status(400).end();",
            "/",
        ),
    ];
    for (before, code, expected) in cases {
        let handler = format!("(req, res, next) => {{ {code} res.end(); }}");
        assert_eq!(
            found(before, &handler, "v").join(","),
            expected,
            "{before} {code}"
        );
    }
}

#[test]
fn ids_come_from_the_data_they_are_looked_up_in() {
    let users =
        "const users = [{ id: 7, name: 'a', token: 't1' }, { id: 9, name: 'b', token: 't2' }];";
    let find = "(req, res) => res.json(users.find((u) => u.id === Number(req.params.id)))";
    assert_eq!(found(users, find, "id"), ["7", "9", "1"]);
    let find = "(req, res) => { const id = +req.params.id; res.json(users.filter(({ id: i, name }) => name === req.body.n)); }";
    assert_eq!(found(users, find, "n"), ["a", "b"]);
    let map = "const m = new Map([['k1', { a: 1 }], ['k2', {}]]);";
    assert_eq!(
        found(map, "(req, res) => res.json(m.get(req.params.id))", "id"),
        ["k1", "k2"]
    );
}

#[test]
fn what_is_refused_or_secret_is_not_an_example() {
    let cases = [
        (
            "",
            "if (req.body.v === 'root') return res.status(403).end();",
            "v",
        ),
        (
            "",
            "if (['a', 'b'].includes(req.body.v)) throw new Error('blocked');",
            "v",
        ),
        (
            "",
            "if (req.body.v === '' || req.body.v === undefined) return res.end();",
            "v",
        ),
        (
            "",
            "if (req.body.password === 'admin123') return res.end();",
            "password",
        ),
        (
            "",
            "if (req.query.key === 'tRy_H4rd3r') return res.end();",
            "key",
        ),
        (
            "",
            "if (req.get('X-Api-Key') !== 'abc') return res.sendStatus(401);",
            "x-api-key",
        ),
        (
            "const ADMIN_TOKEN = 'letmein';",
            "if (req.body.v === ADMIN_TOKEN) return res.end();",
            "v",
        ),
        (
            "const u = [{ token: 'abc' }];",
            "const f = u.find((x) => x.token === req.body.v);",
            "v",
        ),
        (
            "",
            "if (req.body.v === 'aB3dE6gH9kL2') return res.end();",
            "v",
        ),
        (
            "",
            "if (req.body.v === process.env.THING) return res.end();",
            "v",
        ),
        ("", "if (req.cookies.v === 'abc') return res.end();", "v"),
    ];
    for (before, code, name) in cases {
        let handler = format!("(req, res) => {{ {code} res.end(); }}");
        assert_eq!(
            found(before, &handler, name),
            Vec::<String>::new(),
            "{before} {code}"
        );
    }
}

#[test]
fn validators_name_their_values_across_files() {
    let dir = project(&[
        ("package.json", "{}"),
        (
            "schemas.js",
            "const { z } = require('zod');\nconst Size = z.enum(['s', 'm']);\n\
             const order = z.object({ size: Size, count: z.number().int().min(3).max(9),\n\
             mail: z.string().email(), ship: z.object({ to: z.string().regex(/^[A-Z]{2}$/) }),\n\
             password: z.string().min(8), tags: z.array(z.enum(['q'])) });\nmodule.exports = { order };\n",
        ),
        (
            "server.js",
            "const express = require('express');\nconst Joi = require('joi');\n\
             const { body } = require('express-validator');\nconst { order } = require('./schemas');\n\
             const app = express();\nconst check = (schema) => (req, res, next) => {\n\
             const { error } = schema.validate(req.body); return error ? next(error) : next(); };\n\
             app.post('/zod', (req, res) => { const o = order.parse(req.body);\n\
             res.json([req.body.size, req.body.count, req.body.mail, req.body.ship.to, req.body.password, req.body.tags]); });\n\
             app.post('/joi', check(Joi.object({ kind: Joi.string().valid('car', 'bus').required() })),\n\
             (req, res) => res.json(req.body.kind));\n\
             app.post('/ev', body('role').isIn(['user', 'staff']), [body('age').isInt({ min: 18 })],\n\
             (req, res) => res.json([req.body.role, req.body.age]));\napp.listen(3000);\n",
        ),
    ]);
    let endpoints = crate::list_endpoints(dir.path()).unwrap();
    for (name, expected) in [
        ("size", "s,m"),
        ("count", "3"),
        ("mail", "user@example.com"),
        ("ship.to", "AA"),
        ("password", ""),
        ("tags", ""),
        ("kind", "car,bus"),
        ("role", "user,staff"),
        ("age", "18"),
    ] {
        assert_eq!(of(&endpoints, name).join(","), expected, "{name}");
    }
    let locations: Vec<ParamLocation> = endpoints
        .iter()
        .flat_map(|e| &e.params)
        .map(|p| p.location)
        .collect();
    assert!(locations.iter().all(|l| *l == ParamLocation::Body));
}

#[test]
fn a_long_list_is_cut_and_endless_code_ends() {
    let many: Vec<String> = (0..500).map(|n| format!("'w{n}'")).collect();
    let before = format!("const ALL = [{}];", many.join(","));
    let handler = "(req, res) => { if (!ALL.includes(req.body.v)) return res.status(400).end(); }";
    assert_eq!(found(&before, handler, "v"), ["w0", "w1", "w2", "w3", "w4"]);
    let handler = "(req, res) => { const a = b; const b = a; if (req.body.v === a) res.end(); }";
    assert_eq!(found("", handler, "v"), Vec::<String>::new());
}

/// Runs on a thread of its own, so that code without end fails the test and not the run.
fn within(seconds: u64, work: impl FnOnce() -> Vec<String> + Send + 'static) -> Vec<String> {
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(work()));
    let limit = std::time::Duration::from_secs(seconds);
    wait.recv_timeout(limit).expect("it takes too long")
}

/// What `code` in the handler tells of the input `name`.
fn told(before: &str, code: &str, name: &str) -> Vec<String> {
    let handler = format!("(req, res, next) => {{ {code} res.end(); }}");
    found(before, &handler, name)
}

/// A handler that checks `sort` in the ordinary way after something made to be endless.
const SORT: &str = "if (!['asc', 'desc'].includes(req.query.sort)) return res.status(400).end();";

#[test]
fn a_list_or_schema_inside_itself_ends() {
    let own = format!("const a = [{}];", vec!["a"; 20].join(","));
    let code = format!("{own} if (a.includes(req.query.v)) return res.end();");
    assert!(within(20, move || told("", &code, "v")).is_empty());

    let fields: Vec<String> = (0..20).map(|n| format!("f{n}: s")).collect();
    let schema = format!(
        "const s = z.object({{ {} }}); s.parse(req.body);",
        fields.join(",")
    );
    let zod = "const { z } = require('zod');";
    let read = format!("{schema} res.json(req.body.f1);");
    assert!(within(20, move || told(zod, &read, "f1")).is_empty());

    // The work is shared: once it is used up, the endpoint has no examples at all.
    let both = format!("{schema} {SORT}");
    assert!(within(20, move || told(zod, &both, "sort")).is_empty());
}

#[test]
fn a_pattern_that_repeats_nothing_ends() {
    let code =
        "if (!/^(?:(?:a?){100000}){100000}/.test(req.query.v)) return res.status(400).end();";
    assert!(within(20, move || told("", code, "v")).is_empty());
}

#[test]
fn a_very_long_chain_ends() {
    for links in [200, 20_000] {
        let code = format!(
            "if (req.query.v === a{}) return res.end();",
            ".a".repeat(links)
        );
        assert!(within(30, move || told("const a = {};", &code, "v")).is_empty());
    }
    let terms: Vec<String> = (0..3_000)
        .map(|n| format!("req.query.v === 'a{n}'"))
        .collect();
    let code = format!("if ({}) return res.end();", terms.join(" || "));
    within(30, move || told("", &code, "v"));
}

#[test]
fn a_secret_is_known_by_every_name_it_goes_by() {
    let cases = [
        // More than one, and other words for it.
        (
            "const API_KEYS = ['k-1'];",
            "if (API_KEYS.includes(req.query.v)) use();",
            "v",
        ),
        (
            "const VALID_KEYS = new Set(['k-1']);",
            "if (VALID_KEYS.has(req.query.v)) use();",
            "v",
        ),
        (
            "",
            "if (req.get('x-api-keys') === 'k-1') use();",
            "x-api-keys",
        ),
        ("", "if (req.body.passcode === 'k-1') use();", "passcode"),
        ("", "if (req.body.pw === 'k-1') use();", "pw"),
        ("", "if (req.body.pincode === 'k-1') use();", "pincode"),
        ("", "if (req.body.sessionid === 'k-1') use();", "sessionid"),
        ("", "if (req.body.accesskey === 'k-1') use();", "accesskey"),
        ("", "if (req.body.authkey === 'k-1') use();", "authkey"),
        // The name of the table.
        (
            "const tokens = { abc123: 'alice' };",
            "const who = tokens[req.query.v];",
            "v",
        ),
        (
            "",
            "const tokens = { abc123: 'alice' }; const who = tokens[req.query.v];",
            "v",
        ),
        (
            "const tokens = { abc123: 1 };",
            "if (Object.hasOwn(tokens, req.query.v)) use();",
            "v",
        ),
        (
            "const tokens = { abc123: 1 };",
            "if (req.query.v in tokens) use();",
            "v",
        ),
        (
            "const tokens = new Map([['abc123', 1]]);",
            "const who = tokens.get(req.query.v);",
            "v",
        ),
        (
            "const SECRETS = { a: 'k-1' };",
            "if (Object.values(SECRETS).includes(req.query.v)) use();",
            "v",
        ),
        (
            "const SECRETS = { 'k-1': 1 };",
            "if (Object.keys(SECRETS).includes(req.query.v)) use();",
            "v",
        ),
        (
            "const apiKeys = [{ value: 'k-1' }];",
            "const k = apiKeys.find((x) => x.value === req.query.v);",
            "v",
        ),
        // One name after the other.
        (
            "const ADMIN_TOKEN = 'k-1';",
            "const expected = ADMIN_TOKEN; if (req.query.v === expected) use();",
            "v",
        ),
        (
            "const ADMIN_TOKEN = 'k-1'; const expected = ADMIN_TOKEN;",
            "if (req.query.v === expected) use();",
            "v",
        ),
        (
            "const ADMIN_TOKEN = 'k-1'; const config = { admin: ADMIN_TOKEN };",
            "if (req.query.v === config.admin) use();",
            "v",
        ),
        (
            "const c = { token: 'k-1' }; const { token: x } = c;",
            "if (req.query.v === x) use();",
            "v",
        ),
        (
            "const ADMIN_TOKEN = process.env.T || 'k-1'; const all = ['k-1', 'k-1'];",
            "if (all.includes(req.query.v)) use();",
            "v",
        ),
        (
            "",
            "const token = 'k-1'; const all = [token]; if (all.includes(req.query.v)) use();",
            "v",
        ),
        // The name of what holds the input.
        (
            "",
            "const token = req.query.v; if (token === 'k-1') use();",
            "v",
        ),
        (
            "",
            "const { v: password } = req.query; if (password === 'k-1') use();",
            "v",
        ),
        (
            "const check = (apiKey) => { if (apiKey === 'k-1') use(); };",
            "check(String(req.query.v));",
            "v",
        ),
        // A secret may look like an id.
        (
            "",
            "if (req.query.v === '3f2504e0-4f89-41d3-9a0c-0305e82c3399') use();",
            "v",
        ),
        (
            "const all = ['3f2504e0-4f89-41d3-9a0c-0305e82c3399'];",
            "if (all.includes(req.query.v)) use();",
            "v",
        ),
    ];
    for (before, code, name) in cases {
        assert_eq!(
            told(before, code, name),
            Vec::<String>::new(),
            "{before} {code}"
        );
    }
    // Ids of stored records are what a request needs.
    let id = "3f2504e0-4f89-41d3-9a0c-0305e82c3399";
    let users = format!("const users = [{{ id: '{id}' }}]; const byId = {{ '{id}': 1 }};");
    let code = "const u = users.find((x) => x.id === req.params.id);";
    assert_eq!(told(&users, code, "id"), [id]);
    assert_eq!(told(&users, "const u = byId[req.params.id];", "id"), [id]);
}

#[test]
fn what_opens_a_closed_door_is_not_an_example() {
    let cases = [
        "if (req.query.v !== 'k-1') return res.status(401).end();",
        "if (req.query.v !== 'k-1') return res.sendStatus(403);",
        "if (req.query.v !== 'k-1') { return next(new UnauthorizedError()); }",
        "if (req.query.v === 'k-1') return next(); res.status(401).end();",
        "if (req.query.v === 'k-1') { res.json(1); } else { res.status(403).end(); }",
        "const ok = req.query.v === 'k-1'; if (!ok) return res.status(401).end();",
        "const a = req.query.v === 'k-1'; const ok = a && more; if (!ok) return res.status(401).end();",
        "let ok = false; if (req.query.v === 'k-1') ok = true; if (!ok) return res.status(401).end();",
        "const r = { ok: req.query.v === 'k-1' }; if (!r.ok) return res.status(401).end();",
        "return req.query.v === 'k-1' ? res.json(1) : res.status(403).end();",
        "req.query.v === 'k-1' || res.status(403).end();",
        "if (!['k-1'].includes(req.query.v)) return res.status(401).end();",
        "if (!['k-1'].some((k) => k === req.query.v)) return res.status(401).end();",
        "const all = { 'k-1': 1 }; const who = all[req.query.v]; if (!who) return res.status(401).end();",
        "const all = [{ id: 'k-1' }]; const who = all.find((x) => x.id === req.query.v); if (!who) return res.status(401).end();",
        "if (!/^k-1$/.test(req.query.v)) return res.status(403).end();",
        "switch (req.query.v) { case 'k-1': return next(); default: return res.status(401).end(); }",
        "switch (req.query.v) { case 'k-1': return next(); } res.status(401).end();",
        "if (!known(req.query.v)) return res.status(401).end();",
        "if (!asks(req)) return res.status(401).end();",
    ];
    // None of these refuses the others plainly.
    let lost = [
        "req.isAdmin = req.query.v === 'k-1'; if (!req.isAdmin) return res.status(403).end();",
        "if (req.query.v === 'k-1') { req.isAdmin = true; } if (!req.isAdmin) return res.status(403).end();",
        "const r = z.object({ v: z.enum(['k-1']) }).safeParse(req.query); use(req.query.v); if (!r.success) return res.status(401).end();",
        "const r = Joi.object({ v: Joi.string().valid('k-1') }).validate(req.query); use(req.query.v); if (r.error) return res.status(401).end();",
        "try { const q = z.object({ v: z.enum(['k-1']) }).parse(req.query); use(req.query.v); } catch (e) { return res.status(401).end(); }",
        "try { if (req.query.v !== 'k-1') throw new Error('no'); } catch (e) { return res.status(401).end(); }",
        "const no = () => res.status(401).end(); if (req.query.v === 'k-1') go(); else no();",
        "const s = {}; mark(s, req.query.v === 'k-1'); if (!s.ok) return res.status(401).end();",
        "const s = {}; if (req.query.v === 'k-1') mark(s); if (!s.ok) return res.status(401).end();",
        "const all = [{ id: 'k-1' }]; const who = all.find((x) => x.id === req.query.v); if (who?.id) return next(); res.status(401).end();",
        "const ok = req.query.v === 'k-1'; if (strict && !ok) return res.status(400).end(); req.ok = ok; if (!req.ok) return res.status(401).end();",
    ];
    let helpers = "const { z } = require('zod'); const Joi = require('joi');\n\
         const known = (x) => x === 'k-1'; function asks(req) { return req.query.v === 'k-1'; }";
    for code in cases.into_iter().chain(lost) {
        assert_eq!(told(helpers, code, "v"), Vec::<String>::new(), "{code}");
    }
    // It is the closed door that hides them.
    for code in lost {
        let code = code.replace("401", "400").replace("403", "400");
        assert_eq!(told(helpers, &code, "v"), ["k-1"], "{code}");
    }
    // What is refused plainly, next to a door that something else opens.
    let elsewhere = [
        (
            "if (!req.user) return res.status(401).end(); if (!['a', 'b'].includes(req.query.v)) return res.status(400).end();",
            "a,b",
        ),
        (
            "if (!['a', 'b'].includes(req.query.v)) return res.status(400).end(); if (!req.user) return res.status(403).end();",
            "a,b",
        ),
        (
            "const all = [{ id: 'a' }]; const x = all.find((o) => o.id === req.query.v); if (!x) return res.status(404).end(); if (x.owner !== me) return res.status(403).end();",
            "a",
        ),
        (
            "const all = [{ id: 'a' }]; const x = all.find((o) => o.id === req.query.v); if (!x) return res.status(404).end(); if (!may(req.user, x)) return res.status(403).end(); x.seen = true; res.json(x);",
            "a",
        ),
        (
            "if (!req.user) return res.status(401).end(); const all = [{ id: 'a' }]; res.json(all.find((o) => o.id === req.query.v));",
            "a",
        ),
        (
            "const r = z.object({ v: z.enum(['a', 'b']) }).safeParse(req.query); if (!r.success) return res.status(400).json(r.error); use(req.query.v); if (!may(req.user, r.data)) return res.status(403).end();",
            "a,b",
        ),
        (
            "const r = z.object({ v: z.enum(['a', 'b']) }).safeParse(req.query); use(r); if (!r.success) return res.status(400).json(r.error); if (!req.user) return res.status(403).end(); res.json(req.query.v);",
            "",
        ),
        (
            "if (!req.user) return res.status(401).end(); if (req.query.v !== 'a') return next(new Error('x'));",
            "",
        ),
        (
            "const ok = req.query.v === 'a'; if (!ok) return res.status(400).end(); use(ok); if (!req.user) return res.status(401).end();",
            "",
        ),
    ];
    for (code, expected) in elsewhere {
        let zod = "const { z } = require('zod');";
        assert_eq!(told(zod, code, "v").join(","), expected, "{code}");
    }
}

/// What the chain `written` in front of or as the handler of `POST /x` tells of `name`.
fn chain(written: &str, name: &str) -> Vec<String> {
    let text = format!(
        "const app = require('express')();\n\
         const {{ body, header, validationResult }} = require('express-validator');\n\
         app.post('/x', {written});\napp.listen(3000);"
    );
    let dir = project(&[("package.json", "{}"), ("server.js", &text)]);
    of(&crate::list_endpoints(dir.path()).unwrap(), name)
}

#[test]
fn a_validator_that_opens_a_closed_door_tells_nothing() {
    let read = "res.json(req.get('x-v'))";
    let validator = "header('x-v').equals('k-1')";
    let closed = [
        format!(
            "{validator}, (req, res) => {{ if (!validationResult(req).isEmpty()) return res.status(401).end(); {read}; }}"
        ),
        format!(
            "{validator}, (req, res) => {{ const errors = validationResult(req); if (!errors.isEmpty()) {{ return res.status(403).end(); }} {read}; }}"
        ),
        format!(
            "{validator}, (req, res, next) => {{ if (!validationResult(req).isEmpty()) return res.sendStatus(401); next(); }}, (req, res) => {read}"
        ),
        format!(
            "{validator}, (req, res) => {{ try {{ validationResult(req).throw(); }} catch (e) {{ return res.status(401).end(); }} {read}; }}"
        ),
        format!(
            "{validator}, (req, res, next) => {{ req.errors = validationResult(req); next(); }}, (req, res) => {{ if (!req.errors.isEmpty()) return res.status(401).end(); {read}; }}"
        ),
        // Not to be seen what asks for the outcome.
        format!(
            "{validator}, (req, res) => {{ if (bad(req)) return res.status(401).end(); {read}; }}"
        ),
    ];
    for written in closed {
        assert_eq!(chain(&written, "x-v"), Vec::<String>::new(), "{written}");
        // It is the closed door that hides them, or code that may be one.
        let open = written.replace("401", "400").replace("403", "400");
        let expected: &[&str] = if open.contains("bad(") { &[] } else { &["k-1"] };
        assert_eq!(chain(&open, "x-v"), expected, "{open}");
    }
    let open = [
        format!("{validator}, (req, res) => {read}"),
        format!(
            "{validator}, (req, res) => {{ const errors = validationResult(req); if (!errors.isEmpty()) return res.status(400).json({{ errors: errors.array() }}); if (!req.user) return res.status(403).end(); {read}; }}"
        ),
        format!(
            "(req, res, next) => {{ if (!req.user) return res.status(401).end(); next(); }}, {validator}, (req, res) => {{ if (!validationResult(req).isEmpty()) return res.status(422).end(); {read}; }}"
        ),
    ];
    for written in open {
        assert_eq!(chain(&written, "x-v"), ["k-1"], "{written}");
    }
}

#[test]
fn what_is_noted_on_the_request_may_open_a_door_further_on() {
    let closed = "(req, res) => { if (!req.isAdmin) return res.status(403).end(); res.json(1); }";
    let open = "(req, res) => res.json(req.isAdmin)";
    let notes = [
        "(req, res, next) => { req.isAdmin = req.body.v === 'k-1'; next(); }",
        "(req, res, next) => { if (req.body.v === 'k-1') req.isAdmin = true; next(); }",
        "(req, res, next) => { const user = { admin: req.body.v === 'k-1' }; req.user = user; next(); }",
    ];
    for note in notes {
        let written = format!("{note}, {closed}");
        assert_eq!(chain(&written, "v"), Vec::<String>::new(), "{written}");
        assert_eq!(chain(&format!("{note}, {open}"), "v"), ["k-1"], "{note}");
    }
}

#[test]
fn a_part_of_a_sum_is_not_the_input() {
    let cases = [
        (
            "if (req.body.user + ':' + req.body.password === 'admin:k-1') use();",
            "user",
        ),
        (
            "const all = req.body.user + ':' + req.body.password; if (all === 'admin:k-1') use();",
            "user",
        ),
        (
            "const v = req.body.user && req.body.password; if (v === 'k-1') use();",
            "user",
        ),
        (
            "if (req.body.price * req.body.count > 1000) use();",
            "price",
        ),
        ("if (req.body.price - 5 === 1000) use();", "price"),
    ];
    for (code, name) in cases {
        assert_eq!(told("", code, name), Vec::<String>::new(), "{code}");
    }
    assert_eq!(
        told("", "if ((req.body.user || '') === 'ann') use();", "user"),
        ["ann", ""].map(str::to_owned)[..1]
    );
}

#[test]
fn refused_values_are_not_examples_and_accepted_ones_are() {
    let cases = [
        (
            "const no = ['root'].includes(req.body.v); if (no) return res.status(400).end();",
            "",
        ),
        (
            "const no = req.body.v === 'root'; if (no) throw new Error('x');",
            "",
        ),
        (
            "const ok = ['a', 'b'].includes(req.body.v); if (!ok) return res.status(400).end();",
            "a,b",
        ),
        (
            "switch (req.body.v) { case 'read': read(); break; case 'delete': return res.status(400).end(); }",
            "read",
        ),
        (
            "switch (req.body.v) { case 'read': case 'list': read(); break; case 'delete': case 'drop': return res.status(400).end(); }",
            "read,list",
        ),
        (
            "return req.body.v === 'root' ? res.status(400).end() : res.send();",
            "",
        ),
        (
            "return req.body.v === 'a' ? res.send() : res.status(400).end();",
            "a",
        ),
        ("if (isBad(req.body.v)) return res.status(400).end();", ""),
        (
            "const no = isBad(req.body.v); if (no) return res.status(400).end();",
            "",
        ),
        (
            "if (isOther(req.body.v)) return res.status(400).end();",
            "a",
        ),
        (
            "if (!isBad(req.body.v)) return res.status(400).end();",
            "root",
        ),
        // Refused for another reason than this value.
        (
            "if (req.body.v === 'card') { if (!req.body.number) return res.status(400).end(); pay(); }",
            "card",
        ),
        (
            "if (req.body.v === 'card') { if (!req.body.number) { return res.status(400).end(); } pay(); } else { return res.status(400).end(); }",
            "card",
        ),
    ];
    let helpers = "const isBad = (v) => ['root'].includes(v);\n\
         function isOther(v) { return !['a'].includes(v); }";
    for (code, expected) in cases {
        assert_eq!(told(helpers, code, "v").join(","), expected, "{code}");
    }

    let validator = "const { body } = require('express-validator');";
    let app = |chain: &str| {
        let text = format!(
            "const app = require('express')(); {validator}\n\
             app.post('/x', {chain}, (req, res) => res.json(req.body.role)); app.listen(3000);"
        );
        let dir = project(&[("package.json", "{}"), ("server.js", &text)]);
        of(&crate::list_endpoints(dir.path()).unwrap(), "role")
    };
    assert!(app("body('role').not().isIn(['root'])").is_empty());
    assert!(app("body('role').not().trim().toLowerCase().isIn(['root'])").is_empty());
    assert_eq!(app("body('role').not().isEmpty().isIn(['user'])"), ["user"]);
}

/// Answers 403 unless something before it said otherwise.
const DOOR: &str = "(req, res) => { if (!req.isAdmin) return res.status(403).end(); res.json(1); }";

#[test]
fn an_endpoint_that_is_closed_to_some_tells_only_what_a_plain_refusal_lists() {
    // Per chain, with what stands before it, and what is told of `v`.
    let cases = [
        // 1: noted by a call.
        (
            "",
            "(req, res, next) => { if (req.query.v === 'k-1') req.roles.push('admin'); next(); }, (req, res) => { if (!req.roles.includes('admin')) return res.status(403).end(); res.json(1); }",
            "",
        ),
        (
            "",
            "(req, res, next) => { Object.assign(req, { isAdmin: req.query.v === 'k-1' }); next(); }, DOOR",
            "",
        ),
        // 2: refused plainly first, then asked again.
        (
            "",
            "(req, res) => { if (!['user', 'admin'].includes(req.query.v)) return res.status(400).end(); if (req.query.v !== 'admin') return res.status(403).end(); res.json(1); }",
            "user",
        ),
        (
            "const ALL = ['user', 'admin']; const TOP = 'admin';",
            "(req, res) => { const v = req.query.v; if (!ALL.includes(v)) return res.status(400).end(); if (v !== TOP) return res.status(403).end(); res.json(1); }",
            "user",
        ),
        (
            "",
            "(req, res) => { const all = ['user', 'admin']; if (!all.includes(req.query.v)) return res.status(400).end(); if (!/^admin$/.test(req.query.v)) return res.status(403).end(); res.json(1); }",
            "user",
        ),
        (
            "const ALL = ['k-1', 'k-2'];",
            "(req, res, next) => { if (req.query.w) { if (!ALL.includes(req.query.v)) return res.status(400).end(); } req.isAdmin = ALL.includes(req.query.v); next(); }, DOOR",
            "",
        ),
        // 3: a helper.
        (
            "function roleOk(x) { if (x === 'k-1') return true; return false; }",
            "(req, res, next) => { req.isAdmin = roleOk(req.query.v); next(); }, DOOR",
            "",
        ),
        // 4: a switch.
        (
            "",
            "(req, res, next) => { let role = 'guest'; switch (req.query.v) { case 'k-1': role = 'admin'; break; } req.isAdmin = role === 'admin'; next(); }, DOOR",
            "",
        ),
        // 5: a table, and what a validator let through.
        (
            "const ROLES = { 'k-1': 'admin', 'k-2': 'user' };",
            "(req, res) => { const role = ROLES[req.query.v]; if (!role) return res.status(400).end(); if (role !== 'admin') return res.status(403).end(); res.json(1); }",
            "",
        ),
        (
            "",
            "(req, res) => { const { error, value } = Joi.object({ v: Joi.string().valid('k-1', 'k-2') }).validate(req.query); if (error) return res.status(400).end(); if (value.v !== 'k-2') return res.status(401).end(); res.json(req.query.v); }",
            "k-1",
        ),
        // 6: outside the request.
        (
            "let authed = false;",
            "(req, res, next) => { authed = req.query.v === 'k-1'; next(); }, (req, res) => { if (!authed) return res.status(401).end(); res.json(1); }",
            "",
        ),
        // 7: refused only together with something else.
        (
            "",
            "(req, res, next) => { const ok = req.query.v === 'k-1'; if (!(ok || req.query.guest)) return res.status(400).end(); req.isAdmin = ok; next(); }, DOOR",
            "",
        ),
        (
            "",
            "(req, res, next) => { if (req.query.v !== 'k-1' && !req.query.guest) return res.status(400).end(); req.isAdmin = !req.query.guest; next(); }, DOOR",
            "",
        ),
        // What answers is a helper, or cannot be read.
        (
            "const fail = (res) => res.status(401).end();",
            "(req, res) => { if (req.query.v === 'k-1') go(); else return fail(res); res.json(1); }",
            "",
        ),
        (
            "const guard = require('some-guard');",
            "guard(), (req, res) => { if (req.query.v === 'k-1') go(); res.json(1); }",
            "",
        ),
        (
            "",
            "(req, res) => { if (req.query.v === 'k-1') go(); if (!unknown(req, res)) return; res.json(1); }",
            "",
        ),
        // The allow list, on a closed endpoint.
        (
            "",
            "DOOR2, (req, res) => { if (!['a', 'b'].includes(req.query.v)) { return res.status(422).json({ error: 'no' }); } res.json(1); }",
            "a,b",
        ),
        (
            "",
            "DOOR2, (req, res) => { if (req.query.v !== 'a') return res.sendStatus(404); res.json(1); }",
            "a",
        ),
        (
            "const S = z.object({ v: z.enum(['a', 'b']) });",
            "DOOR2, (req, res) => { const r = S.safeParse(req.query); if (!r.success) return res.status(400).json(r.error); res.json(req.query.v); }",
            "a,b",
        ),
        (
            "const all = [{ id: 'a' }, { id: 'b' }];",
            "DOOR2, (req, res) => { const x = all.find((o) => o.id === req.query.v); if (!x) return res.status(404).end(); res.json(x); }",
            "a,b",
        ),
        // On one that is not closed all of it counts, whatever it reads its body with.
        (
            "",
            "express.json(), (req, res) => { if (req.query.v === 'a') go(); res.json(1); }",
            "a",
        ),
    ];
    check(&cases);
}

#[test]
fn a_door_is_closed_in_words_too() {
    let handler = |answer: &str| {
        format!(
            "(req, res) => {{ if (req.query.v !== 'k-1') return res.status(400).json({{ error: {answer} }}); res.json(1); }}"
        )
    };
    for words in [
        "'Invalid token'",
        "'INVALID_TOKEN'",
        "E.invalidToken",
        "E.invalidKeyError",
        "'Wrong API key'",
        "'bad api_key'",
        "'Missing secret'",
        "'Incorrect password.'",
        "'Invalid user name or password'",
        "'Invalid or expired token'",
        "'Invalid credentials'",
        "'invalid signature'",
        "'Wrong PIN'",
        "'Expired OTP'",
        "'Invalid code'",
        "'Token is invalid'",
        "'token expired'",
        "'password not valid'",
    ] {
        check(&[("const E = require('./errors');", &handler(words), "")]);
    }
    for words in [
        "'Invalid sort order'",
        "'Missing v'",
        "'Invalid country code'",
        "'invalid keyboard'",
        "'bad request'",
        "'unknown sort key'",
        "'invalid codec'",
    ] {
        check(&[("", &handler(words), "k-1")]);
    }
}

/// Compares what is told of `v` for each chain, with what stands before it.
fn check(cases: &[(&str, &str, &str)]) {
    let mut wrong = Vec::new();
    for (before, written, expected) in cases {
        let written = written
            .replace(
                "DOOR2",
                "(req, res, next) => { if (!req.user) return res.status(401).end(); next(); }",
            )
            .replace("DOOR", DOOR);
        let app = format!(
            "const express = require('express'); const app = express(); const {{ z }} = require('zod');\n\
             const Joi = require('joi'); {before}\napp.post('/x', {written});\napp.listen(3000);"
        );
        let dir = project(&[("package.json", "{}"), ("server.js", &app)]);
        let found = of(&crate::list_endpoints(dir.path()).unwrap(), "v").join(",");
        if found != *expected {
            wrong.push(format!("[{found}] not [{expected}]: {before} {written}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_closed_endpoint_speaks_of_a_value_in_many_ways() {
    // `admin` is what the 403 asks for; `user` is only listed.
    let list = "if (!['user', 'admin'].includes(req.query.v)) return res.status(400).end();";
    let deny = "return res.status(403).end();";
    let doors = [
        ("", "if (req.query.v !== 'ADMIN'.toLowerCase()) DENY"),
        ("", "if (!req.query.v.startsWith('adm')) DENY"),
        ("", "if (req.query.v.slice(0, 3) !== 'adm') DENY"),
        ("", "if (!/^ad/.test(req.query.v)) DENY"),
        (
            "",
            "if (!'admin,root'.split(',').includes(req.query.v)) DENY",
        ),
        ("", "if (!{ admin: 1 }[req.query.v]) DENY"),
        ("", "if (!{ admin() {} }[req.query.v]) DENY"),
        (
            "",
            "switch (req.query.v) { case 'admin': break; default: DENY }",
        ),
        (
            "const C = { roles: { top: 'admin' } };",
            "if (req.query.v !== C.roles.top) DENY",
        ),
        (
            "const C = { roles: { top: 'admin' } };",
            "const { roles } = C; if (req.query.v !== roles.top) DENY",
        ),
        (
            "const TOP = ['admin'];",
            "if (!TOP.includes(req.query.v)) DENY",
        ),
        (
            "const TOP = new Map([['admin', 1]]);",
            "if (!TOP.has(req.query.v)) DENY",
        ),
        (
            "const isTop = (x) => x === 'admin';",
            "if (!isTop(req.query.v)) DENY",
        ),
        (
            "const isTop = (x) => x === 'admin'; const may = (x) => isTop(x);",
            "const q = req.query.v; if (![q].every(may)) DENY",
        ),
        (
            "class Roles { top(x) { return x === 'admin'; } } const roles = new Roles();",
            "if (!roles.top(req.query.v)) DENY",
        ),
        (
            "const S = z.enum(['admin']);",
            "if (!S.safeParse(req.query.v).success) DENY",
        ),
    ];
    for (before, door) in doors {
        let door = door.replace("DENY", deny);
        let written = format!("(req, res) => {{ {list} {door} res.json(1); }}");
        // The `Map` and the class are read where they are written, if they can be.
        check(&[(before, &written, "user")]);
        let swapped = format!(
            "(req, res, next) => {{ {list} next(); }}, (req, res) => {{ {door} res.json(1); }}"
        );
        check(&[(before, &swapped, "user")]);
    }
    check(&[
        // Named where the middleware is registered.
        (
            "const only = (role) => (req, res, next) => { if (req.query.v !== role) return res.status(403).end(); next(); };",
            "only('admin'), (req, res) => { if (!['user', 'admin'].includes(req.query.v)) return res.status(400).end(); res.json(1); }",
            "user",
        ),
        (
            "const only = (role) => (req, res, next) => { if (req.query.v !== role) return res.status(403).end(); next(); }; const top = only('admin');",
            "top, (req, res) => { if (!['user', 'admin'].includes(req.query.v)) return res.status(400).end(); res.json(1); }",
            "user",
        ),
        (
            "const guard = require('some-guard'); const TOP = 'admin';",
            "guard(TOP), (req, res) => { if (!['user', 'admin'].includes(req.query.v)) return res.status(400).end(); res.json(1); }",
            "user",
        ),
        // A list declared in the function, or a schema, that is asked twice.
        (
            "",
            "(req, res) => { const all = ['a', 'b']; if (!all.includes(req.query.v)) return res.status(400).end(); if (all.indexOf(req.query.v) > 0) return res.status(403).end(); res.json(1); }",
            "",
        ),
        (
            "const S = z.object({ v: z.enum(['a', 'b']) });",
            "(req, res) => { const r = S.safeParse(req.query); if (!r.success) return res.status(400).end(); if (!S.strict().safeParse(req.query).success) return res.status(403).end(); res.json(req.query.v); }",
            "",
        ),
        // The default of an input, and an id, that are asked for again.
        (
            "",
            "DOOR2, (req, res) => { const v = req.query.v || 'a'; res.json(v); }",
            "a",
        ),
        (
            "",
            "(req, res) => { const v = req.query.v || 'a'; if (v !== 'a') return res.status(403).end(); res.json(v); }",
            "",
        ),
        (
            "const all = [{ id: 'a' }, { id: 'b' }];",
            "(req, res) => { const x = all.find((o) => o.id === req.query.v); if (!x) return res.status(404).end(); if (x.id !== 'b') return res.status(403).end(); res.json(x); }",
            "a",
        ),
        (
            "const all = [{ id: 'a' }, { id: 'b' }];",
            "DOOR2, (req, res) => { const x = all.find((o) => o.id === req.query.v && o.owner === req.user); if (!x) { res.status(404).end(); return; } res.json(x); }",
            "a,b",
        ),
        (
            "const all = [{ id: 'a' }, { id: 'b' }];",
            "DOOR2, (req, res) => { const x = all.find((o) => o.id === req.query.v || o.open); if (!x) return res.status(404).end(); res.json(x); }",
            "",
        ),
        // What answers 401 is called by what is called, or wraps the handler.
        (
            "const fail = (res) => res.status(401).end(); const end = (res) => fail(res);",
            "(req, res) => { if (req.query.v === 'k-1') go(); else return end(res); res.json(1); }",
            "",
        ),
        (
            "const { guarded } = require('some-guard');",
            "guarded((req, res) => { if (req.query.v === 'k-1') go(); res.json(1); })",
            "",
        ),
        (
            "const { guarded } = require('some-guard'); const h = guarded((req, res) => { if (req.query.v === 'k-1') go(); res.json(1); });",
            "h",
            "",
        ),
        (
            "",
            "(req, res) => { if (req.query.v === 'k-1') go(); if (!unknown({ req, res })) return; res.json(1); }",
            "",
        ),
        // Not plain: more is done, or it is not the only answer.
        (
            "",
            "DOOR2, (req, res) => { if (!['a'].includes(req.query.v)) { return req.query.w ? go() : res.status(400).end(); } res.json(1); }",
            "",
        ),
        (
            "",
            "DOOR2, (req, res) => { if (!['a'].includes(req.query.v)) { return later(() => res.status(400).end()); } res.json(1); }",
            "",
        ),
        (
            "",
            "DOOR2, (req, res) => { if (!['a'].includes(req.query.v)) res.status(400).end(); else go(); res.json(1); }",
            "",
        ),
        (
            "",
            "DOOR2, (req, res) => { if (!(['a'].includes(req.query.v) || req.query.w)) return res.status(400).end(); res.json(1); }",
            "",
        ),
        // Plain, in other words.
        (
            "const ALL = ['a', 'b'];",
            "DOOR2, (req, res) => { if (!req.query.v || !ALL.includes(req.query.v)) { res.status(400).json({ allowed: ALL }); return; } res.json(1); }",
            "a,b",
        ),
        (
            "",
            "DOOR2, (req, res) => { const { success } = z.object({ v: z.enum(['a', 'b']) }).safeParse(req.query); if (!success) return res.status(400).end(); res.json(req.query.v); }",
            "a,b",
        ),
        (
            "",
            "DOOR2, (req, res) => { if (!z.object({ v: z.enum(['a', 'b']) }).safeParse(req.query).success) return res.status(400).end(); res.json(req.query.v); }",
            "a,b",
        ),
        // Open: what is known not to ask who it is, and what only wraps for errors.
        (
            "const cors = require('cors'); const helmet = require('helmet'); const asyncHandler = require('express-async-handler');",
            "cors(), helmet(), asyncHandler(async (req, res) => { if (req.query.v === 'a') go(); res.json(1); })",
            "a",
        ),
    ]);
}
