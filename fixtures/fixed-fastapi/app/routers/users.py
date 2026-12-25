import logging
import sqlite3
from pathlib import Path
from urllib.parse import quote

from fastapi import APIRouter, HTTPException, Query, Request
from fastapi.responses import HTMLResponse, JSONResponse, PlainTextResponse
from fastapi.templating import Jinja2Templates
from pydantic import BaseModel

from app import store
from app.auth import Db

router = APIRouter(prefix="/users", tags=["users"])
templates = Jinja2Templates(directory=Path(__file__).resolve().parents[1] / "templates")
log = logging.getLogger(__name__)


class Login(BaseModel):
    # Plain strings only: an operator object is refused with 422.
    name: str = ""
    pin: str = ""


# Parameterized.
@router.get("/search")
def search(db: Db, q: str = ""):
    try:
        sql = "SELECT id, name FROM users WHERE name LIKE ?"
        return [dict(row) for row in db.execute(sql, (f"%{q[:50]}%",)).fetchall()]
    except sqlite3.Error:
        log.exception("search failed")
        return JSONResponse({"error": "internal error"}, status_code=500)


# The template engine escapes the value.
@router.get("/greet", response_class=HTMLResponse)
def greet(request: Request, name: str = Query("there")):
    return templates.TemplateResponse(request, "greet.html", {"name": name[:50]})


# The value is encoded before it ever becomes part of the header, so a
# delimiter in it cannot add a cookie attribute of its own.
@router.get("/profile")
def profile(name: str = "guest"):
    safe = quote(name[:50], safe="")
    response = PlainTextResponse(f"hello {safe}")
    response.headers.append("set-cookie", f"display_name={safe}")
    return response


# The model accepts strings only, so an operator object never gets this far.
@router.post("/login")
def login(body: Login):
    found = store.find_one(body.name, body.pin)
    if not found:
        raise HTTPException(status_code=401, detail="invalid credentials")
    return {"ok": True, "id": found["id"]}
