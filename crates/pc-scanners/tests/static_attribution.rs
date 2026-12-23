//! Route attribution of static findings, against the real vuln-express
//! fixture: several routes share one file, so a naive file-only match
//! would blame the wrong one.
#![allow(clippy::unwrap_used)]

mod common;

use common::fixtures;
use pc_scanners::run_static;
use uuid::Uuid;

#[test]
fn a_finding_is_attributed_to_its_own_route_not_a_sibling_in_the_same_file() {
    let scan = run_static(&fixtures().join("vuln-express"), Uuid::nil()).unwrap();
    assert!(
        scan.skipped.is_empty(),
        "unexpected skip: {:?}",
        scan.skipped
    );

    let find = |rule: &str, file: &str| {
        scan.findings
            .iter()
            .find(|f| f.rule_id == rule && f.file.as_deref() == Some(file))
            .unwrap_or_else(|| panic!("expected a {rule} finding in {file}"))
    };

    let cmdi = find("static.command-injection", "routes/tools.js");
    assert_eq!(cmdi.endpoint_id.as_deref(), Some("POST /tools/ping"));

    let traversal = find("static.path-traversal", "routes/tools.js");
    assert_eq!(traversal.endpoint_id.as_deref(), Some("GET /tools/files"));

    let ssrf = find("static.ssrf", "routes/tools.js");
    assert_eq!(ssrf.endpoint_id.as_deref(), Some("GET /tools/fetch"));

    let redirect = find("static.open-redirect", "routes/tools.js");
    assert_eq!(redirect.endpoint_id.as_deref(), Some("GET /tools/go"));

    // store.js registers no route: the finding belongs to the one whose input gets there.
    let shared = find("static.regex-injection", "store.js");
    assert_eq!(shared.endpoint_id.as_deref(), Some("POST /users/login"));
    let read_at = &shared.evidence.trace[0];
    assert_eq!(read_at.file, "routes/users.js");
}

fn write(dir: &std::path::Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let full = dir.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
}

fn sqli_endpoint_id(findings: &[pc_core::Finding]) -> Option<String> {
    findings
        .iter()
        .find(|f| f.rule_id == "static.sqli")
        .unwrap_or_else(|| panic!("expected a static.sqli finding: {findings:?}"))
        .endpoint_id
        .clone()
}

#[test]
fn a_helper_called_from_a_later_route_is_not_blamed_on_an_earlier_one() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[(
            "server.js",
            r#"const express = require("express");
const db = require("./db");
const router = express.Router();
router.get("/a", (req, res) => res.send("ok"));
function lookup(req) {
  return db.query("SELECT * FROM x WHERE y=" + req.query.q);
}
router.get("/b", (req, res) => res.json(lookup(req)));
module.exports = router;
require("express")().use(router).listen(3000);
"#,
        )],
    );
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert_eq!(
        sqli_endpoint_id(&scan.findings),
        None,
        "a helper between two routes, called from the later one, must not be blamed on the earlier one"
    );
}

#[test]
fn a_named_handler_belongs_to_its_endpoint_unless_two_share_it() {
    let attributed = |second: &str| {
        let dir = tempfile::tempdir().unwrap();
        let source = format!(
            r#"const express = require("express");
const db = require("./db");
const router = express.Router();
function handler(req, res) {{
  res.json(db.query("SELECT * FROM x WHERE y=" + req.query.q));
}}
router.get("/a", handler);
router.get("/b", {second});
module.exports = router;
require("express")().use(router).listen(3000);
"#
        );
        write(dir.path(), &[("server.js", &source)]);
        let scan = run_static(dir.path(), Uuid::nil()).unwrap();
        sqli_endpoint_id(&scan.findings)
    };
    let alone = attributed(r#"(req, res) => res.send("ok")"#);
    assert_eq!(alone.as_deref(), Some("GET /a"));
    assert_eq!(
        attributed("handler"),
        None,
        "naming one would clear the other"
    );
}

#[test]
fn router_use_middleware_after_a_route_is_not_attributed() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[(
            "server.js",
            r#"const express = require("express");
const db = require("./db");
const router = express.Router();
router.get("/a", (req, res) => res.send("ok"));
router.use((req, res, next) => {
  db.query("SELECT * FROM x WHERE y=" + req.query.q);
  next();
});
router.get("/b", (req, res) => res.send("ok"));
module.exports = router;
require("express")().use(router).listen(3000);
"#,
        )],
    );
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert_eq!(
        sqli_endpoint_id(&scan.findings),
        None,
        "middleware registered with router.use after a route must not be attributed to it"
    );
}

#[test]
fn two_routes_sharing_one_source_line_are_not_attributed() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[(
            "server.js",
            r#"const express = require("express");
const db = require("./db");
const router = express.Router();
router.get("/a", (req, res) => res.json(db.query("SELECT * FROM x WHERE y=" + req.query.q))); router.get("/b", (req, res) => res.send("ok"));
module.exports = router;
require("express")().use(router).listen(3000);
"#,
        )],
    );
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert_eq!(
        sqli_endpoint_id(&scan.findings),
        None,
        "two routes registered on the exact same line must not be guessed between"
    );
}

#[test]
fn route_builder_get_and_post_are_each_attributed_to_their_own_verb() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[(
            "server.js",
            r#"const express = require("express");
const db = require("./db");
const router = express.Router();
router
  .route("/x")
  .get((req, res) => res.json(db.query("SELECT * FROM x WHERE y=" + req.query.q)))
  .post((req, res) => res.send("ok"));
module.exports = router;
require("express")().use(router).listen(3000);
"#,
        )],
    );
    let scan = run_static(dir.path(), Uuid::nil()).unwrap();
    assert_eq!(
        sqli_endpoint_id(&scan.findings),
        Some("GET /x".to_owned()),
        "the sqli is in GET's own handler, not POST's"
    );
}
