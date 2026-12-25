"""Proofcell analyzer fixture: a src/ layout with an app factory."""

from fastapi import FastAPI
from fastapi.middleware.cors import CORSMiddleware

from notes import routes


def create_app() -> FastAPI:
    app = FastAPI(title="engine-fastapi-src")
    app.add_middleware(CORSMiddleware, allow_origins=["*"])
    app.include_router(routes.router, prefix="/v1")
    return app


app = create_app()
