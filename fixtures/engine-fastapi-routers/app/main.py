"""Proofcell analyzer fixture: routers in several files, nested and mounted."""

from fastapi import FastAPI

from .admin import admin_app
from .api import api_router
from .api.health import router as health_router

app = FastAPI(title="engine-fastapi-routers")
app.include_router(api_router, prefix="/api")
app.include_router(health_router)
app.mount("/admin", admin_app)


@app.get("/")
def index():
    return {"ok": True}
