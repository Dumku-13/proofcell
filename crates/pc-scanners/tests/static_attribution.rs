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

    // db.js and store.js register no route at all: never guess one.
    for finding in &scan.findings {
        if finding
            .file
            .as_deref()
            .is_some_and(|f| f == "db.js" || f == "store.js")
        {
            assert_eq!(
                finding.endpoint_id, None,
                "a shared file with no route must not be attributed: {finding:?}"
            );
        }
    }
}
