"""Fixed twin of vuln-fastapi: detectors must stay quiet here."""

from fastapi import FastAPI

from app.routers import admin, orders, tools, users

app = FastAPI(title="fixed-fastapi")
app.include_router(users.router)
app.include_router(tools.router)
app.include_router(orders.router)
app.include_router(admin.router)


@app.get("/debug")
def debug():
    return {"status": "ok"}
