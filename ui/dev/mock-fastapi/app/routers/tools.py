# DEVELOPMENT ONLY: made up for the mock server.
import subprocess

from fastapi import APIRouter
from pydantic import BaseModel

router = APIRouter()


class Ping(BaseModel):
    host: str = "127.0.0.1"


@router.get("/files")
def files(name: str = "hello.txt"):
    with open(f"public/{name}") as handle:
        return handle.read()


@router.post("/ping")
def ping(body: Ping):
    return subprocess.run("echo pinging " + body.host, shell=True, capture_output=True, text=True).stdout
