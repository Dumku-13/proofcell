//! What counts as used when a file is reached through one of its names.

use crate::testing::project;
use crate::{list_endpoints, trace};
use pc_core::NodeKind;

/// Files the endpoint `GET /x` certainly uses, when `server` registers it.
fn used(server: &str, files: &[(&str, &str)]) -> Vec<String> {
    let mut used: Vec<String> = marked(server, files)
        .into_iter()
        .filter_map(|(file, sure)| sure.then_some(file))
        .collect();
    used.sort();
    used
}

/// Every file counted as used, and whether that is certain.
fn marked(server: &str, files: &[(&str, &str)]) -> Vec<(String, bool)> {
    let mut all = vec![
        ("package.json", r#"{"dependencies":{"express":"^5"}}"#),
        ("server.js", server),
    ];
    all.extend_from_slice(files);
    let dir = project(&all);
    let endpoints = list_endpoints(dir.path()).unwrap();
    let endpoint = endpoints.iter().find(|e| e.id == "GET /x").unwrap();
    let graph = trace(dir.path(), endpoint).unwrap();
    graph
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::File && n.used_by_endpoint == Some(true))
        .map(|n| (n.label.clone(), !n.use_uncertain))
        .filter(|(label, _)| label != "server.js" && label != "package.json")
        .collect()
}

/// An endpoint whose handler runs `body` after `head`, with `lib.js` beside it.
fn through(head: &str, body: &str, lib: &str) -> Vec<String> {
    let handler = format!("{head}\nexports.handle = (req, res) => {{ {body} }}");
    used(
        "const app = require('express')()
         const { handle } = require('./handler')
         app.get('/x', handle)
         app.listen(3000)",
        &[
            ("handler.js", &handler),
            ("lib.js", lib),
            ("a.js", "exports.a = () => 1"),
            ("b.js", "exports.b = () => 2"),
        ],
    )
}

/// `one` needs `a.js`, `two` needs `b.js`.
const COMMONJS: &str = "const { a } = require('./a')
    const { b } = require('./b')
    exports.one = () => a()
    exports.two = () => b()";

const ONLY_A: [&str; 3] = ["a.js", "handler.js", "lib.js"];
const BOTH: [&str; 4] = ["a.js", "b.js", "handler.js", "lib.js"];

#[test]
fn only_what_the_named_export_needs_counts() {
    for (head, body) in [
        ("const lib = require('./lib')", "res.send(lib.one())"),
        ("const lib = require('./lib')", "res.send(lib['one']())"),
        ("const { one } = require('./lib')", "res.send(one())"),
        (
            "const { one: first } = require('./lib')",
            "res.send(first())",
        ),
        ("const one = require('./lib').one", "res.send(one())"),
        ("", "res.send(require('./lib').one())"),
        ("", "const lib = require('./lib'); res.send(lib.one())"),
    ] {
        assert_eq!(through(head, body, COMMONJS), ONLY_A, "{head} {body}");
    }
    let object = "const { a } = require('./a')
        const { b } = require('./b')
        function one () { return a() }
        module.exports = { one, two: () => b() }";
    let head = "const lib = require('./lib')";
    assert_eq!(through(head, "res.send(lib.one())", object), ONLY_A);
}

#[test]
fn a_module_that_is_handed_on_or_read_by_a_computed_name_counts_whole() {
    let head = "const lib = require('./lib')";
    for body in [
        "res.send(lib[req.query.name]())",
        "run(lib)",
        "const other = lib; res.send(other.one())",
        "res.send(Object.keys(lib))",
        "const { ...rest } = lib; res.send(rest)",
        "res.send(lib.missing())",
    ] {
        assert_eq!(through(head, body, COMMONJS), BOTH, "{body}");
    }
    assert_eq!(through("", "require('./lib')(req)", COMMONJS), BOTH);
}

#[test]
fn a_module_that_exports_in_an_unusual_way_counts_whole() {
    let head = "const lib = require('./lib')";
    for lib in [
        "const { a } = require('./a')
         Object.assign(module.exports, { one: a, two: require('./b') })",
        "const { a } = require('./a')
         const { b } = require('./b')
         exports.one = () => a()
         setup(exports, b)",
        "const { a } = require('./a')
         exports.one = () => a()
         exports.init = () => { exports.two = require('./b') }",
        "const { a } = require('./a')
         module.exports.one = function () { return this.two() || a() }
         module.exports.two = require('./b').b",
        "const { a } = require('./a')
         const name = 'two'
         module.exports = { one: a, [name]: require('./b') }",
        "const { a } = require('./a')
         const b = require('./b')
         module.exports = { one: a, ...b }",
    ] {
        assert_eq!(through(head, "res.send(lib.one())", lib), BOTH, "{lib}");
    }
}

#[test]
fn one_export_may_call_another_of_its_own_file() {
    let lib = "const { a } = require('./a')
        const { b } = require('./b')
        exports.one = () => exports.two()
        exports.two = () => b()
        exports.three = () => a()";
    let head = "const lib = require('./lib')";
    assert_eq!(
        through(head, "res.send(lib.one())", lib),
        ["b.js", "handler.js", "lib.js"]
    );
}

#[test]
fn what_loading_a_file_does_counts_with_any_of_its_exports() {
    let head = "const lib = require('./lib')";
    for lib in [
        // Registered at load time.
        "const { a } = require('./a')
         const { b } = require('./b')
         const hooks = []
         hooks.push(b)
         exports.one = () => a(hooks)",
        // Registered by a function that something else calls at start-up.
        "const { a } = require('./a')
         const table = {}
         exports.init = () => { table.b = require('./b') }
         exports.one = () => a(table[req])",
        "const { a } = require('./a')
         const { b } = require('./b')
         let impl
         exports.init = () => { impl = b }
         exports.one = () => a(impl)",
        "const { a } = require('./a')
         const { b } = require('./b')
         const table = new Map()
         function init () { table.set('b', () => b()) }
         exports.init = init
         exports.one = () => a(table.get('b'))",
    ] {
        assert_eq!(through(head, "res.send(lib.one())", lib), BOTH, "{lib}");
    }
    // Data put aside by a function does not bring that function's imports.
    let lib = "const { a } = require('./a')
        const { b } = require('./b')
        const seen = []
        exports.one = () => a(seen)
        exports.two = (x) => { b(); seen.push({ x, at: new Date() }) }";
    assert_eq!(through(head, "res.send(lib.one())", lib), ONLY_A);
}

#[test]
fn es_modules_are_followed_through_re_exports_and_defaults() {
    let server = "import express from 'express'
        import { handle } from './handler'
        const app = express()
        app.get('/x', handle)
        app.listen(3000)";
    let files = [
        ("a.js", "export const a = () => 1"),
        ("b.js", "export const b = () => 2"),
        (
            "one.js",
            "import { a } from './a'
             export function one () { return a() }",
        ),
        (
            "two.js",
            "import { b } from './b'
             export function two () { return b() }",
        ),
        ("stars.js", "export * from './one'\nexport * from './two'"),
        (
            "named.js",
            "export { one as first } from './one'\nexport { two } from './two'
             export * as deeper from './two'",
        ),
        (
            "object.js",
            "import { one } from './one'
             export default { one }",
        ),
    ];
    let with = |import: &str, call: &str| {
        let handler = format!("{import}\nexport const handle = (req, res) => res.send({call})");
        let mut all = files.to_vec();
        all.push(("handler.js", &handler));
        used(server, &all)
    };
    assert_eq!(
        with("import * as lib from './stars'", "lib.one()"),
        ["a.js", "handler.js", "one.js", "stars.js"]
    );
    assert_eq!(
        with("import { first } from './named'", "first()"),
        ["a.js", "handler.js", "named.js", "one.js"]
    );
    assert_eq!(
        with("import { deeper } from './named'", "deeper.two()"),
        ["b.js", "handler.js", "named.js", "two.js"]
    );
    assert_eq!(
        with("import lib from './object'", "lib.one()"),
        ["a.js", "handler.js", "object.js", "one.js"]
    );
    assert_eq!(
        with("", "(await import('./stars')).one()"),
        ["a.js", "handler.js", "one.js", "stars.js"]
    );
    let all = with("", "import('./stars').then((lib) => lib.one())");
    assert!(all.iter().any(|f| f == "b.js"), "{all:?}");
}

#[test]
fn a_default_import_of_a_commonjs_module_is_read_by_member() {
    let server = "import express from 'express'
        import { handle } from './handler'
        const app = express()
        app.get('/x', handle)
        app.listen(3000)";
    let handler = "import lib from './lib'
        export const handle = (req, res) => res.send(lib.one())";
    let files = [
        ("handler.js", handler),
        ("lib.js", COMMONJS),
        ("a.js", "exports.a = () => 1"),
        ("b.js", "exports.b = () => 2"),
    ];
    assert_eq!(used(server, &files), ONLY_A);
}

#[test]
fn a_file_built_to_be_slow_is_given_up_on_quickly_and_counted() {
    // One name declared many times, then stored many times into a variable.
    let lib = format!(
        "const {{ a }} = require('./a')
         const {{ b }} = require('./b')
         const table = []
         {}
         function keep () {{ {} }}
         exports.one = () => a(table)
         exports.two = () => b()",
        "var x = 1;\n".repeat(3000),
        "table.push(x);".repeat(3000),
    );
    let started = std::time::Instant::now();
    let found = through("const lib = require('./lib')", "res.send(lib.one())", &lib);
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    assert!(found.iter().any(|f| f == "a.js"), "{found:?}");
}

#[test]
fn a_file_only_reached_as_a_whole_stays_used_and_is_marked_unsure() {
    let mut found = marked(
        "const app = require('express')()
         const { handle } = require('./handler')
         const other = require('./other')
         app.get('/x', handle)
         app.get('/y', other)
         app.listen(3000)",
        &[
            (
                "handler.js",
                "const lib = require('./lib')
                 exports.handle = (req, res) => res.send(lib.one())",
            ),
            ("lib.js", COMMONJS),
            ("a.js", "exports.a = () => 1"),
            ("b.js", "exports.b = () => 2"),
            ("other.js", "module.exports = (req, res) => res.end()"),
        ],
    );
    found.sort();
    let expected = [
        ("a.js", true),
        ("b.js", false),
        ("handler.js", true),
        ("lib.js", true),
    ];
    // `other.js` serves another route: neither rule reaches it.
    assert_eq!(found, expected.map(|(f, sure)| (f.to_owned(), sure)));
}

/// Asserts that `b.js` is certainly used when the handler calls `lib.one()`.
fn brings_b(lib: &str, more: &[(&str, &str)]) {
    let mut files = vec![
        (
            "handler.js",
            "const lib = require('./lib')
             exports.handle = (req, res) => res.send(lib.one())",
        ),
        ("lib.js", lib),
        ("a.js", "exports.a = () => 1"),
        ("b.js", "exports.b = () => 2"),
    ];
    files.extend_from_slice(more);
    let found = used(
        "const app = require('express')()
         const { handle } = require('./handler')
         app.get('/x', handle)
         app.listen(3000)",
        &files,
    );
    assert!(found.iter().any(|f| f == "b.js"), "{lib}: {found:?}");
}

/// `b.js` changes something just by being loaded.
const ASSOCIATES: &str = "const { Order, User } = require('./models')
    Order.belongsTo(User)";

#[test]
fn what_modules_do_when_loaded_counts_also_when_nothing_of_theirs_is_named() {
    let models = ("models.js", "exports.Order = {}\nexports.User = {}");
    for lib in [
        "const setup = require('./b')
         exports.one = () => 1",
        "if (process.env.ASSOCIATE) { require('./b') }
         exports.one = () => 1",
        "try { require('./b') } catch {}
         exports.one = () => 1",
    ] {
        let found = [("b.js", ASSOCIATES), models];
        let mut files = vec![
            (
                "handler.js",
                "const lib = require('./lib')
                 exports.handle = (req, res) => res.send(lib.one())",
            ),
            ("lib.js", lib),
        ];
        files.extend_from_slice(&found);
        let found = used(
            "const app = require('express')()
             const { handle } = require('./handler')
             app.get('/x', handle)
             app.listen(3000)",
            &files,
        );
        assert!(found.iter().any(|f| f == "b.js"), "{lib}: {found:?}");
    }
}

#[test]
fn loading_reaches_through_re_exports_and_modules_between() {
    let server = "import express from 'express'
        import { handle } from './handler'
        const app = express()
        app.get('/x', handle)
        app.listen(3000)";
    for lib in [
        "export * from './assoc'\nexport const one = () => 1",
        "import { other } from './assoc'\nexport { other }\nexport const one = () => 1",
        "import './middle'\nexport const one = () => 1",
        "import { thing } from './middle'\nexport const one = () => 1",
    ] {
        let found = used(
            server,
            &[
                (
                    "handler.js",
                    "import { one } from './lib'
                     export const handle = (req, res) => res.send(one())",
                ),
                ("lib.js", lib),
                ("middle.js", "import './assoc'\nexport const thing = 1"),
                (
                    "assoc.js",
                    "import { Order, User } from './models'
                     Order.belongsTo(User)
                     export const other = 1",
                ),
                (
                    "models.js",
                    "export const Order = {}\nexport const User = {}",
                ),
            ],
        );
        assert!(found.iter().any(|f| f == "assoc.js"), "{lib}: {found:?}");
    }
}

#[test]
fn functions_that_register_into_another_module_count() {
    let bus = (
        "bus.js",
        "const all = []\nexports.on = (n, f) => all.push(f)",
    );
    for lib in [
        "const passport = require('passport')
         const { b } = require('./b')
         exports.configure = () => passport.use(new Strategy(b))
         exports.one = () => 1",
        "const bus = require('./bus')
         const { b } = require('./b')
         exports.configure = function () { bus.on('x', b) }
         exports.one = () => 1",
    ] {
        brings_b(lib, &[bus]);
    }
}

#[test]
fn an_exported_object_may_call_itself_through_this() {
    for lib in [
        "const { b } = require('./b')
         module.exports = { one () { return this.two() }, two: () => b() }",
        "const { b } = require('./b')
         module.exports = { one: function () { return this.two() }, two () { return b() } }",
        "const { b } = require('./b')
         function one () { return this.two() }
         function two () { return b() }
         module.exports = { one, two }",
    ] {
        brings_b(lib, &[]);
    }
}

#[test]
fn writes_deeper_into_an_export_belong_to_it() {
    for lib in [
        "const { b } = require('./b')
         exports.one = () => new exports.Svc().run()
         exports.Svc = function () {}
         exports.Svc.prototype.run = () => b()",
        "exports.one = () => exports.one.helper()
         exports.one.helper = require('./b').b",
        "exports.one = () => 1
         exports.one.helper = require('./b').b",
    ] {
        brings_b(lib, &[]);
    }
}

#[test]
fn state_filled_later_and_replaced_exports_count() {
    for lib in [
        "const { b } = require('./b')
         exports.table = {}
         exports.init = () => { exports.table.b = b }
         exports.one = () => exports.table.b()",
        "const { b } = require('./b')
         function registry () {}
         exports.init = () => { registry.b = b }
         exports.one = () => registry.b()",
        "let impl
         exports.init = () => { ({ b: impl } = require('./b')) }
         exports.one = () => impl()",
        "exports.one = () => 1
         module.exports = require('./b')",
    ] {
        brings_b(lib, &[]);
    }
}

#[test]
fn a_default_import_reads_what_commonjs_adds_to_its_export() {
    let server = "import express from 'express'
        import { handle } from './handler'
        const app = express()
        app.get('/x', handle)
        app.listen(3000)";
    let found = used(
        server,
        &[
            (
                "handler.js",
                "import lib from './lib'
                 export const handle = (req, res) => res.send(lib.other())",
            ),
            (
                "lib.js",
                "const { b } = require('./b')
                 const api = { one: () => 1 }
                 module.exports = api
                 module.exports.other = () => b()",
            ),
            ("b.js", "exports.b = () => 2"),
        ],
    );
    assert!(found.iter().any(|f| f == "b.js"), "{found:?}");
}

#[test]
fn a_typescript_import_alias_is_followed() {
    let server = "import express from 'express'
        import { handle } from './handler'
        const app = express()
        app.get('/x', handle)
        app.listen(3000)";
    let found = used(
        server,
        &[
            (
                "handler.ts",
                "import * as ns from './lib'
                 import b = ns.b
                 export const handle = (req, res) => res.send(b())",
            ),
            ("lib.ts", "export { b } from './b'"),
            ("b.ts", "export const b = () => 2"),
        ],
    );
    assert!(found.iter().any(|f| f == "b.ts"), "{found:?}");
}

#[test]
fn functions_handed_to_a_validator_run_for_the_endpoint() {
    let files = [
        ("a.js", "exports.a = () => 1"),
        ("b.js", "exports.b = () => 2"),
    ];
    let with = |chain: &str| {
        let server = format!(
            "const app = require('express')()
             const {{ body, param }} = require('express-validator')
             app.get('/x', {chain}, (req, res) => res.end())
             app.listen(3000)"
        );
        used(&server, &files)
    };
    let (a, b) = ("(v) => require('./a').a(v)", "(v) => require('./b').b(v)");
    // The function comes from outside the registration.
    let mounted = format!(
        "const app = require('express')()
         const {{ body }} = require('express-validator')
         function mount(app, check) {{ app.get('/x', body('m').custom(check), (req, res) => res.end()) }}
         mount(app, {a})
         app.listen(3000)"
    );
    assert_eq!(used(&mounted, &files), ["a.js"]);
    assert_eq!(with(&format!("body('m').custom({a})")), ["a.js"]);
    assert_eq!(
        with(&format!("body('m').isEmail().custom({a}).bail()")),
        ["a.js"]
    );
    let two = format!("[body('m').custom({a}), param('n').optional().custom({b}).trim()]");
    assert_eq!(with(&two), ["a.js", "b.js"]);
}

#[test]
fn a_number_or_pattern_that_is_returned_first_hides_no_middleware() {
    for early in ["0", "/x/", "-1"] {
        let reads = format!(
            "const app = require('express')()
             const make = on => {{ if (!on) return {early}; return (req, res, next) => {{ req.query.q; next() }} }}
             app.get('/x', make(true), (req, res) => res.end())
             app.listen(3000)"
        );
        let dir = project(&[("package.json", "{}"), ("server.js", &reads)]);
        let endpoints = list_endpoints(dir.path()).unwrap();
        let names: Vec<&str> = endpoints[0].params.iter().map(|p| &*p.name).collect();
        assert_eq!(names, ["q"], "{early}");
        let server = format!(
            "const app = require('express')()
             const make = (on) => {{ if (!on) {{ return {early} }} return (req, res, next) => require('./a').a() }}
             app.get('/x', make(true), (req, res) => res.end())
             app.listen(3000)"
        );
        assert_eq!(
            used(&server, &[("a.js", "exports.a = () => 1")]),
            ["a.js"],
            "{early}"
        );
    }
}
