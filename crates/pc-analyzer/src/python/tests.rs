use crate::testing::project;
use crate::{Workspace, load_config};
use pc_core::{Endpoint, ParamLocation, Stack};

const MAIN: &str = r#"
import os
from fastapi import FastAPI

from app.api import router as api_router
from app import health

app = FastAPI()
app.include_router(api_router, prefix="/api")
app.include_router(health.router)

@app.get("/")
def index():
    return {"ok": True}
"#;

const API: &str = r#"
from fastapi import APIRouter, Depends

from .orders import router as orders_router
from .. import auth

router = APIRouter()
router.include_router(
    orders_router, prefix="/orders", dependencies=[Depends(auth.current_user)]
)
"#;

const ORDERS: &str = r#"
from typing import Annotated, Literal

from fastapi import APIRouter, Depends, Header, Query
from pydantic import BaseModel, Field

from ..auth import require_admin
from ..db import get_session

router = APIRouter(tags=["orders"])

class Address(BaseModel):
    city: str
    zip_code: str = "10115"

class OrderIn(BaseModel):
    sku: str
    quantity: int = Field(1, ge=1, le=10)
    state: Literal["new", "paid"] = "new"
    ship_to: Address

@router.get("/{order_id}")
def read_order(
    order_id: int,
    verbose: bool = False,
    fields: Annotated[str | None, Query(alias="f")] = None,
    x_trace: str = Header(None),
    session=Depends(get_session),
):
    return order_id

@router.post("/", dependencies=[Depends(require_admin)], status_code=201)
async def create_order(order: OrderIn):
    return order

@router.get("/files/{path:path}")
def read_file(path: str):
    return path
"#;

const AUTH: &str = r#"
import os
import jwt
from fastapi import HTTPException, Header

def current_user(authorization: str = Header(...)):
    try:
        return jwt.decode(authorization, os.environ["JWT_SECRET"], algorithms=["HS256"])
    except jwt.PyJWTError:
        raise HTTPException(status_code=401)

def require_admin(authorization: str = Header(...)):
    user = current_user(authorization)
    if user.get("role") != "admin":
        raise HTTPException(status_code=403)
"#;

const DB: &str = r#"
import os
from sqlalchemy import create_engine
from sqlalchemy.orm import Session

engine = create_engine(os.getenv("DATABASE_URL", "postgresql://localhost/shop"))

def get_session():
    with Session(engine) as session:
        yield session
"#;

const HEALTH: &str = r#"
from fastapi import APIRouter

router = APIRouter(prefix="/health")

@router.get("")
def health():
    return "ok"
"#;

fn shop() -> tempfile::TempDir {
    project(&[
        (
            "requirements.txt",
            "fastapi\nPyJWT==2.9.0\nsqlalchemy\npsycopg2-binary\n",
        ),
        ("app/__init__.py", ""),
        ("app/main.py", MAIN),
        ("app/api/__init__.py", API),
        ("app/api/orders.py", ORDERS),
        ("app/auth.py", AUTH),
        ("app/db.py", DB),
        ("app/health.py", HEALTH),
        (".env", "JWT_SECRET=the-real-one"),
    ])
}

fn endpoint<'a>(list: &'a [Endpoint], id: &str) -> &'a Endpoint {
    let ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
    list.iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("no {id} in {ids:?}"))
}

fn inputs(endpoint: &Endpoint) -> Vec<(ParamLocation, &str)> {
    endpoint
        .params
        .iter()
        .map(|p| (p.location, p.name.as_str()))
        .collect()
}

#[test]
fn routers_across_files_get_their_full_paths() {
    let dir = shop();
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    let mut ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            "GET /",
            "GET /api/orders/:order_id",
            "GET /api/orders/files/*path",
            "GET /health",
            "POST /api/orders/",
        ]
    );
    let read = endpoint(&list, "GET /api/orders/:order_id");
    assert_eq!(read.file, "app/api/orders.py");
    assert_eq!(read.handler_file.as_deref(), Some("app/api/orders.py"));
    assert_eq!(read.handler.as_deref(), Some("read_order"));
    assert!(read.handler_line.unwrap() > read.line);
    assert_eq!(read.middlewares, ["current_user", "get_session"]);
    let create = endpoint(&list, "POST /api/orders/");
    assert_eq!(create.middlewares, ["current_user", "require_admin"]);
}

#[test]
fn inputs_come_from_the_signature_and_the_dependencies() {
    use ParamLocation::{Body, Header, Path, Query};
    let dir = shop();
    let list = Workspace::open(dir.path()).unwrap().endpoints();
    let read = endpoint(&list, "GET /api/orders/:order_id");
    assert_eq!(
        inputs(read),
        [
            (Path, "order_id"),
            (Query, "verbose"),
            (Query, "f"),
            (Header, "x-trace"),
            (Header, "authorization"),
        ]
    );
    let create = endpoint(&list, "POST /api/orders/");
    assert_eq!(
        inputs(create),
        [
            (Header, "authorization"),
            (Body, "sku"),
            (Body, "quantity"),
            (Body, "state"),
            (Body, "ship_to.city"),
            (Body, "ship_to.zip_code"),
        ]
    );
    // An endpoint that refuses some callers is told the shape of a value, never one the
    // code speaks of.
    let told = |name: &str| {
        let found = create.params.iter().find(|p| p.name == name).unwrap();
        found.examples.clone()
    };
    assert_eq!(told("quantity"), ["1"]);
    assert!(told("ship_to.zip_code").iter().all(|e| e != "10115"));
}

#[test]
fn an_open_endpoint_is_given_examples() {
    let dir = project(&[(
        "main.py",
        r#"
from enum import Enum
from typing import Literal
from fastapi import FastAPI, Query
from pydantic import BaseModel, Field

app = FastAPI()

class Color(str, Enum):
    RED = "red"
    BLUE = "blue"

class Base(BaseModel):
    color: Color

class Item(Base):
    quantity: int = Field(1, ge=1, le=10)
    zip_code: str = "10115"
    state: Literal["new", "paid"]

@app.post("/items")
def add(item: Item, page: int = Query(ge=3), api_key: str = "abc"):
    return item
"#,
    )]);
    let list = Workspace::open(dir.path()).unwrap().endpoints();
    let add = endpoint(&list, "POST /items");
    let first = |name: &str| {
        let found = add.params.iter().find(|p| p.name == name);
        let found = found.unwrap_or_else(|| panic!("no {name}: {:?}", inputs(add)));
        found.examples.first().cloned()
    };
    assert_eq!(first("color").as_deref(), Some("red"));
    assert_eq!(first("quantity").as_deref(), Some("1"));
    assert_eq!(first("zip_code").as_deref(), Some("10115"));
    assert_eq!(first("state").as_deref(), Some("new"));
    assert_eq!(first("page").as_deref(), Some("3"));
    // Never an example for what is named like a secret.
    assert_eq!(first("api_key"), None);
}

#[test]
fn the_plan_has_what_one_endpoint_needs() {
    let dir = shop();
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    let plan = workspace
        .plan(endpoint(&list, "GET /api/orders/:order_id"))
        .unwrap();
    assert_eq!(plan.stack, Stack::Fastapi);
    assert_eq!(plan.entry, "app/main.py");
    assert_eq!(plan.asgi.as_deref(), Some("app.main:app"));
    for file in [
        "app/__init__.py",
        "app/main.py",
        "app/api/__init__.py",
        "app/api/orders.py",
        "app/auth.py",
        "app/db.py",
    ] {
        assert!(
            plan.files.iter().any(|f| f == file),
            "{file}: {:?}",
            plan.files
        );
    }
    // Only other routes are in it, so an empty router stands in for it.
    assert_eq!(plan.stub_modules, ["app/health.py"]);
    assert!(!plan.files.iter().any(|f| f == ".env"));
    for package in ["fastapi", "pyjwt", "sqlalchemy", "psycopg2-binary"] {
        assert!(
            plan.packages.iter().any(|p| p == package),
            "{:?}",
            plan.packages
        );
    }
    assert!(plan.env["JWT_SECRET"].starts_with("pc-fake"));
    assert!(plan.env["DATABASE_URL"].starts_with("postgresql://"));
    assert_eq!(plan.env["PORT"], "8000");
    assert_eq!(plan.services.len(), 1);
    assert_eq!(plan.services[0].env, "DATABASE_URL");
}

#[test]
fn a_factory_and_a_src_layout() {
    let dir = project(&[
        (
            "src/shop/main.py",
            "from fastapi import FastAPI\nfrom shop.routes import build\n\n\
             def create_app() -> FastAPI:\n    app = FastAPI()\n    build(app)\n    return app\n\n\
             app = create_app()\n",
        ),
        ("src/shop/__init__.py", ""),
        (
            "src/shop/routes.py",
            "from fastapi import APIRouter\n\nitems = APIRouter(prefix='/items')\n\n\
             def list_items():\n    return []\n\n\
             items.add_api_route('/', list_items, methods=['GET', 'HEAD'])\n\n\
             def build(app):\n    app.include_router(items, prefix='/v1')\n",
        ),
    ]);
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    let found = endpoint(&list, "GET /v1/items/");
    assert_eq!(found.handler.as_deref(), Some("list_items"));
    let plan = workspace.plan(found).unwrap();
    assert_eq!(plan.entry, "src/shop/main.py");
    assert_eq!(plan.asgi.as_deref(), Some("shop.main:app"));
    assert_eq!(plan.env["PYTHONPATH"], "src");
    assert_eq!(
        load_config(dir.path()).unwrap().entry.as_deref(),
        Some("shop.main:app")
    );
}

#[test]
fn a_factory_that_nothing_calls() {
    let dir = project(&[(
        "main.py",
        "from fastapi import FastAPI\n\ndef create_app():\n    app = FastAPI()\n\n    \
         @app.get('/ping')\n    def ping():\n        return 'pong'\n\n    return app\n",
    )]);
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    let plan = workspace.plan(endpoint(&list, "GET /ping")).unwrap();
    assert_eq!(plan.asgi.as_deref(), Some("main:create_app"));
}

#[test]
fn the_entry_can_be_named_as_uvicorn_takes_it() {
    let app =
        "from fastapi import FastAPI\napp = FastAPI()\n\n@app.get('/a')\ndef a():\n    pass\n";
    let with = |config: &str| {
        let dir = project(&[
            ("pkg/__init__.py", ""),
            ("pkg/web.py", app),
            ("proofcell.json", config),
        ]);
        load_config(dir.path())
            .map(|c| c.entry)
            .map_err(|e| format!("{e:#}"))
    };
    assert_eq!(
        with(r#"{"entry":"pkg.web:app"}"#).unwrap().as_deref(),
        Some("pkg.web:app")
    );
    assert_eq!(
        with(r#"{"entry":"pkg/web.py"}"#).unwrap().as_deref(),
        Some("pkg/web.py")
    );
    for bad in [r#"{"entry":"pkg.nope:app"}"#, r#"{"entry":"../x.py"}"#] {
        assert!(with(bad).unwrap_err().contains("not a file"));
    }
    assert_eq!(with("{}").unwrap().as_deref(), Some("pkg.web:app"));
}

#[test]
fn settings_classes_say_what_the_environment_must_hold() {
    let dir = project(&[
        (
            "main.py",
            "from fastapi import FastAPI, Depends\nfrom config import settings\n\
             app = FastAPI(title=settings.name)\n\n@app.get('/a')\ndef a():\n    pass\n",
        ),
        (
            "config.py",
            "from typing import Literal\nfrom pydantic import EmailStr, Field\n\
             from pydantic_settings import BaseSettings, SettingsConfigDict\n\n\
             class Settings(BaseSettings):\n    \
             model_config = SettingsConfigDict(env_prefix='SHOP_', env_file='.env')\n    \
             name: str\n    workers: int\n    admin: EmailStr\n    mode: Literal['dev', 'prod']\n    \
             debug: bool = False\n    origins: list[str]\n    region: str = 'eu'\n    \
             key: str = Field(..., alias='API_KEY')\n    later: str | None = None\n\n\
             settings = Settings()\n",
        ),
        ("requirements.txt", "fastapi\npydantic-settings\n"),
    ]);
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    let env = workspace.plan(endpoint(&list, "GET /a")).unwrap().env;
    assert!(env["SHOP_NAME"].starts_with("pc-fake"), "{env:?}");
    assert_eq!(env["SHOP_WORKERS"], "10");
    assert_eq!(env["SHOP_ADMIN"], "user@example.com");
    assert_eq!(env["SHOP_MODE"], "dev");
    assert_eq!(env["SHOP_DEBUG"], "false");
    assert_eq!(env["SHOP_ORIGINS"], "[]");
    assert_eq!(env["SHOP_REGION"], "eu");
    assert!(env["API_KEY"].starts_with("pc-fake"), "{env:?}");
    assert!(!env.contains_key("SHOP_LATER"));
}

#[test]
fn source_that_nests_without_end_is_read_without_crashing() {
    let parens = format!(
        "import os\nfrom fastapi import FastAPI\napp = FastAPI()\nos.getenv({}'A'{})\n",
        "(".repeat(100_000),
        ")".repeat(100_000)
    );
    let calls = format!(
        "from fastapi import FastAPI, Depends\napp = FastAPI()\n\n\
         @app.get('/a')\ndef a(x=Depends(f{})):\n    pass\n",
        "()".repeat(100_000)
    );
    let mut blocks = String::from("from fastapi import FastAPI\napp = FastAPI()\n");
    for depth in 0..1_200 {
        blocks.push_str(&format!("{}if True:\n", " ".repeat(depth)));
    }
    blocks.push_str(&format!("{}pass\n", " ".repeat(1_200)));
    blocks.push_str("class Settings(BaseSettings):\n    name: str\n");
    for source in [parens, calls, blocks] {
        reads_without_crashing(&source);
    }
}

#[test]
fn source_that_is_very_deep_is_read_in_little_time() {
    let attributes = format!("x = a{}\n", ".a".repeat(100_000));
    let calls = format!("x = {}1{}\n", "int(".repeat(100_000), ")".repeat(100_000));
    for deep in [attributes, calls] {
        let started = std::time::Instant::now();
        reads_without_crashing(&format!(
            "from fastapi import FastAPI\napp = FastAPI()\n\n@app.get('/a')\ndef a():\n    {deep}"
        ));
        assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    }
}

/// The plan's packages for an app that imports `shop_internal`, `requests` and `yaml`.
fn packages_with(lists: &[(&str, &str)]) -> Vec<String> {
    let mut files = vec![(
        "main.py",
        "import requests\nimport yaml\nimport shop_internal\nfrom fastapi import FastAPI\n\
         app = FastAPI()\n\n@app.get('/a')\ndef a():\n    pass\n",
    )];
    files.extend_from_slice(lists);
    let dir = project(&files);
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    workspace.plan(endpoint(&list, "GET /a")).unwrap().packages
}

#[test]
fn a_name_that_may_be_private_is_not_taken_from_pypi() {
    const PINS: &str = "fastapi==0.115.0\nrequests==2.32.0\npyyaml==6.0.2\nshop-internal==1.0\n";
    let has = |packages: &[String], name: &str| packages.iter().any(|p| p == name);
    let plain = packages_with(&[("requirements.txt", PINS)]);
    assert!(has(&plain, "shop-internal"), "{plain:?}");

    let private = "--extra-index-url https://pkgs.shop.test/simple\n";
    let other = format!("{private}{PINS}");
    for lists in [
        vec![("requirements.txt", other.as_str())],
        vec![
            ("requirements.txt", PINS),
            (
                "uv.toml",
                "extra-index-url = [\"https://pkgs.shop.test/simple\"]\n",
            ),
        ],
        vec![
            ("requirements.txt", PINS),
            (
                "uv.toml",
                "[[index]]\nurl = \"https://pkgs.shop.test/simple\"\n",
            ),
        ],
        vec![
            ("requirements.txt", PINS),
            (
                "pip.conf",
                "[global]\nindex-url = https://pkgs.shop.test/simple\n",
            ),
        ],
        vec![
            ("requirements.txt", PINS),
            (
                "pyproject.toml",
                "[[tool.pdm.source]]\nname = \"shop\"\nurl = \"https://pkgs.shop.test/simple\"\n",
            ),
        ],
        // What cannot be read may set up another index.
        vec![("requirements.txt", PINS), ("pyproject.toml", "[[[")],
    ] {
        let packages = packages_with(&lists);
        // Nothing unproven, well-known names included; only what FastAPI cannot run without.
        assert!(has(&packages, "fastapi"), "{lists:?}: {packages:?}");
        for name in ["shop-internal", "requests", "pyyaml"] {
            assert!(!has(&packages, name), "{lists:?}: {packages:?}");
        }
    }

    // A lockfile says where each one comes from.
    let lock = r#"
[[package]]
name = "shop-internal"
version = "1.0"
source = { registry = "https://pkgs.shop.test/simple" }
"#;
    let locked = packages_with(&[("requirements.txt", PINS), ("uv.lock", lock)]);
    assert!(!has(&locked, "shop-internal"), "{locked:?}");
}

#[test]
fn a_project_module_in_a_package_does_not_hide_the_library_of_its_name() {
    let dir = project(&[
        ("requirements.txt", "fastapi\nredis==5.0.0\n"),
        ("app/__init__.py", ""),
        ("app/core/__init__.py", ""),
        (
            "app/core/redis.py",
            "import redis\nclient = redis.Redis()\n",
        ),
        (
            "app/main.py",
            "from fastapi import FastAPI\nfrom app.core.redis import client\napp = FastAPI()\n\n\
             @app.get('/a')\ndef a():\n    client.get('a')\n",
        ),
    ]);
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    let plan = workspace.plan(endpoint(&list, "GET /a")).unwrap();
    assert!(
        plan.packages.contains(&"redis".to_owned()),
        "{:?}",
        plan.packages
    );
}

#[test]
fn a_closed_endpoint_tells_only_the_shape_of_a_value() {
    let dir = project(&[
        (
            "roles.py",
            r#"
from enum import Enum

class Role(str, Enum):
    admin = "admin"
    user = "user"

PRIVILEGED = Role.admin
KEY = "letmein"

def is_admin(role):
    return role == PRIVILEGED
"#,
        ),
        (
            "main.py",
            r#"
from typing import Literal
from fastapi import FastAPI, HTTPException
from roles import Role, KEY, is_admin

app = FastAPI()

@app.get("/a")
def a(role: Role, mode: Literal["letmein", "other"], debug: bool, page: int):
    if not is_admin(role) or mode != KEY:
        raise HTTPException(403)
"#,
        ),
    ]);
    let list = Workspace::open(dir.path()).unwrap().endpoints();
    let a = endpoint(&list, "GET /a");
    for p in &a.params {
        let expected: &[&str] = if p.name == "page" { &["1"] } else { &[] };
        assert_eq!(p.examples, expected, "{}", p.name);
    }
}

fn reads_without_crashing(source: &str) {
    let dir = project(&[("main.py", source)]);
    let workspace = Workspace::open(dir.path()).unwrap();
    for e in workspace.endpoints() {
        workspace.plan(&e).unwrap();
        workspace.trace(&e).unwrap();
    }
}

const START: &str = "from fastapi import FastAPI\nrouter = 1\n";
const ROUTE: &str = "\n@app.get('/a')\ndef a():\n    pass\n";

#[test]
fn a_chain_of_assignments_does_not_exhaust_the_stack() {
    let chain = "a = ".repeat(100_000);
    reads_without_crashing(&format!("{START}app = FastAPI()\n{chain}1\n{ROUTE}"));
}

#[test]
fn a_list_of_itself_is_not_walked_without_end() {
    let doubled = "x = [x, x]\n".repeat(40);
    let nested = "y = [y]\n".repeat(30_000);
    reads_without_crashing(&format!(
        "{START}x = 1\ny = 1\n{doubled}{nested}app = FastAPI(on_startup=x, lifespan=y)\n{ROUTE}"
    ));
}

#[test]
fn values_that_keep_each_other_do_not_exhaust_the_stack() {
    let kept = "    a = f(a)\n".repeat(60_000);
    let nested = "    def f():\n        pass\n".repeat(5_000);
    let many: String = (0..20_000)
        .map(|n| format!("    v{n} = dict()\n"))
        .collect();
    reads_without_crashing(&format!(
        "{START}def make():\n    a = 1\n{kept}{nested}{many}    return FastAPI()\n\napp = make()\n{ROUTE}"
    ));
}

/// The endpoint, the note of its map and whether anything but shapes is told of it.
fn looked_at(source: &str, id: &str) -> (Endpoint, String, bool) {
    let dir = project(&[("main.py", source)]);
    let workspace = Workspace::open(dir.path()).unwrap();
    let found = endpoint(&workspace.endpoints(), id).clone();
    let map = workspace.trace(&found).unwrap();
    let root = map.nodes.iter().find(|n| n.label == found.id).unwrap();
    let open = found.params.iter().any(|p| p.examples == ["red"]);
    (found, root.note.clone().unwrap_or_default(), open)
}

const COLOR: &str = r#"
from typing import Literal
from fastapi import FastAPI, APIRouter, Depends
from starlette.middleware import Middleware
from fastapi.middleware.cors import CORSMiddleware
import guards

def nothing():
    pass
"#;

#[test]
fn what_stands_in_front_and_cannot_be_read_closes_an_endpoint() {
    let route = "@app.get('/a')\ndef a(color: Literal['red']):\n    pass\n";
    let open = format!(
        "{COLOR}app = FastAPI(middleware=[Middleware(CORSMiddleware)], dependencies=[Depends(nothing)])\n{route}"
    );
    let (_, note, is_open) = looked_at(&open, "GET /a");
    assert!(is_open && note.is_empty(), "{note}");
    for (app, said) in [
        ("app = FastAPI(middleware=[Middleware(guards.Auth)])\n", ""),
        ("app = FastAPI(middleware=guards.stack())\n", "middleware"),
        ("app = FastAPI(dependencies=guards.all)\n", "dependencies"),
        (
            "app = FastAPI(dependencies=[*guards.all])\n",
            "dependencies",
        ),
        ("app = FastAPI(**guards.options)\n", "arguments"),
        ("app = FastAPI()\napp.add_middleware(guards.Auth)\n", ""),
    ] {
        let (_, note, is_open) = looked_at(&format!("{COLOR}{app}{route}"), "GET /a");
        assert!(!is_open, "{app}");
        assert!(note.contains(said), "{app}: {note}");
    }
    let decorated = format!(
        "{COLOR}app = FastAPI()\n@app.get('/a')\n@guards.require_admin\ndef a(color: Literal['red']):\n    pass\n"
    );
    let (found, note, is_open) = looked_at(&decorated, "GET /a");
    assert!(!is_open && note.contains("require_admin"), "{note}");
    assert_eq!(found.middlewares, ["require_admin"]);
    let included = format!(
        "{COLOR}app = FastAPI()\nrouter = APIRouter()\n@router.get('/a')\ndef a(color: Literal['red']):\n    pass\n\
         app.include_router(router, dependencies=guards.all)\n"
    );
    let (_, note, is_open) = looked_at(&included, "GET /a");
    assert!(!is_open && note.contains("dependencies"), "{note}");
}

#[test]
fn a_route_that_cannot_be_placed_or_followed_is_said_not_dropped() {
    let start = "import os\nfrom fastapi import FastAPI, APIRouter\napp = FastAPI()\n\n\
                 @app.get('/ok')\ndef ok():\n    pass\n\n";
    for (rest, said) in [
        (
            "r = APIRouter(prefix=os.environ['P'])\n@r.get('/x')\ndef x():\n    pass\napp.include_router(r)\n",
            "prefix",
        ),
        (
            "r = APIRouter()\n@r.get('/x')\ndef x():\n    pass\napp.include_router(r, prefix=os.environ['P'])\n",
            "put under",
        ),
        (
            "sub = FastAPI()\n@sub.get('/x')\ndef x():\n    pass\napp.mount(os.environ['P'], sub)\n",
            "put under",
        ),
        (
            "class Views:\n    router = APIRouter()\n\n    @router.get('/x')\n    def x(self):\n        pass\n",
            "not followed",
        ),
        (
            "class Views:\n    def __init__(self):\n        self.router = APIRouter()\n        \
             self.router.add_api_route('/x', self.x)\n",
            "not followed",
        ),
    ] {
        let dir = project(&[("main.py", &format!("{start}{rest}"))]);
        let workspace = Workspace::open(dir.path()).unwrap();
        let list = workspace.endpoints();
        let ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["GET /ok"], "{rest}");
        let map = workspace.trace(&list[0]).unwrap();
        let root = map.nodes.iter().find(|n| n.label == "GET /ok").unwrap();
        let note = root.note.clone().unwrap_or_default();
        assert!(note.contains(said), "{rest}: {note}");
    }
}

#[test]
fn a_project_too_large_to_run_through_closes_its_endpoints() {
    let busy = "x = 1\n".repeat(150_000);
    let source = format!(
        "{COLOR}app = FastAPI()\n@app.get('/a')\ndef a(color: Literal['red']):\n    pass\n"
    );
    let dir = project(&[
        ("main.py", &source),
        ("z1.py", &busy),
        ("z2.py", &busy),
        ("z3.py", &busy),
    ]);
    let workspace = Workspace::open(dir.path()).unwrap();
    let found = endpoint(&workspace.endpoints(), "GET /a").clone();
    assert!(found.params[0].examples.is_empty(), "{:?}", found.params);
    let map = workspace.trace(&found).unwrap();
    let note = map
        .nodes
        .iter()
        .find(|n| n.label == "GET /a")
        .unwrap()
        .note
        .clone();
    assert!(note.unwrap_or_default().contains("too large"));
}

#[test]
fn a_folder_of_the_projects_own_does_not_hide_the_installed_package() {
    let dir = project(&[
        (
            "requirements.txt",
            "fastapi\nalembic\nsqlmodel\ngoogle-generativeai\n",
        ),
        ("alembic/env.py", "x = 1\n"),
        (
            "main.py",
            "from alembic import command\nimport alembic.config\nimport sqlalchemy\n\
             from google import generativeai\nfrom fastapi import FastAPI\napp = FastAPI()\n\n\
             @app.get('/a')\ndef a():\n    command, alembic, sqlalchemy, generativeai\n",
        ),
    ]);
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    let packages = workspace.plan(endpoint(&list, "GET /a")).unwrap().packages;
    assert_eq!(
        packages,
        ["alembic", "fastapi", "google-generativeai", "sqlalchemy"]
    );
}

#[test]
fn a_name_imported_as_another_counts_as_used() {
    let dir = project(&[
        (
            "main.py",
            "from fastapi import FastAPI\nfrom lib import real as other\napp = FastAPI()\n\n\
                     @app.get('/a')\ndef a():\n    other()\n",
        ),
        (
            "lib.py",
            "from deep import thing\n\ndef real():\n    thing()\n",
        ),
        ("deep.py", "def thing():\n    pass\n"),
    ]);
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    let map = workspace.trace(endpoint(&list, "GET /a")).unwrap();
    let deep = map.nodes.iter().find(|n| n.label == "deep.py").unwrap();
    assert_eq!(deep.used_by_endpoint, Some(true));
    assert!(!deep.use_uncertain, "{deep:?}");
}

#[test]
fn lists_beside_the_app_are_read_and_pypi_named_as_an_index_is_pypi() {
    const MAIN: &str = "import requests\nimport yaml\nfrom fastapi import FastAPI\napp = FastAPI()\n\n\
                        @app.get('/a')\ndef a():\n    pass\n";
    let plan = |files: &[(&str, &str)]| {
        let dir = project(files);
        let workspace = Workspace::open(dir.path()).unwrap();
        let list = workspace.endpoints();
        let packages = workspace.plan(endpoint(&list, "GET /a")).unwrap().packages;
        let inventory = crate::pypi::inventory(dir.path()).unwrap();
        (packages, inventory)
    };
    let (packages, inventory) = plan(&[
        ("backend/main.py", MAIN),
        (
            "backend/requirements.txt",
            "fastapi==0.115.0\nrequests==2.32.0\npyyaml==6.0.2\n",
        ),
    ]);
    assert_eq!(packages, ["fastapi", "pyyaml", "requests"]);
    assert_eq!(inventory.packages.len(), 3);

    let private = "[[source]]\nname = \"pypi\"\nurl = \"https://pypi.org/simple\"\n\
                   [[source]]\nname = \"shop\"\nurl = \"https://pkgs.shop.test/simple\"\n\
                   [packages]\nrequests = { version = \"==2.32.0\", index = \"pypi\" }\n\
                   pyyaml = { version = \"==6.0.2\", index = \"shop\" }\n";
    let (packages, _) = plan(&[("main.py", MAIN), ("Pipfile", private)]);
    assert_eq!(packages, ["fastapi", "requests"]);

    let poetry = "[[tool.poetry.source]]\nname = \"shop\"\nurl = \"https://pkgs.shop.test/simple\"\n\
                  [tool.poetry.dependencies]\nrequests = { version = \"2.32.0\", source = \"pypi\" }\n\
                  pyyaml = \"6.0.2\"\n";
    let (packages, _) = plan(&[("main.py", MAIN), ("pyproject.toml", poetry)]);
    assert_eq!(packages, ["fastapi", "requests"]);
}

/// The two FastAPI fixtures, read as they are.
#[test]
fn the_fastapi_fixtures_are_read_whole() {
    let ids = [
        "GET /admin/stats",
        "GET /debug",
        "GET /orders/:id",
        "GET /tools/fetch",
        "GET /tools/files",
        "GET /tools/go",
        "GET /tools/render",
        "GET /users/greet",
        "GET /users/profile",
        "GET /users/search",
        "POST /tools/ping",
        "POST /users/login",
    ];
    for (name, admin) in [
        ("vuln-fastapi", "require_auth"),
        ("fixed-fastapi", "require_admin"),
    ] {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name);
        let workspace = Workspace::open(&root).unwrap();
        let list = workspace.endpoints();
        let mut found: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
        found.sort_unstable();
        assert_eq!(found, ids, "{name}");
        assert_eq!(
            endpoint(&list, "GET /admin/stats")
                .middlewares
                .first()
                .unwrap(),
            admin
        );
        let order = &endpoint(&list, "GET /orders/:id").middlewares;
        assert!(order.contains(&"require_auth".to_owned()), "{order:?}");
        for e in &list {
            let plan = workspace.plan(e).unwrap();
            assert_eq!(
                plan.asgi.as_deref(),
                Some("app.main:app"),
                "{name} {}",
                e.id
            );
            for file in ["app/main.py", "app/__init__.py", e.file.as_str()] {
                assert!(
                    plan.files.iter().any(|f| f == file),
                    "{name} {}: {file}",
                    e.id
                );
            }
            assert!(
                plan.packages.contains(&"fastapi".to_owned()),
                "{:?}",
                plan.packages
            );
            let map = workspace.trace(e).unwrap();
            let note = &map.nodes.iter().find(|n| n.label == e.id).unwrap().note;
            assert!(
                note.as_ref().is_none_or(|n| !n.contains("not followed")),
                "{note:?}"
            );
        }
        let of = |id: &str| {
            let plan = workspace.plan(endpoint(&list, id)).unwrap();
            (plan.files, plan.packages)
        };
        let (files, packages) = of("GET /tools/fetch");
        assert!(
            files.contains(&"app/routers/tools.py".to_owned()),
            "{files:?}"
        );
        assert!(packages.contains(&"httpx".to_owned()), "{packages:?}");
        assert!(packages.contains(&"jinja2".to_owned()), "{packages:?}");
        let (files, _) = of("GET /orders/:id");
        for file in [
            "app/auth.py",
            "app/db.py",
            "app/routers/orders.py",
            "app/schemas.py",
        ] {
            assert!(
                files.contains(&file.to_owned()),
                "{name}: {file} in {files:?}"
            );
        }
    }
}

#[test]
fn a_projects_own_env_folder_is_read_and_a_virtual_environment_is_not() {
    let dir = project(&[
        (
            "env/routes.py",
            "from fastapi import APIRouter\nrouter = APIRouter()\n\n@router.get('/own')\ndef own():\n    pass\n",
        ),
        (
            "main.py",
            "from fastapi import FastAPI\nfrom env.routes import router\napp = FastAPI()\napp.include_router(router)\n",
        ),
        ("tools/pyvenv.cfg", "home = /usr/bin\n"),
        (
            "tools/installed.py",
            "from fastapi import FastAPI\napp = FastAPI()\n\n@app.get('/installed')\ndef i():\n    pass\n",
        ),
    ]);
    let workspace = Workspace::open(dir.path()).unwrap();
    let list = workspace.endpoints();
    let ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["GET /own"]);
    let plan = workspace.plan(&list[0]).unwrap();
    assert_eq!(plan.files, ["env/routes.py", "main.py"]);

    let only_env = project(&[(
        "env/app.py",
        "from fastapi import FastAPI\napp = FastAPI()\n",
    )]);
    assert_eq!(crate::stack(only_env.path()), Some(Stack::Fastapi));
    let only_venv = project(&[
        ("tools/pyvenv.cfg", "home = /usr/bin\n"),
        ("tools/app.py", "from fastapi import FastAPI\n"),
    ]);
    assert_eq!(crate::stack(only_venv.path()), None);
}

/// What would take far longer than anyone waits if each step looked at everything again.
#[test]
fn a_project_cannot_make_the_walks_multiply() {
    let named = format!(
        "from fastapi import FastAPI\napp = FastAPI()\n{}\n@app.get('/a')\ndef a():\n{}",
        "y = 1\n".repeat(40_000),
        "    y\n".repeat(60_000)
    );
    let fields = |of: &str| {
        (0..150)
            .map(|n| format!("    f{n}: {of}\n"))
            .collect::<String>()
    };
    let models = format!(
        "from fastapi import FastAPI\nfrom pydantic import BaseModel\napp = FastAPI()\n\
         class E(BaseModel):\n    pass\nclass D(BaseModel):\n{}class C(BaseModel):\n{}\
         class B(BaseModel):\n{}class A(BaseModel):\n{}\n\
         @app.post('/a')\ndef a(body: A):\n    pass\n",
        fields("E"),
        fields("D"),
        fields("C"),
        fields("B")
    );
    for source in [named, models] {
        let started = std::time::Instant::now();
        reads_without_crashing(&source);
        assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    }
}

/// The engine's own small projects: every endpoint can be planned, and nothing is left out.
#[test]
fn the_engine_fixtures_are_read_whole() {
    for name in [
        "engine-fastapi-db",
        "engine-fastapi-routers",
        "engine-fastapi-src",
    ] {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name);
        let workspace = Workspace::open(&root).unwrap();
        let list = workspace.endpoints();
        assert!(!list.is_empty(), "{name}");
        for e in &list {
            workspace.plan(e).unwrap();
            let map = workspace.trace(e).unwrap();
            let note = &map.nodes.iter().find(|n| n.label == e.id).unwrap().note;
            assert!(
                note.as_ref().is_none_or(|n| !n.contains("not ")),
                "{name} {}: {note:?}",
                e.id
            );
        }
    }
}

#[test]
fn fields_of_a_form_are_marked_and_fields_of_json_are_not() {
    let form = "from fastapi import FastAPI, Form\napp = FastAPI()\n@app.post('/a')\n\
                def a(q: str, title: str = Form(...)):\n    return title\n";
    let json = "from fastapi import FastAPI\nfrom pydantic import BaseModel\napp = FastAPI()\n\
                class Note(BaseModel):\n    title: str\n@app.post('/a')\n\
                def a(note: Note):\n    return note\n";
    for (source, expected) in [(form, true), (json, false)] {
        let (endpoint, _, _) = looked_at(source, "POST /a");
        let title = endpoint.params.iter().find(|p| p.name == "title").unwrap();
        assert_eq!(title.location, ParamLocation::Body);
        assert_eq!(title.form, expected);
        assert!(!endpoint.params.iter().any(|p| p.name == "q" && p.form));
    }
}
