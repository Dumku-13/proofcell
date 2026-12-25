"""INTENTIONALLY VULNERABLE. Proofcell test fixture. Never deploy this."""

import os

from fastapi import FastAPI

from app.routers import admin, orders, tools, users

app = FastAPI(title="vuln-fastapi")
app.include_router(users.router)
app.include_router(tools.router)
app.include_router(orders.router)
app.include_router(admin.router)


# Secret leak.
@app.get("/debug")
def debug():
    return {"env": dict(os.environ)}
