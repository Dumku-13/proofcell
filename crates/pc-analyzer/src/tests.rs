use crate::testing::{fixture, project};
use crate::{list_endpoints, plan, trace};
use pc_core::{Endpoint, NodeKind, NodeStatus, ParamLocation, ServiceKind};
use std::path::Path;

fn ids(endpoints: &[Endpoint]) -> Vec<&str> {
    endpoints.iter().map(|e| e.id.as_str()).collect()
}

fn get<'a>(endpoints: &'a [Endpoint], id: &str) -> &'a Endpoint {
    endpoints
        .iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("no {id} in {:?}", ids(endpoints)))
}

fn params(endpoint: &Endpoint) -> Vec<(ParamLocation, &str)> {
    endpoint
        .params
        .iter()
        .map(|p| (p.location, p.name.as_str()))
        .collect()
}

fn endpoints_of(files: &[(&str, &str)]) -> Vec<Endpoint> {
    let dir = project(files);
    list_endpoints(dir.path()).unwrap()
}

#[test]
fn routes_on_app_router_and_route_chains() {
    let found = endpoints_of(&[(
        "app.js",
        r#"
        const express = require('express');
        const app = express();
        const router = express.Router();
        app.get('/', (req, res) => res.send('ok'));
        router.route('/items/:id').get(show).put(auth, update);
        app.use('/api/v1', router);
        app.post(['/a', '/b'], handler);
        app.get(dynamicPath(), handler);
        app.get('env');
        app.all('/any', handler);
        app.all('*', notFound);
        function show(req, res) {}
        function update(req, res) {}
        function auth(req, res, next) {}
        app.listen(3000);
        "#,
    )]);
    assert_eq!(
        ids(&found),
        [
            "GET /",
            "GET /api/v1/items/:id",
            "PUT /api/v1/items/:id",
            "POST /a",
            "POST /b",
            "GET /any",
            "POST /any",
            "PUT /any",
            "PATCH /any",
            "DELETE /any",
        ]
    );
    let put = get(&found, "PUT /api/v1/items/:id");
    assert_eq!(put.middlewares, ["auth"]);
    assert_eq!(put.handler.as_deref(), Some("update"));
    assert_eq!(put.line, 6);
}

#[test]
fn a_wrapped_handler_is_named_after_the_inner_function() {
    let found = endpoints_of(&[
        (
            "app.js",
            r#"
            const express = require('express');
            const utils = require('./utils');
            const { search } = require('./search');
            const app = express();
            app.get('/a', utils.asyncHandler(search()));
            app.get('/b', utils.asyncHandler(utils.catchErrors(search())));
            app.get('/c', requireRole(search()));
            app.get('/d', authWrapper(loadPolicy()), search());
            app.listen(3000);
            "#,
        ),
        (
            "utils.js",
            "exports.asyncHandler = (fn) => (req, res, next) => fn(req, res).catch(next);
             exports.catchErrors = exports.asyncHandler;",
        ),
        (
            "search.js",
            "exports.search = () => (req, res) => res.send(req.query.q);",
        ),
    ]);
    let handler = |id| get(&found, id).handler.as_deref();
    assert_eq!(handler("GET /a"), Some("search"));
    assert_eq!(handler("GET /b"), Some("search"));
    // Anything else keeps its own name: it may decide who gets through.
    assert_eq!(handler("GET /c"), Some("requireRole"));
    assert_eq!(get(&found, "GET /d").middlewares, ["authWrapper"]);
    assert_eq!(params(get(&found, "GET /a")), [(ParamLocation::Query, "q")]);
    // The location is that of the function the handler is named after, not of the wrapper.
    for id in ["GET /a", "GET /b", "GET /d"] {
        assert_eq!(written_at(get(&found, id)), Some(("search.js", 1)), "{id}");
    }
}

fn written_at(endpoint: &Endpoint) -> Option<(&str, u32)> {
    endpoint.handler_file.as_deref().zip(endpoint.handler_line)
}

#[test]
fn a_handler_is_located_where_it_is_written() {
    let found = endpoints_of(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5","express-async-handler":"1"}}"#,
        ),
        (
            "app.js",
            r#"
            const express = require('express');
            const asyncHandler = require('express-async-handler');
            const users = require('./users');
            const app = express();
            app.get('/inline', (req, res) => res.end());
            app.get('/named', users.list);
            app.get('/wrapped', asyncHandler(users.show));
            app.get('/made', users.make('x'));
            app.get('/static', express.static('public'));
            app.get('/unknown', global.handlers[process.env.WHICH]);
            app.listen(3000);
            "#,
        ),
        (
            "users.js",
            "exports.list = (req, res) => res.end()
             exports.show = async function show (req, res) { res.end() }

             function make (kind) {
               return (req, res) => res.send(kind)
             }
             exports.make = make",
        ),
    ]);
    let at = |id| written_at(get(&found, id));
    assert_eq!(at("GET /inline"), Some(("app.js", 6)));
    assert_eq!(at("GET /named"), Some(("users.js", 1)));
    assert_eq!(at("GET /wrapped"), Some(("users.js", 2)));
    // The factory, where a reader starts.
    assert_eq!(at("GET /made"), Some(("users.js", 4)));
    assert_eq!(at("GET /static"), None);
    assert_eq!(at("GET /unknown"), None);
}

#[test]
fn middleware_applies_in_registration_order_and_by_path() {
    let found = endpoints_of(&[(
        "server.js",
        r#"
        const express = require('express');
        const cors = require('cors');
        const app = express();
        app.use(express.json());
        app.get('/early', h);
        app.use(cors(), [log, trackers.audit]);
        app.use('/admin', requireRole('admin'));
        app.get('/admin/stats', [limit, check], h);
        app.get('/public', h);
        app.use((err, req, res, next) => {});
        "#,
    )]);
    assert_eq!(get(&found, "GET /early").middlewares, ["express.json"]);
    assert_eq!(
        get(&found, "GET /admin/stats").middlewares,
        [
            "express.json",
            "cors",
            "log",
            "trackers.audit",
            "requireRole",
            "limit",
            "check"
        ]
    );
    assert_eq!(
        get(&found, "GET /public").middlewares,
        ["express.json", "cors", "log", "trackers.audit"]
    );
}

#[test]
fn nested_mounts_across_commonjs_files() {
    let found = endpoints_of(&[
        (
            "server.js",
            r#"
            const express = require('express');
            const app = express();
            const prefix = process.env.PREFIX || '/api';
            app.use(prefix, require('./routes'));
            require('./health')(app);
            "#,
        ),
        (
            "routes/index.js",
            r#"
            const router = require('express').Router();
            const { requireAuth } = require('../auth');
            router.use('/users', require('./users'));
            router.use(requireAuth);
            router.use(`/orders`, require('./orders'));
            module.exports = router;
            "#,
        ),
        (
            "routes/users.js",
            r#"
            const { Router } = require('express');
            const r = Router();
            r.get('/:id', ctrl);
            module.exports = r;
            "#,
        ),
        (
            "routes/orders.js",
            r#"
            const express = require('express');
            const router = express.Router();
            router.get('/', list);
            module.exports = router;
            "#,
        ),
        (
            "auth.js",
            "exports.requireAuth = (req, res, next) => { req.headers.authorization; next(); };",
        ),
        (
            "health.js",
            "module.exports = (app) => { app.get('/health', (req, res) => res.send('ok')); };",
        ),
    ]);
    assert_eq!(
        ids(&found),
        ["GET /api/users/:id", "GET /api/orders", "GET /health"]
    );
    let user = get(&found, "GET /api/users/:id");
    assert_eq!(user.file, "routes/users.js");
    assert!(user.middlewares.is_empty());
    let orders = get(&found, "GET /api/orders");
    assert_eq!(orders.middlewares, ["requireAuth"]);
    assert_eq!(params(orders), [(ParamLocation::Header, "authorization")]);
}

#[test]
fn es_modules_re_exports_and_controllers_in_typescript() {
    let found = endpoints_of(&[
        (
            "src/index.ts",
            r#"
            import express, { Router } from 'express';
            import { users, admin as adminRoutes } from './routes';
            import * as posts from './controllers/posts';
            import type { Config } from './types';
            const app = express();
            const api: Router = Router();
            api.use('/users', users);
            api.use('/admin', adminRoutes);
            api.post('/posts', asyncHandler(posts.create));
            app.use('/api', api);
            export default app;
            "#,
        ),
        (
            "src/routes/index.ts",
            "export { default as users } from './users';\nexport * from './admin';",
        ),
        (
            "src/routes/users.ts",
            r#"
            import { Router, Request, Response } from 'express';
            import UserController from '../controllers/users.js';
            const router = Router();
            const controller = new UserController();
            router.get('/:id', controller.show.bind(controller));
            router.patch('/:id', controller.update);
            export default router;
            "#,
        ),
        (
            "src/routes/admin.ts",
            "import express from 'express';\nexport const admin = express.Router();\nadmin.delete('/cache', (req, res) => res.end());",
        ),
        (
            "src/controllers/users.ts",
            r#"
            export default class UserController {
              async show(req: Request, res: Response) {
                const fields = req.query.fields as string;
                res.json({ fields });
              }
              update = async ({ params, body }: Request, res: Response) => {
                const { name, address: { city } } = body;
                res.json({ name, city, id: params.id });
              };
            }
            "#,
        ),
        (
            "src/controllers/posts.ts",
            r#"
            export async function create(req, res) {
              const data = req.body;
              const title = data.title.trim();
              const n = data['count'].length;
              validate(req.body);
              res.json({ title, ua: req.get('User-Agent'), k: req.header('x-api-key'), c: req.cookies.sid });
            }
            function validate(input) { return input.slug; }
            "#,
        ),
    ]);
    assert_eq!(
        ids(&found),
        [
            "GET /api/users/:id",
            "PATCH /api/users/:id",
            "DELETE /api/admin/cache",
            "POST /api/posts",
        ]
    );
    use ParamLocation::*;
    assert_eq!(
        params(get(&found, "GET /api/users/:id")),
        [(Path, "id"), (Query, "fields")]
    );
    assert_eq!(
        params(get(&found, "PATCH /api/users/:id")),
        [(Path, "id"), (Body, "name"), (Body, "address.city")]
    );
    let post = get(&found, "POST /api/posts");
    assert_eq!(post.handler.as_deref(), Some("posts.create"));
    let mut got = params(post);
    got.sort_by_key(|(_, n)| *n);
    assert_eq!(
        got,
        [
            (Body, "count"),
            (Cookie, "sid"),
            (Body, "slug"),
            (Body, "title"),
            (Header, "user-agent"),
            (Header, "x-api-key"),
        ]
    );
}

#[test]
fn factories_loops_and_promise_callbacks() {
    let found = endpoints_of(&[
        (
            "server.js",
            r#"
            const createApp = require('./app');
            connect().then(() => { const app = createApp(); app.listen(1); });
            "#,
        ),
        (
            "app.js",
            r#"
            const express = require('express');
            module.exports = function createApp() {
              const app = express();
              for (const [path, router] of [['/a', make('x')], ['/b', make('y')]]) {
                app.use(path, router);
              }
              return app;
            };
            function make(name) {
              const router = express.Router();
              router.get(`/${name}`, (req, res) => res.send(name));
              return router;
            }
            "#,
        ),
    ]);
    assert_eq!(ids(&found), ["GET /a/x", "GET /b/y"]);
}

const SHOP: &[(&str, &str)] = &[
    (
        "package.json",
        r#"{"dependencies":{"express":"^5","pg":"^8","ejs":"^3","stripe":"^1","unused":"^1"},
            "scripts":{"start":"node server.js"}}"#,
    ),
    (
        "server.js",
        r#"
        const express = require('express');
        const app = express();
        app.set('view engine', 'ejs');
        app.use('/orders', require('./routes/orders'));
        app.use('/admin', require('./routes/admin'));
        app.listen(process.env.PORT);
        "#,
    ),
    (
        "routes/orders.js",
        r#"
        const router = require('express').Router();
        router.get('/:id', (req, res) => {
          const db = require('../db');
          const { PAY_SECRET, PAY_URL: url } = process.env;
          res.render('order', { id: req.params.id });
          fetch('https://api.payments.example.com/v1');
        });
        module.exports = router;
        "#,
    ),
    (
        "routes/admin.js",
        r#"
        const router = require('express').Router();
        const stripe = require('stripe')(process.env.STRIPE_KEY);
        router.get('/', (req, res) => res.send(require('../report')));
        module.exports = router;
        "#,
    ),
    (
        "db.js",
        "const { Pool } = require('pg'); module.exports = new Pool({ connectionString: process.env.DATABASE_URL, host: process.env.DB_HOST });",
    ),
    ("report.js", "module.exports = 1;"),
    ("views/order.ejs", "<p><%= id %></p>"),
    ("db/init.sql", "create table orders(id int);"),
    (".env", "DATABASE_URL=postgres://real:secret@prod/db"),
    ("README.md", "# shop"),
];

#[test]
fn plan_keeps_only_what_the_endpoint_needs() {
    let dir = project(SHOP);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let plan = plan(dir.path(), get(&endpoints, "GET /orders/:id")).unwrap();

    assert_eq!(plan.entry, "server.js");
    assert_eq!(
        plan.files,
        ["db.js", "routes/orders.js", "server.js", "views/order.ejs"]
    );
    assert_eq!(plan.stub_modules, ["routes/admin.js"]);
    assert_eq!(plan.packages, ["ejs", "express", "pg"]);
    assert_eq!(plan.excluded, 10 - 4);
    assert_eq!(plan.services.len(), 1);
    assert_eq!(plan.services[0].kind, ServiceKind::Postgres);
    assert_eq!(plan.services[0].env, "DATABASE_URL");
    assert_eq!(plan.services[0].seed.as_deref(), Some("db/init.sql"));
    assert_eq!(
        plan.env["DATABASE_URL"],
        "postgres://proofcell:proofcell-fake@postgres:5432/app"
    );
    assert_eq!(plan.env["DB_HOST"], "postgres");
    assert_eq!(plan.env["PORT"], "3000");
    assert_eq!(plan.env["PAY_URL"], "http://external.invalid");
    assert!(plan.env["PAY_SECRET"].starts_with("pc-fake-pay_secret"));
    assert!(!plan.env.contains_key("STRIPE_KEY"));
    assert!(plan.env.values().all(|v| !v.contains("prod")));
}

#[test]
fn graph_marks_real_mocked_and_missing() {
    let dir = project(SHOP);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let graph = trace(dir.path(), get(&endpoints, "GET /orders/:id")).unwrap();
    let status = |id: &str| {
        graph
            .nodes
            .iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("no node {id}"))
            .status
    };
    assert_eq!(status("file:db.js"), NodeStatus::Real);
    assert_eq!(status("file:routes/admin.js"), NodeStatus::Mocked);
    assert_eq!(status("package:pg"), NodeStatus::Real);
    assert_eq!(status("env:PAY_SECRET"), NodeStatus::Mocked);
    assert_eq!(status("database:PostgreSQL"), NodeStatus::Mocked);
    assert_eq!(
        status("service:api.payments.example.com"),
        NodeStatus::Missing
    );
    let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    assert!(
        graph
            .edges
            .iter()
            .all(|e| ids.contains(&e.from.as_str()) && ids.contains(&e.to.as_str()))
    );
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .count(),
        1
    );
}

#[test]
fn a_router_imported_for_more_than_mounting_stays_real() {
    let dir = project(&[
        (
            "server.js",
            r#"
            const app = require('express')();
            app.use('/a', require('./a'));
            app.use('/b', require('./b'));
            "#,
        ),
        (
            "a.js",
            r#"
            const router = require('express').Router();
            const other = require('./b');
            router.get('/', (req, res) => res.send(String(other.stack.length)));
            module.exports = router;
            "#,
        ),
        (
            "b.js",
            "const r = require('express').Router(); r.get('/', h); module.exports = r;",
        ),
    ]);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let plan = plan(dir.path(), get(&endpoints, "GET /a")).unwrap();
    assert!(plan.stub_modules.is_empty());
    assert_eq!(plan.files, ["a.js", "b.js", "server.js"]);
}

#[test]
fn broken_and_hostile_input_does_not_fail() {
    let found = endpoints_of(&[
        (
            "server.js",
            r#"
            const app = require('express')();
            const a = require('./cycle');
            function f() { return f(); }
            f();
            app.use('/x', app);
            app.get('/ok', h);
            const = ;;; {{{
            "#,
        ),
        ("cycle.js", "require('./server');"),
    ]);
    assert!(ids(&found).contains(&"GET /ok"));
}

#[test]
fn vulnerable_and_fixed_fixtures_expose_the_same_routes() {
    let vulnerable = fixture("vuln-express");
    let found = list_endpoints(&vulnerable).unwrap();
    let mut got = ids(&found);
    got.sort_unstable();
    // Not the whole list: every new detector brings a route of its own.
    for route in [
        "GET /admin/stats",
        "GET /debug",
        "GET /orders/:id",
        "GET /tools/files",
        "GET /users/search",
        "POST /tools/ping",
    ] {
        assert!(got.contains(&route), "{route} is missing from {got:?}");
    }
    let other = list_endpoints(&fixture("fixed-express")).unwrap();
    let mut fixed = ids(&other);
    fixed.sort_unstable();
    assert_eq!(got, fixed);

    assert_eq!(
        params(get(&found, "POST /tools/ping")),
        [(ParamLocation::Body, "host")]
    );
    let order = get(&found, "GET /orders/:id");
    assert_eq!(order.middlewares, ["express.json", "requireAuth"]);
    assert!(params(order).contains(&(ParamLocation::Header, "authorization")));

    let files = |id: &str| {
        let plan = plan(Path::new(&vulnerable), get(&found, id)).unwrap();
        (plan.files, plan.stub_modules)
    };
    let (kept, stubbed) = files("GET /tools/files");
    assert!(kept.contains(&"public/hello.txt".to_owned()), "{kept:?}");
    assert!(kept.contains(&"routes/tools.js".to_owned()));
    assert_eq!(stubbed, ["routes/users.js"]);
    let (kept, stubbed) = files("GET /orders/:id");
    assert!(kept.contains(&"db.js".to_owned()));
    assert_eq!(stubbed, ["routes/tools.js", "routes/users.js"]);
}

#[test]
fn hostile_code_stays_within_budget() {
    let deep = format!(
        "const app = require('express')(); app.get('/ok', h); {}{}; x = req{};",
        "{".repeat(5_000),
        "}".repeat(5_000),
        ".a".repeat(5_000),
    );
    let found = endpoints_of(&[(
        "server.js",
        &format!(
            r#"{deep}
            let s = 'aaaaaaaaaaaaaaaa';
            let a = [1, 2];
            for (const i of [1,2,3,4,5,6,7,8,9,10]) for (const j of [1,2,3,4,5,6,7,8,9,10])
              for (const k of [1,2,3,4,5,6,7,8,9,10]) {{ s = s + s; a = [...a, ...a]; app.get('/n' + k, h); }}
            const x = process.env || {{}};
            "#
        ),
    )]);
    assert!(ids(&found).contains(&"GET /ok"));
}

#[test]
fn values_cannot_grow_without_bound() {
    let pattern = format!("const {}x{} = a;", "[".repeat(20_000), "]".repeat(20_000));
    let nested = "for (const i of [1,2,3,4,5,6,7,8,9,10])".repeat(3);
    let holes = "${s}".repeat(20_000);
    let found = endpoints_of(&[(
        "server.js",
        &format!(
            r#"const app = require('express')();
            app.get('/ok', h);
            let a = [1]; let f = () => 1; let p = require('pkg'); let s = 'aaaaaaaaaaaaaaaa';
            {nested} {{ a = [a, a]; f = wrap(f, f); p = p.more; s = s + s; app.use([a, a], f); }}
            const big = `{holes}`;
            {pattern}
            app.get('/q', ({{ query: {{ a: {{ b: {{ c }} }} }} }}) => c);
            "#
        ),
    )]);
    assert!(ids(&found).contains(&"GET /ok"));
}

#[test]
fn a_seed_that_is_really_a_secret_is_refused() {
    let dir = project(&[
        (
            "proofcell.json",
            r#"{"services":[{"kind":"postgres","env":"DATABASE_URL","seed":"seed.sql"}]}"#,
        ),
        ("seed.sql", "-----BEGIN PRIVATE KEY-----"),
    ]);
    let error = format!("{:#}", crate::load_config(dir.path()).unwrap_err());
    assert!(error.contains("not a usable file"), "{error}");
}

fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap()
}

#[test]
fn a_workspace_answers_like_reading_the_project_again() {
    let root = fixture("vuln-express");
    let workspace = crate::Workspace::open(&root).unwrap();
    let endpoints = workspace.endpoints();
    assert_eq!(endpoints.len(), list_endpoints(&root).unwrap().len());
    for endpoint in &endpoints {
        let kept = workspace.trace(endpoint).unwrap();
        assert_eq!(json(&kept), json(&crate::trace(&root, endpoint).unwrap()));
        let kept = workspace.plan(endpoint).unwrap();
        assert_eq!(json(&kept), json(&plan(&root, endpoint).unwrap()));
    }
}

#[test]
fn a_workspace_reads_a_changed_file_again_before_shipping_it() {
    let dir = project(&[
        (
            "server.js",
            "const app = require('express')(); app.use(require('express').static('public')); app.get('/', h);",
        ),
        ("public/note.txt", "nothing secret here"),
    ]);
    let workspace = crate::Workspace::open(dir.path()).unwrap();
    let endpoints = workspace.endpoints();
    let files = || workspace.plan(get(&endpoints, "GET /")).unwrap().files;
    assert_eq!(files(), ["public/note.txt", "server.js"]);
    std::fs::write(
        dir.path().join("public/note.txt"),
        "-----BEGIN PRIVATE KEY-----",
    )
    .unwrap();
    assert_eq!(files(), ["server.js"]);
}

#[test]
fn the_packages_of_a_pnpm_project_are_listed_from_its_lockfile() {
    let root = fixture("engine-pnpm");
    let found = crate::npm::inventory_from(&root, &root).unwrap();
    assert_eq!(found.lockfile.as_deref(), Some("pnpm-lock.yaml"));
    assert_eq!(found.unreadable, None);
    assert_eq!(found.unlisted, []);
    let of = |name: &str| {
        let mut all = found.packages.iter();
        all.find(|p| p.dependency.name == name).map(|p| {
            (
                p.dependency.version.as_str(),
                p.dependency.direct,
                p.unknown_source,
            )
        })
    };
    assert_eq!(of("express"), Some(("4.18.2", true, None)));
    // An alias is listed under the name it is published under.
    assert_eq!(
        of("ms").map(|(version, ..)| version.is_empty()),
        Some(false)
    );
    assert!(found.packages.len() > 50);
}

#[test]
fn a_folder_counts_as_used_only_when_the_endpoints_code_names_it() {
    let dir = project(&[
        (
            "server.js",
            "const app = require('express')();
             const fs = require('fs');
             const KEPT = Object.freeze(['theirs']);
             app.set('view engine', 'ejs');
             app.get('/mine', (req, res) => res.send(fs.readFileSync('mine/a.txt')));
             app.get('/theirs', (req, res) => res.send(fs.readFileSync('theirs/b.txt')));
             app.get('/built', (req, res) => res.send(fs.readFileSync(req.query.file)));
             app.get('/page', (req, res) => res.render('home'));
             app.get('/word', (req, res) => res.send(req.query.a === '/inner'));
             app.get('/top', (req, res) => res.send(fs.readFileSync('top.txt')));
             app.listen(3000);",
        ),
        ("mine/a.txt", "a"),
        ("theirs/b.txt", "b"),
        ("views/home.ejs", "<p></p>"),
        ("outer/inner/c.txt", "c"),
        ("top.txt", "t"),
    ]);
    let endpoints = list_endpoints(dir.path()).unwrap();
    // Each folder: whether it counts as used, and whether that is unsure.
    let folders = |endpoint: &str| {
        let graph = crate::trace(dir.path(), get(&endpoints, endpoint)).unwrap();
        ["mine", "theirs", "views"].map(|folder| {
            let node = graph.nodes.iter().find(|n| n.label == folder);
            let node = node.unwrap_or_else(|| panic!("{folder} is not in the map"));
            (node.used_by_endpoint, node.use_uncertain)
        })
    };
    let (used, unused, unsure) = (
        (Some(true), false),
        (Some(false), false),
        (Some(true), true),
    );
    assert_eq!(folders("GET /mine"), [used, unused, unused]);
    assert_eq!(folders("GET /theirs"), [unused, used, unused]);
    // A name made while running may be any of them.
    assert_eq!(folders("GET /built"), [unsure, unsure, unsure]);
    // Views are found by Express without their folder being written.
    assert_eq!(folders("GET /page"), [unused, unused, used]);
    // A file at the top of the project is shown as a file, not as a folder.
    let graph = crate::trace(dir.path(), get(&endpoints, "GET /top")).unwrap();
    let top = graph.nodes.iter().find(|n| n.label == "top.txt").unwrap();
    assert_eq!(top.file.as_deref(), Some("top.txt"));
    assert_eq!((top.used_by_endpoint, top.use_uncertain), used);
    // A word that only matches deeper down copies the folder, but proves nothing.
    let graph = crate::trace(dir.path(), get(&endpoints, "GET /word")).unwrap();
    let inner = graph
        .nodes
        .iter()
        .find(|n| n.label == "outer/inner")
        .unwrap();
    assert_eq!((inner.used_by_endpoint, inner.use_uncertain), unsure);
}

#[test]
fn upload_middleware_names_the_file_fields() {
    let dir = project(&[
        ("ready.js", "module.exports = () => new Promise((done) => done());"),
        (
            "upload.js",
            "const multer = require('multer');
             const disk = multer({ dest: 'u' });
             exports.avatar = disk.single('avatar');
             exports.disk = disk;",
        ),
        (
            "server.js",
            "const app = require('express')();
             const multer = require('multer');
             const fileUpload = require('express-fileupload');
             const formidable = require('formidable');
             const { avatar, disk } = require('./upload');
             const upload = multer();
             const NAME = 'cv';
             app.post('/single', multer({ dest: 'u' }).single('photo'), (req, res) => res.send(req.file.path));
             app.post('/variable', upload.array(NAME, 3), (req, res) => res.send(req.files.length));
             app.post('/module', avatar, (req, res) => res.send(req.body.title));
             app.post('/fields', disk.fields([{ name: 'a' }, { name: 'b' }]), (req, res) => res.send(req.files.a[0]));
             app.post('/any-read', upload.any(), (req, res) => res.send(req.files.doc));
             app.post('/any', upload.any(), (req, res) => res.send(req.files.map((f) => f.path)));
             app.post('/none', upload.none(), (req, res) => res.send(req.body.title));
             app.post('/inside', (req, res) => upload.single('pic')(req, res, () => res.send(req.file)));
             app.post('/unknown', upload.single(process.env.FIELD), (req, res) => res.send('ok'));
             app.post('/express', fileUpload(), (req, res) => {
                 const { sheet } = req.files;
                 res.send(sheet.name);
             });
             app.post('/keys', (req, res) => res.send(Object.keys(req.files)));
             app.post('/parsed', (req, res) => {
                 formidable().parse(req, (err, fields, files) => res.send(fields.note + files.scan));
             });
             app.post('/busboy', (req, res) => {
                 const parser = require('busboy')({ headers: req.headers });
                 parser.on('file', (name, stream) => stream.resume());
                 req.pipe(parser);
             });
             app.post('/plain', (req, res) => res.send(req.body.file));
             require('./ready')().then(() => {
                 app.post('/later', later.single('late'), ({ file }, res) => res.send(file));
             });
             const later = multer();
             app.post('/destructured', ({ file }, res) => res.send(file));
             app.use(upload.single('everywhere'));
             app.get('/after', (req, res) => res.send('ok'));
             app.listen(3000);",
        ),
    ]);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let files = |endpoint: &str| {
        let inputs = &get(&endpoints, endpoint).params;
        let files = inputs.iter().filter(|p| p.location == ParamLocation::File);
        files.map(|p| p.name.as_str()).collect::<Vec<_>>()
    };
    for (endpoint, expected) in [
        ("POST /single", vec!["photo"]),
        ("POST /variable", vec!["cv"]),
        ("POST /module", vec!["avatar"]),
        ("POST /fields", vec!["a", "b"]),
        ("POST /any-read", vec!["doc"]),
        ("POST /any", vec!["file"]),
        ("POST /none", vec![]),
        ("POST /inside", vec!["pic"]),
        ("POST /unknown", vec!["file"]),
        ("POST /express", vec!["sheet"]),
        ("POST /keys", vec!["file"]),
        ("POST /parsed", vec!["scan"]),
        ("POST /busboy", vec!["file"]),
        ("POST /plain", vec![]),
        ("POST /later", vec!["late"]),
        ("POST /destructured", vec!["file"]),
        ("GET /after", vec![]),
    ] {
        assert_eq!(files(endpoint), expected, "{endpoint}");
    }
    // The text fields of the form stay what they were.
    let body = |endpoint: &str, name: &str| {
        params(get(&endpoints, endpoint)).contains(&(ParamLocation::Body, name))
    };
    assert!(body("POST /module", "title") && body("POST /parsed", "note"));
}

#[test]
fn variables_of_the_system_and_of_node_are_not_made_up() {
    let shell = [
        "HOME", "PATH", "PWD", "USER", "LOGNAME", "SHELL", "HOSTNAME", "OSTYPE", "TERM", "TZ",
    ];
    let temporary = ["TMPDIR", "TMP", "TEMP"];
    let language = ["LANG", "LC_ALL", "LC_CTYPE"];
    let node = [
        "NODE_OPTIONS",
        "NODE_PATH",
        "npm_package_version",
        "npm_config_cache",
        "CI",
    ];
    let proxy = ["HTTP_PROXY", "https_proxy", "NO_PROXY"];
    let groups = [&shell[..], &temporary, &language, &node, &proxy];
    // An app's own names that only look alike still get a value.
    let own = [
        "HOME_URL",
        "API_PATH",
        "CI_TOKEN",
        "APP_USER",
        "Path",
        "NPM_TOKEN",
    ];
    let reads: String = groups
        .iter()
        .flat_map(|g| g.iter())
        .chain(&own)
        .chain(&["NODE_ENV", "GIVEN"])
        .map(|name| format!("process.env.{name};"))
        .collect();
    let server = format!(
        "const app = require('express')();
         app.get('/x', (req, res) => {{ {reads} res.end(); }});
         app.listen(3000);"
    );
    let dir = project(&[
        ("server.js", &server),
        ("proofcell.json", r#"{"env":{"TZ":"UTC","GIVEN":"yes"}}"#),
    ]);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let endpoint = get(&endpoints, "GET /x");
    let env = crate::plan(dir.path(), endpoint).unwrap().env;
    let graph = crate::trace(dir.path(), endpoint).unwrap();
    let node_of = |name: &str| graph.nodes.iter().find(|n| n.label == name).unwrap();
    for group in groups {
        for name in group.iter().filter(|name| **name != "TZ") {
            assert_eq!(env.get(*name), None, "{name}");
            assert_eq!(node_of(name).status, NodeStatus::Real, "{name}");
        }
    }
    for name in own {
        assert!(env.contains_key(name), "{name}");
        assert_eq!(node_of(name).status, NodeStatus::Mocked, "{name}");
    }
    assert_eq!(env["NODE_ENV"], "development");
    // What the user gives is set, whatever it is called.
    assert_eq!((env["TZ"].as_str(), env["GIVEN"].as_str()), ("UTC", "yes"));
}

#[test]
fn secret_files_never_reach_a_plan() {
    use crate::select::is_secret;
    for path in [
        ".env",
        "config/prod.env",
        "a/.ssh/config",
        "keys/server.pem",
        "secrets.yaml",
        "my-service_account.json",
        "app-firebase-adminsdk-x1.json",
        "client_secret_42.json",
    ] {
        assert!(is_secret(path), "{path}");
    }
    for path in [
        "server.js",
        "src/secrets.ts",
        "views/env.ejs",
        "package.json",
    ] {
        assert!(!is_secret(path), "{path}");
    }

    let dir = project(&[
        (
            "server.js",
            "const app = require('express')(); app.use(require('express').static('public')); app.get('/', h);",
        ),
        ("public/ok.txt", "hi"),
        ("public/innocent.txt", "-----BEGIN RSA PRIVATE KEY-----"),
    ]);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let plan = plan(dir.path(), get(&endpoints, "GET /")).unwrap();
    assert_eq!(plan.files, ["public/ok.txt", "server.js"]);
}

#[test]
fn large_strings_cannot_be_multiplied_through_arrays() {
    let long = "x".repeat(8_000);
    let nested = "for (const i of [1,2,3,4,5,6,7,8,9,10])".repeat(4);
    let found = endpoints_of(&[(
        "server.js",
        &format!(
            r#"const app = require('express')();
            app.get('/ok', h);
            const s = '{long}';
            let a = [s, s, s, s];
            {nested} {{ const copy = [...a, s]; a = copy; app.use(copy); }}
            "#
        ),
    )]);
    assert!(ids(&found).contains(&"GET /ok"));
}

/// Values that are copied without being evaluated again, and names and paths.
#[test]
fn copies_names_and_paths_are_bounded_too() {
    let name = "n".repeat(100_000);
    let big = (0..5_000).map(|i| format!("k{i}: 1, ")).collect::<String>();
    let nested = "for (const i of [1,2,3,4,5,6,7,8,9,10])".repeat(5);
    let paths = vec![format!("'/{}'", "p".repeat(400)); 900].join(",");
    let handlers = "h, ".repeat(900);
    let found = endpoints_of(&[
        (
            "server.js",
            &format!(
                r#"const app = require('express')();
                app.get('/ok', {name}, requireAuth, h);
                const big = {{ {big} }};
                const s = '{long}';
                {nested} {{
                  const spread = {{ ...big, s }};
                  const a = {{ s }}; const {{ s: b }} = a; const c = b; module.exports.d = spread;
                  app.use({handlers} h);
                  app.get([{paths}], h);
                  app.route('/r').all({name}, h);
                }}
                app.get('/query', (req) => req.query.{name} + req.query.short);
                "#,
                long = "x".repeat(8_000),
            ),
        ),
        (
            "again.js",
            "export * from './server';\n".repeat(2_000).as_str(),
        ),
    ]);
    let ok = get(&found, "GET /ok");
    assert_eq!(ok.middlewares, ["inline", "requireAuth"]);
    assert!(found.len() <= 2_000);
    for endpoint in &found {
        assert!(endpoint.path.len() <= 512, "{}", endpoint.path.len());
        assert!(endpoint.middlewares.len() <= 64);
        assert!(endpoint.params.iter().all(|p| p.name.len() <= 200));
    }
}

#[test]
fn an_esm_app_with_layers() {
    let root = fixture("engine-esm-layers");
    let endpoints = list_endpoints(&root).unwrap();
    let remove = endpoints
        .iter()
        .find(|e| e.id == "DELETE /api/v1/books/:id")
        .unwrap();
    assert_eq!(remove.file, "src/routes/books.routes.js");
    assert_eq!(remove.handler.as_deref(), Some("books.remove"));
    assert_eq!(
        remove.middlewares[4..],
        ["authenticate".to_owned(), "requireRole".to_owned()]
    );
    let plan = plan(&root, remove).unwrap();
    assert_eq!(plan.stub_modules, ["src/routes/authors.routes.js"]);
    for needed in [
        "src/services/books.service.js",
        "src/models/book.model.js",
        // Only ever named by `new URL(..., import.meta.url)`.
        "src/config/limits.json",
    ] {
        assert!(plan.files.iter().any(|f| f == needed), "{needed}: {plan:?}");
    }
}

#[test]
fn typescript_path_aliases_are_followed() {
    let root = fixture("engine-ts-aliases");
    let endpoints = list_endpoints(&root).unwrap();
    let ids: Vec<&str> = endpoints.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["GET /users/:id", "POST /users"]);
    let create = &endpoints[1];
    assert!(
        create.middlewares.contains(&"validate".to_owned()),
        "{create:?}"
    );
    let plan = plan(&root, create).unwrap();
    for needed in [
        "tsconfig.json",
        "src/config/index.ts",
        "src/config/defaults.json",
        "src/shared/store.ts",
        "src/http/validate.ts",
    ] {
        assert!(plan.files.iter().any(|f| f == needed), "{needed}: {plan:?}");
    }
    assert_eq!(plan.entry, "src/server.ts");
    assert_eq!(plan.packages, ["express", "ioredis", "zod"]);
    assert_eq!(plan.env["REDIS_URL"], "redis://redis:6379");
}

/// The labels of a graph's nodes the endpoint certainly uses, and of those it may only
/// need to start.
fn split(dir: &Path, id: &str) -> (Vec<String>, Vec<String>) {
    let endpoints = list_endpoints(dir).unwrap();
    let graph = crate::trace(dir, get(&endpoints, id)).unwrap();
    let of = |used: bool| {
        let mut labels: Vec<String> = graph
            .nodes
            .iter()
            .filter(|n| n.kind != NodeKind::Endpoint && n.used_by_endpoint.is_some())
            .filter(|n| (n.used_by_endpoint == Some(true) && !n.use_uncertain) == used)
            .map(|n| n.label.clone())
            .collect();
        labels.sort();
        labels
    };
    (of(true), of(false))
}

#[test]
fn an_endpoint_uses_what_its_handler_and_middleware_reach_and_no_more() {
    let dir = project(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5","sequelize":"6","sqlite3":"5","pdfkit":"1","cors":"2"}}"#,
        ),
        (
            "server.ts",
            r#"
            import express from 'express'
            import cors from 'cors'
            import PDF from 'pdfkit'
            import * as utils from './lib/utils'
            import { login } from './routes/login'
            import { searchProducts } from './routes/search'
            import * as verify from './routes/verify'
            import * as users from './controllers/users'
            import './lib/setup'
            const app = express()
            function configure () {
              app.use(cors())
              app.use(verify.everyRequest())
              app.use('/admin', verify.adminOnly())
              app.post('/login', login())
              app.get('/search', utils.asyncHandler(searchProducts()))
              app.get('/users', users.list)
              app.get('/invoice', (req, res) => new PDF().pipe(res))
              app.get('/unknown', global.handlers[process.env.WHICH])
              app.use(verify.afterAll())
            }
            configure()
            app.listen(3000)
            "#,
        ),
        (
            "lib/utils.ts",
            "export const asyncHandler = (fn) => (req, res, next) => fn(req, res).catch(next)",
        ),
        ("lib/setup.ts", "process.title = process.env.TITLE"),
        (
            "routes/login.ts",
            "import { sign } from '../lib/sign'
             export function login () { return (req, res) => res.send(sign(req.body.email)) }",
        ),
        (
            "lib/sign.ts",
            "export const sign = (x) => x + process.env.JWT_SECRET",
        ),
        (
            "routes/search.ts",
            "import * as models from '../models/index'
             export function searchProducts () {
               const limit = process.env.LIMIT
               return (req, res) => models.db.query(`SELECT ${req.query.q} ${limit}`)
             }",
        ),
        (
            "models/index.ts",
            "import { Sequelize } from 'sequelize'
             import { product } from './product'
             import { coupon } from './coupon'
             export const db = new Sequelize('sqlite::memory:')
             product(db)",
        ),
        ("models/product.ts", "export const product = (db) => db"),
        ("models/coupon.ts", "export const coupon = 1"),
        (
            "routes/verify.ts",
            "import { log } from '../lib/log'
             import { roles } from '../lib/roles'
             export const everyRequest = () => (req, res, next) => { log(req); next() }
             export const adminOnly = () => (req, res, next) => next(roles)
             export const afterAll = () => (req, res) => res.end()",
        ),
        ("lib/log.ts", "export const log = () => 0"),
        ("lib/roles.ts", "export const roles = 1"),
        (
            "controllers/users.ts",
            "import { find } from '../services/find'
             import { report } from '../services/report'
             export const list = (req, res) => res.json(find())
             export const print = (req, res) => res.json(report())",
        ),
        ("services/find.ts", "export const find = () => []"),
        ("services/report.ts", "export const report = () => []"),
    ]);

    // `lib/roles.ts` is only for the middleware of another path, in a file that is used.
    let (used, only_startup) = split(dir.path(), "GET /search");
    assert_eq!(
        used,
        [
            "LIMIT",
            "SQLite",
            "sqlite3",
            "cors",
            "express",
            "lib/log.ts",
            "lib/setup.ts",
            "lib/utils.ts",
            "models/index.ts",
            "models/product.ts",
            "routes/search.ts",
            "routes/verify.ts",
            "sequelize",
            "server.ts",
            "TITLE",
        ]
        .map(str::to_owned)
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
    );
    for other in [
        "routes/login.ts",
        "lib/sign.ts",
        "lib/roles.ts",
        // Imported by a file that is used, but nothing names it.
        "models/coupon.ts",
        "services/report.ts",
        "pdfkit",
        "JWT_SECRET",
    ] {
        assert!(
            only_startup.iter().any(|l| l == other),
            "{other}: {only_startup:?}"
        );
    }

    // A controller counts only for the function the route names.
    let (used, only_startup) = split(dir.path(), "GET /users");
    assert!(used.iter().any(|l| l == "services/find.ts"), "{used:?}");
    assert!(
        only_startup.iter().any(|l| l == "services/report.ts"),
        "{only_startup:?}"
    );
    assert!(
        only_startup.iter().any(|l| l == "routes/search.ts"),
        "{only_startup:?}"
    );

    // An inline handler brings what it names, not what else the file imports.
    let (used, _) = split(dir.path(), "GET /invoice");
    assert!(used.iter().any(|l| l == "pdfkit"), "{used:?}");
    assert!(!used.iter().any(|l| l == "routes/search.ts"), "{used:?}");

    // Nothing is known about this handler, so nothing is left out, and it is said.
    let (used, only_startup) = split(dir.path(), "GET /unknown");
    assert!(only_startup.is_empty(), "{only_startup:?}");
    assert!(used.iter().any(|l| l == "services/report.ts"), "{used:?}");
    let endpoints = list_endpoints(dir.path()).unwrap();
    let graph = crate::trace(dir.path(), get(&endpoints, "GET /unknown")).unwrap();
    let note = graph.nodes[0].note.as_deref().unwrap_or_default();
    assert!(note.contains("counted as used"), "{note}");
}

#[test]
fn a_name_declared_thousands_of_times_gives_up_and_counts_everything() {
    let many = 4000;
    let declared = "var x = 1;\n".repeat(many);
    let used = "x;".repeat(many);
    let server = format!(
        "const app = require('express')();
         const other = require('./other');
         {declared}
         app.get('/heavy', (req, res) => {{ {used} res.end() }});
         app.listen(3000);"
    );
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5"}}"#),
        ("server.js", &server),
        ("other.js", "module.exports = 1"),
    ]);
    let started = std::time::Instant::now();
    let (used, only_startup) = split(dir.path(), "GET /heavy");
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    assert!(only_startup.is_empty(), "{only_startup:?}");
    assert!(used.iter().any(|l| l == "other.js"), "{used:?}");
}

#[test]
fn the_config_folder_is_copied_for_the_config_package() {
    let dir = project(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5","config":"^3"}}"#,
        ),
        (
            "server.js",
            "const config = require('config'); const app = require('express')();
             app.get('/x', (req, res) => res.json(config.get('a'))); app.listen(3000);",
        ),
        ("config/default.yml", "a: 1"),
        ("config/development.json", "{}"),
        ("config/custom-environment-variables.yml", "a: A"),
        ("config/production.json", "{}"),
        ("config/staging.yml", "a: 1"),
        ("config/local.yml", "password: hunter2"),
        ("config/local-production.json", "{}"),
        ("config/secrets.yml", "a: 1"),
        ("config/README.md", "x"),
    ]);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let plan = crate::plan(dir.path(), get(&endpoints, "GET /x")).unwrap();
    let copied: Vec<&str> = plan
        .files
        .iter()
        .map(String::as_str)
        .filter(|f| f.starts_with("config/"))
        .collect();
    let expected = [
        "config/custom-environment-variables.yml",
        "config/default.yml",
        "config/development.json",
    ];
    assert_eq!(copied, expected);

    // A project that names its environment gets that one's file.
    std::fs::write(
        dir.path().join("proofcell.json"),
        r#"{"env":{"NODE_ENV":"staging"}}"#,
    )
    .unwrap();
    let plan = crate::plan(dir.path(), get(&endpoints, "GET /x")).unwrap();
    assert!(plan.files.iter().any(|f| f == "config/staging.yml"));
    assert!(!plan.files.iter().any(|f| f == "config/development.json"));
}

#[test]
fn an_app_that_reads_its_manifest_gets_all_it_lists() {
    let manifest = r#"{"version":"1.0.0","dependencies":{"express":"^5","unused":"1","mongoose":"8"},
        "devDependencies":{"jest":"1"}}"#;
    let server = "const app = require('express')();
         app.get('/v', (req, res) => res.send(require('./package.json').version)); app.listen(3000);";
    let dir = project(&[("package.json", manifest), ("server.js", server)]);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let plan = crate::plan(dir.path(), get(&endpoints, "GET /v")).unwrap();
    assert_eq!(plan.packages, ["express", "mongoose", "unused"]);
    // Naming the settings file does not get it copied, with or without its sign-in data.
    std::fs::write(dir.path().join(".npmrc"), "registry=https://npm.corp.test/").unwrap();
    std::fs::write(
        dir.path().join("server.js"),
        "require('fs').readFileSync('.npmrc'); const app = require('express')();
         app.get('/v', (req, res) => res.send('1')); app.listen(3000);",
    )
    .unwrap();
    let endpoints = list_endpoints(dir.path()).unwrap();
    let named = crate::plan(dir.path(), get(&endpoints, "GET /v")).unwrap();
    assert!(!named.files.iter().any(|f| f.contains("npmrc")));
    // Listed but never used: no database is started for it.
    assert!(plan.services.is_empty(), "{:?}", plan.services);
}

#[test]
fn a_listed_file_is_copied_if_it_is_there_and_made_up_if_not() {
    let server = "const app = require('express')(); app.get('/x', (req, res) => res.send('1')); app.listen(3000);";
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5"}}"#),
        ("server.js", server),
        ("build/real.js", "1"),
        (
            "proofcell.json",
            r#"{"placeholders":["build/real.js","build/made-up.js","server.js"]}"#,
        ),
    ]);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let endpoint = get(&endpoints, "GET /x");
    let plan = crate::plan(dir.path(), endpoint).unwrap();
    assert_eq!(plan.placeholders, ["build/made-up.js"]);
    assert!(plan.files.iter().any(|f| f == "build/real.js"));
    let graph = trace(dir.path(), endpoint).unwrap();
    let node = |label: &str| graph.nodes.iter().find(|n| n.label == label).unwrap();
    let made_up = node("build/made-up.js");
    assert_eq!(made_up.status, NodeStatus::Mocked);
    assert!(made_up.note.as_ref().unwrap().contains("an empty file"));
    assert_eq!(node("server.js").status, NodeStatus::Real);
}

#[test]
fn a_file_that_is_read_and_not_there_is_shown_as_missing() {
    let server = "const app = require('express')(); const fs = require('fs'); const path = require('path');
         app.get('/x', (req, res) => {
           fs.readFile('dist/i18n/en.json', 'utf8', (e, t) => res.send(t));
           res.sendFile(path.resolve('dist/index.html')); });
         app.get('/y', (req, res) => {
           fs.readFileSync('./there.txt'); fs.writeFileSync('made.txt', '1'); fs.readFileSync('made.txt');
           fs.readFileSync(path.join(__dirname, 'gone', 'y.txt')); fs.readFileSync(process.cwd() + '/gone/z.txt');
           fs.readFileSync('/etc/hostname'); fs.readFileSync('../outside.txt'); fs.readFileSync('.env');
           fs.readFileSync('server.key'); fs.readFileSync('node_modules/a/b.js'); fs.readFileSync(req.query.f);
           fs.existsSync('asked.txt'); res.sendFile('bare.txt'); res.sendFile('at.txt', { root: 'public' }); });
         const other = require('./lib/other');
         app.get('/z', (req, res) => res.send(other.g())); app.listen(3000);";
    let other = "exports.f = () => require('fs').readFileSync(`${__dirname}/../never.txt`);
         exports.g = () => require('fs').readFileSync(__dirname + '/../late.txt');";
    let files = [
        ("package.json", r#"{"dependencies":{"express":"^5"}}"#),
        ("server.js", server),
        ("there.txt", "1"),
        ("lib/other.js", other),
    ];
    let dir = project(&files);
    let endpoints = list_endpoints(dir.path()).unwrap();
    // What is missing, and whether it is certain that the endpoint reads it.
    let missing = |id: &str| -> Vec<(String, bool)> {
        let graph = trace(dir.path(), get(&endpoints, id)).unwrap();
        let nodes = graph.nodes.into_iter();
        let missing = nodes.filter(|n| n.status == NodeStatus::Missing);
        let mut found: Vec<_> = missing
            .map(|n| {
                (
                    n.label,
                    n.used_by_endpoint == Some(true) && !n.use_uncertain,
                )
            })
            .collect();
        found.sort();
        found
    };
    let all = |of_x: bool| {
        [
            ("dist/i18n/en.json", of_x),
            ("dist/index.html", of_x),
            ("gone/y.txt", !of_x),
            ("gone/z.txt", !of_x),
            ("late.txt", false),
        ]
        .map(|(path, used)| (path.to_owned(), used))
    };
    assert_eq!(missing("GET /x"), all(true));
    assert_eq!(missing("GET /y"), all(false));

    let settings = r#"{"placeholders":["dist/i18n/en.json"]}"#;
    std::fs::write(dir.path().join("proofcell.json"), settings).unwrap();
    let graph = trace(dir.path(), get(&endpoints, "GET /x")).unwrap();
    let id = "file:dist/i18n/en.json";
    let node = graph.nodes.iter().find(|n| n.id == id).unwrap();
    assert_eq!(node.status, NodeStatus::Mocked);
    assert!(node.note.as_ref().unwrap().contains("an empty JSON object"));
    let reads = |e: &&pc_core::GraphEdge| e.from == "file:server.js" && e.to == id;
    assert_eq!(graph.edges.iter().filter(reads).count(), 1);
}

#[test]
fn built_files_the_code_names_are_copied() {
    let server = "const path = require('path'); const express = require('express'); const app = express();
         app.use(express.static(path.resolve('web/dist/app')));
         app.get('/x', (req, res) => res.sendFile(path.resolve('build/page.js'))); app.listen(3000);";
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5"}}"#),
        ("server.js", server),
        ("web/dist/app/main.js", "1"),
        ("web/dist/app/index.html", "x"),
        ("web/src/main.ts", "1"),
        ("build/page.js", "1"),
        ("build/other.js", "1"),
    ]);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let plan = crate::plan(dir.path(), get(&endpoints, "GET /x")).unwrap();
    for file in [
        "web/dist/app/main.js",
        "web/dist/app/index.html",
        "build/page.js",
    ] {
        assert!(
            plan.files.iter().any(|f| f == file),
            "{file}: {:?}",
            plan.files
        );
    }
    for file in ["web/src/main.ts", "build/other.js"] {
        assert!(
            !plan.files.iter().any(|f| f == file),
            "{file}: {:?}",
            plan.files
        );
    }
}

#[test]
fn only_addresses_that_are_requested_are_services() {
    let dir = project(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5","axios":"1"}}"#,
        ),
        (
            "server.js",
            r#"
            const express = require('express');
            const axios = require('axios');
            const http = require('node:http');
            const config = require('./config');
            const app = express();
            const api = axios.create({ baseURL: 'https://created.example.com' });
            const HELP = 'https://help.example.com';
            const links = [{ url: 'https://twitter.example.com/x' }];
            app.get('/', async (req, res) => {
                await fetch('https://direct.example.com/a');
                await axios.post(`https://templated.example.com/${req.query.id}`);
                await api.get('/x');
                await fetch(`${config.paymentsUrl}/pay`);
                await downloadToFile('wss://helper.example.com/f');
                res.send('<a href="https://html.example.com">' + HELP + 'https://text.example.com');
                res.redirect('https://redirect.example.com');
            });
            http.createServer((req, res) => res.end('https://served.example.com')).listen(1);
            app.listen(3000);
            "#,
        ),
        (
            "config.js",
            "module.exports = { paymentsUrl: process.env.P || 'https://kept.example.com/v1' };",
        ),
    ]);
    let endpoint = list_endpoints(dir.path()).unwrap().remove(0);
    let graph = crate::trace(dir.path(), &endpoint).unwrap();
    let mut services: Vec<&str> = graph
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Service)
        .map(|n| n.label.as_str())
        .collect();
    services.sort_unstable();
    assert_eq!(
        services,
        [
            "created.example.com",
            "direct.example.com",
            "helper.example.com",
            "kept.example.com",
            "templated.example.com",
        ]
    );
}

#[test]
fn a_service_the_sandbox_cannot_provide_is_shown_as_missing() {
    let root = fixture("engine-missing-service");
    let endpoint = list_endpoints(&root)
        .unwrap()
        .into_iter()
        .find(|e| e.id == "POST /orders")
        .unwrap();
    let plan = plan(&root, &endpoint).unwrap();
    assert!(plan.services.is_empty(), "{plan:?}");
    assert_eq!(plan.env["AMQP_URL"], "amqp://external.invalid");
    let graph = crate::trace(&root, &endpoint).unwrap();
    for missing in ["RabbitMQ", "api.payments.example.com"] {
        assert!(
            graph
                .nodes
                .iter()
                .any(|n| n.label == missing && n.status == pc_core::NodeStatus::Missing),
            "{missing}: {graph:?}"
        );
    }
}

#[test]
fn tsconfig_is_read_with_comments_extends_and_nothing_outside_the_project() {
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5"}}"#),
        (
            "tsconfig.json",
            "/* a */ {\n  \"extends\": \"./config/base\", // b\n  \"include\": [\"src//x\"],\n}\n",
        ),
        (
            "config/base.json",
            r##"{"extends":"../../outside","compilerOptions":{"paths":{"#lib/*":["../src/*"],}}}"##,
        ),
        (
            "server.ts",
            "import express from 'express';\nimport r from '#lib/r.js';\nconst app = express();\napp.use(r);\napp.listen(3000);\n",
        ),
        (
            "src/r.ts",
            "import { Router } from 'express';\nconst r = Router();\nr.get('/aliased', (q, s) => s.end());\nexport default r;\n",
        ),
    ]);
    let ids: Vec<String> = list_endpoints(dir.path())
        .unwrap()
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, ["GET /aliased"]);
}

#[test]
fn a_tsconfig_cannot_pull_a_secret_file_into_the_sandbox() {
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5"}}"#),
        ("tsconfig.json", r#"{"extends":"./secrets.json"}"#),
        ("secrets.json", r#"{"token":"do-not-copy"}"#),
        (
            "server.ts",
            "import express from 'express';\nconst app = express();\napp.get('/', (q, s) => s.end());\napp.listen(3000);\n",
        ),
    ]);
    let endpoint = list_endpoints(dir.path()).unwrap().remove(0);
    let plan = plan(dir.path(), &endpoint).unwrap();
    assert!(plan.files.iter().any(|f| f == "tsconfig.json"), "{plan:?}");
    assert!(!plan.files.iter().any(|f| f == "secrets.json"), "{plan:?}");
}

#[test]
fn a_dependency_from_outside_the_registry_is_shown_as_missing() {
    let dir = project(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5","helper":"git+https://me:hunter2@x.invalid/h.git"}}"#,
        ),
        (
            "server.js",
            "const express = require('express');\nconst helper = require('helper');\nconst app = express();\napp.get('/', (q, s) => helper(s));\napp.listen(3000);\n",
        ),
    ]);
    let endpoint = list_endpoints(dir.path()).unwrap().remove(0);
    let plan = plan(dir.path(), &endpoint).unwrap();
    assert_eq!(plan.packages, ["express"]);
    let graph = crate::trace(dir.path(), &endpoint).unwrap();
    let node = graph.nodes.iter().find(|n| n.label == "helper").unwrap();
    assert_eq!(node.status, pc_core::NodeStatus::Missing);
    let note = node.note.as_deref().unwrap();
    assert!(
        note.starts_with("not installed: ") && !note.contains("hunter2"),
        "{note}"
    );
}
