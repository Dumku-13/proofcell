# DEVELOPMENT ONLY: made up for the mock server.
from fastapi import APIRouter
from fastapi.responses import HTMLResponse

from ..db import connect

router = APIRouter()


@router.get("/search")
def search(q: str = ""):
    db = connect()
    sql = f"SELECT id, name FROM users WHERE name LIKE '%{q}%'"
    return db.execute(sql).fetchall()


@router.get("/greet", response_class=HTMLResponse)
def greet(name: str = "there"):
    return f"<h1>Hello {name}</h1>"
