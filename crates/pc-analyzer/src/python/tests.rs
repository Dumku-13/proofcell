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
        let dir = project(&[("main.py", &source)]);
        let workspace = Workspace::open(dir.path()).unwrap();
        for e in workspace.endpoints() {
            workspace.plan(&e).unwrap();
            workspace.trace(&e).unwrap();
        }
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
        assert!(!has(&packages, "shop-internal"), "{lists:?}: {packages:?}");
        // Names everyone knows belong to their authors on pypi.org.
        assert!(has(&packages, "requests"), "{lists:?}: {packages:?}");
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
