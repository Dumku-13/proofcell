//! `fixtures/engine-fastapi-*`: the exact endpoints, inputs, plan and map. The expected
//! values are what the fixtures' code says, as FastAPI would serve it.

use crate::testing::fixture;
use crate::{Workspace, load_config};
use pc_core::{Endpoint, NodeKind, NodeStatus, ParamLocation, ServiceKind, Stack};

use ParamLocation::{Body, Cookie, File, Header, Path, Query};

type Expected<'a> = (&'a str, &'a [&'a str], &'a [(ParamLocation, &'a str)]);

/// Every endpoint with its dependencies and inputs, nothing more and nothing less.
fn lists(workspace: &Workspace, expected: &[Expected<'_>]) {
    let found = workspace.endpoints();
    let mut ids: Vec<&str> = found.iter().map(|e| e.id.as_str()).collect();
    let mut wanted: Vec<&str> = expected.iter().map(|e| e.0).collect();
    ids.sort_unstable();
    wanted.sort_unstable();
    assert_eq!(ids, wanted);
    for (id, middlewares, inputs) in expected {
        let endpoint = of(&found, id);
        assert_eq!(endpoint.middlewares, *middlewares, "{id}");
        let mut got: Vec<(ParamLocation, &str)> = endpoint
            .params
            .iter()
            .map(|p| (p.location, p.name.as_str()))
            .collect();
        let mut want = inputs.to_vec();
        got.sort_by_key(|(l, n)| (format!("{l:?}"), *n));
        want.sort_by_key(|(l, n)| (format!("{l:?}"), *n));
        assert_eq!(got, want, "{id}");
    }
}

fn of<'a>(found: &'a [Endpoint], id: &str) -> &'a Endpoint {
    found
        .iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("no {id}"))
}

fn sorted(mut list: Vec<String>) -> Vec<String> {
    list.sort_unstable();
    list
}

#[test]
fn routers_nested_and_mounted() {
    let root = fixture("engine-fastapi-routers");
    let workspace = Workspace::open(&root).unwrap();
    let token = (Header, "authorization");
    let key = (Header, "X-Api-Key");
    lists(
        &workspace,
        &[
            ("GET /", &[], &[]),
            ("GET /health", &[], &[]),
            ("HEAD /health", &[], &[]),
            (
                "POST /api/users/login",
                &[],
                &[(Body, "name"), (Body, "pin")],
            ),
            (
                "GET /api/users/me",
                &["current_user"],
                &[(Cookie, "session"), token],
            ),
            (
                "GET /api/users/:user_id",
                &["current_user", "pagination"],
                &[
                    (Path, "user_id"),
                    (Query, "skip"),
                    (Query, "limit"),
                    (Query, "q"),
                    (Header, "x-request-id"),
                    token,
                ],
            ),
            (
                "PUT /api/users/:user_id",
                &["current_user"],
                &[
                    (Path, "user_id"),
                    (Query, "notify"),
                    // One model alone: its fields are the body, those of its base too.
                    (Body, "name"),
                    (Body, "age"),
                    (Body, "address.city"),
                    (Body, "address.country"),
                    (Body, "color"),
                    token,
                ],
            ),
            (
                "GET /api/items/",
                &["require_key"],
                &[(Query, "color"), (Query, "limit"), key],
            ),
            (
                "POST /api/items/",
                &["require_key"],
                // Two parts of one body: each model is under the name of its parameter.
                &[
                    (Body, "item.sku"),
                    (Body, "item.quantity"),
                    (Body, "item.tags"),
                    (Body, "note"),
                    key,
                ],
            ),
            (
                "GET /api/items/files/*name",
                &["require_key"],
                &[(Path, "name"), key],
            ),
            (
                "GET /api/items/:item_id/variants/:variant_id",
                &["require_key"],
                &[(Path, "item_id"), (Path, "variant_id"), key],
            ),
            ("GET /admin/stats", &["require_admin"], &[token]),
            (
                "DELETE /admin/users/:user_id",
                &["require_admin"],
                &[(Path, "user_id"), token],
            ),
        ],
    );

    let found = workspace.endpoints();
    let plan = workspace
        .plan(of(&found, "GET /api/users/:user_id"))
        .unwrap();
    assert_eq!(plan.stack, Stack::Fastapi);
    assert_eq!(plan.entry, "app/main.py");
    assert_eq!(plan.asgi.as_deref(), Some("app.main:app"));
    assert_eq!(
        sorted(plan.files),
        [
            "app/__init__.py",
            "app/admin.py",
            "app/api/__init__.py",
            "app/api/users.py",
            "app/deps.py",
            "app/main.py",
            "app/schemas.py",
        ]
    );
    assert_eq!(
        sorted(plan.stub_modules),
        ["app/api/health.py", "app/api/items.py"]
    );
    for name in ["JWT_SECRET", "SERVICE_KEY"] {
        assert!(plan.env[name].starts_with("pc-fake"), "{:?}", plan.env);
    }
    assert!(plan.services.is_empty());
    // `import jwt` is the package PyJWT.
    for name in ["fastapi", "pyjwt", "pydantic"] {
        assert!(
            plan.packages.iter().any(|p| p == name),
            "{:?}",
            plan.packages
        );
    }
    assert_eq!(
        load_config(&root).unwrap().entry.as_deref(),
        Some("app.main:app")
    );
}

#[test]
fn a_src_layout_with_a_factory() {
    let workspace = Workspace::open(&fixture("engine-fastapi-src")).unwrap();
    lists(
        &workspace,
        &[
            (
                "GET /v1/notes",
                &[],
                &[(Query, "tag"), (Header, "accept-language")],
            ),
            ("POST /v1/notes", &[], &[(Body, "title"), (Body, "body")]),
            ("POST /v1/upload", &[], &[(File, "file"), (File, "label")]),
            ("POST /v1/raw", &[], &[(Body, "owner"), (Cookie, "trace")]),
        ],
    );

    let found = workspace.endpoints();
    let add = of(&found, "POST /v1/notes");
    assert!(add.params.iter().all(|p| p.form), "{:?}", add.params);
    let raw = of(&found, "POST /v1/raw");
    assert!(raw.params.iter().all(|p| !p.form), "{:?}", raw.params);

    let plan = workspace.plan(of(&found, "GET /v1/notes")).unwrap();
    assert_eq!(plan.entry, "src/notes/main.py");
    assert_eq!(plan.asgi.as_deref(), Some("notes.main:app"));
    assert_eq!(plan.env["PYTHONPATH"], "src");
    assert_eq!(
        sorted(plan.files),
        [
            "src/notes/__init__.py",
            "src/notes/data/seed.json",
            "src/notes/main.py",
            "src/notes/routes.py",
            "src/notes/templates/index.html",
        ]
    );
    for name in ["fastapi", "jinja2", "python-multipart"] {
        assert!(
            plan.packages.iter().any(|p| p == name),
            "{:?}",
            plan.packages
        );
    }
}

#[test]
fn sqlalchemy_on_postgres_with_settings() {
    let workspace = Workspace::open(&fixture("engine-fastapi-db")).unwrap();
    lists(
        &workspace,
        &[
            ("GET /products", &["get_db"], &[(Query, "limit")]),
            (
                "GET /products/:product_id",
                &["get_db"],
                &[(Path, "product_id")],
            ),
            ("GET /ping", &[], &[]),
        ],
    );

    let found = workspace.endpoints();
    let products = of(&found, "GET /products");
    let plan = workspace.plan(products).unwrap();
    assert_eq!(plan.asgi.as_deref(), Some("app.main:app"));
    assert_eq!(
        sorted(plan.files.clone()),
        [
            "app/__init__.py",
            "app/config.py",
            "app/db.py",
            "app/main.py",
            "app/models.py",
        ]
    );
    let kinds: Vec<ServiceKind> = plan.services.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, [ServiceKind::Postgres]);
    assert_eq!(plan.services[0].env, "SHOP_DATABASE_URL");
    assert_eq!(plan.services[0].seed.as_deref(), Some("db/init.sql"));
    let url = &plan.env["SHOP_DATABASE_URL"];
    assert!(url.starts_with("postgresql://"), "{url}");
    assert!(plan.env["SHOP_SECRET_KEY"].starts_with("pc-fake"));
    for name in [
        "fastapi",
        "sqlalchemy",
        "pydantic-settings",
        "psycopg2-binary",
    ] {
        assert!(
            plan.packages.iter().any(|p| p == name),
            "{:?}",
            plan.packages
        );
    }

    let map = workspace.trace(products).unwrap();
    let node = |kind: NodeKind, label: &str| {
        let found = map
            .nodes
            .iter()
            .find(|n| n.kind == kind && n.label == label);
        found.unwrap_or_else(|| panic!("no {kind:?} {label}"))
    };
    let database = node(NodeKind::Database, "PostgreSQL");
    assert_eq!(database.status, NodeStatus::Mocked);
    assert_eq!(database.used_by_endpoint, Some(true));
    assert_eq!(
        node(NodeKind::Package, "sqlalchemy").status,
        NodeStatus::Real
    );
    assert_eq!(
        node(NodeKind::Env, "SHOP_SECRET_KEY").status,
        NodeStatus::Mocked
    );
    assert_eq!(
        node(NodeKind::File, "app/models.py").used_by_endpoint,
        Some(true)
    );
}
