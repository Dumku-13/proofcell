# DEVELOPMENT ONLY: made up for the mock server. Nothing runs it.
import os

from fastapi import Depends, FastAPI

from .auth import current_user
from .db import connect
from .routers import tools, users

app = FastAPI()
app.include_router(users.router, prefix="/users")
app.include_router(tools.router, prefix="/tools")


@app.get("/orders/{id}")
def order(id: int, user=Depends(current_user)):
    db = connect()
    return db.execute("SELECT * FROM orders WHERE id = ?", (id,)).fetchone()


@app.get("/admin/stats")
def stats(user=Depends(current_user)):
    return {"users": 3, "orders": 2}


@app.get("/debug")
def debug():
    return {"env": dict(os.environ)}
