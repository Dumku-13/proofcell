import sqlite3
import traceback

from fastapi import APIRouter, HTTPException
from fastapi.responses import HTMLResponse, JSONResponse, PlainTextResponse

from app import store
from app.auth import Db
from app.schemas import Login

router = APIRouter(prefix="/users", tags=["users"])


# SQL injection: the query string is formatted into the statement.
@router.get("/search")
def search(db: Db, q: str = ""):
    try:
        sql = f"SELECT id, name FROM users WHERE name LIKE '%{q}%'"
        return [dict(row) for row in db.execute(sql).fetchall()]
    except sqlite3.Error as error:
        return JSONResponse(
            {"error": str(error), "stack": traceback.format_exc()}, status_code=500
        )


# Reflected XSS.
@router.get("/greet", response_class=HTMLResponse)
def greet(name: str = "there"):
    return HTMLResponse(f"<h1>Hello {name}</h1>")


# Header injection: a raw append, not set_cookie (which would quote the value),
# so the value becomes the whole cookie line and a semicolon in it adds
# attacker-chosen cookie attributes of its own.
@router.get("/profile")
def profile(name: str = "guest"):
    response = PlainTextResponse(f"hello {name}")
    response.headers.append("set-cookie", f"display_name={name}")
    return response


# NoSQL injection: the query is built straight from the body, so an operator in
# place of a plain value changes what the condition means.
@router.post("/login")
def login(body: Login):
    found = store.find_one({"name": body.name, "pin": body.pin})
    if not found:
        raise HTTPException(status_code=401, detail="invalid credentials")
    return {"ok": True, "id": found["id"]}
