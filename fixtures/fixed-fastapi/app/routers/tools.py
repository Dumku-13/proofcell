import subprocess
from pathlib import Path

import httpx
from fastapi import APIRouter, HTTPException
from fastapi.responses import PlainTextResponse, RedirectResponse
from jinja2 import Environment

from app.schemas import Ping

router = APIRouter(prefix="/tools", tags=["tools"])

PUBLIC = Path(__file__).resolve().parents[2] / "public"
templates = Environment()
ALLOWED_FETCH_HOSTS = {"127.0.0.1", "localhost"}


# Only files that are really inside the public folder. Names with control
# characters are refused before they reach the file system.
@router.get("/files")
def read_file(name: str = "hello.txt"):
    if len(name) > 100 or not name.isprintable():
        raise HTTPException(status_code=400, detail="invalid name")
    path = (PUBLIC / name).resolve()
    if not path.is_relative_to(PUBLIC) or not path.is_file():
        raise HTTPException(status_code=404, detail="not found")
    return PlainTextResponse(path.read_text(encoding="utf-8"))


# Validated by the model, and no shell.
@router.post("/ping")
def ping(body: Ping):
    done = subprocess.run(
        ["echo", "pinging", body.host], capture_output=True, text=True, timeout=5
    )
    return PlainTextResponse(done.stdout if done.returncode == 0 else "failed")


# Only ever talks to the app itself: an allow-list of hosts, checked against the
# host that the same parser that sends the request reads from the URL.
@router.get("/fetch")
async def fetch(url: str = "http://127.0.0.1:8000/debug"):
    try:
        target = httpx.URL(url)
    except httpx.InvalidURL:
        raise HTTPException(status_code=400, detail="invalid url") from None
    if target.scheme != "http" or target.host not in ALLOWED_FETCH_HOSTS:
        raise HTTPException(status_code=400, detail="host not allowed")
    try:
        async with httpx.AsyncClient(timeout=5) as client:
            upstream = await client.get(target)
    except httpx.HTTPError:
        return PlainTextResponse("fetch failed", status_code=502)
    return PlainTextResponse(f"status {upstream.status_code}")


# Only ever redirects to a local, single-slash path.
@router.get("/go")
def go(to: str = "/"):
    # Browsers read "/\host" as "//host", which is another site.
    if not to.startswith("/") or to.startswith("//") or "\\" in to or not to.isprintable():
        raise HTTPException(status_code=400, detail="invalid redirect target")
    return RedirectResponse(to, status_code=302)


# The template is a fixed literal; name is only ever its data, never part of the
# template text, so a caller's own {{ }} renders as the characters it is.
@router.get("/render")
def render(name: str = "there"):
    template = templates.from_string("Hello {{ name }}!")
    return PlainTextResponse(template.render(name=name[:50]))
