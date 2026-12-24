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
