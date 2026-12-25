import subprocess
from pathlib import Path

import httpx
from fastapi import APIRouter
from fastapi.responses import PlainTextResponse, RedirectResponse
from jinja2 import Environment

from app.schemas import Ping

router = APIRouter(prefix="/tools", tags=["tools"])

PUBLIC = Path(__file__).resolve().parents[2] / "public"
templates = Environment()


# Path traversal.
@router.get("/files")
def read_file(name: str = "hello.txt"):
    try:
        return PlainTextResponse((PUBLIC / name).read_text(encoding="utf-8"))
    except OSError as error:
        return PlainTextResponse(str(error), status_code=404)


# Command injection.
@router.post("/ping")
def ping(body: Ping):
    done = subprocess.run(
        "echo pinging " + body.host,
        shell=True,
        capture_output=True,
        text=True,
        timeout=5,
    )
    return PlainTextResponse(done.stdout if done.returncode == 0 else done.stderr)


# Server-side request forgery: fetches any URL the caller names.
@router.get("/fetch")
async def fetch(url: str = "http://127.0.0.1:8000/debug"):
    try:
        async with httpx.AsyncClient(timeout=5) as client:
            upstream = await client.get(url)
    except (httpx.HTTPError, httpx.InvalidURL) as error:
        return PlainTextResponse(str(error) or type(error).__name__, status_code=502)
    return PlainTextResponse(f"status {upstream.status_code}")


# Open redirect: sends the browser anywhere the caller names.
@router.get("/go")
def go(to: str = "/"):
    return RedirectResponse(to, status_code=302)


# Server-side template injection: the name becomes part of the template text
# itself, so a caller's own {{ }} block is evaluated too.
@router.get("/render")
def render(name: str = "there"):
    return PlainTextResponse(templates.from_string(f"Hello {name}!").render())
