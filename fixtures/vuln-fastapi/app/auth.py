import sqlite3
from typing import Annotated

from fastapi import Depends, HTTPException
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer

from app.db import get_db
from app.schemas import User

bearer = HTTPBearer(auto_error=False)

Db = Annotated[sqlite3.Connection, Depends(get_db)]


def require_auth(
    db: Db,
    credentials: Annotated[HTTPAuthorizationCredentials | None, Depends(bearer)],
) -> User:
    row = None
    if credentials:
        row = db.execute(
            "SELECT id, name, role FROM users WHERE token = ?",
            (credentials.credentials,),
        ).fetchone()
    if row is None:
        raise HTTPException(status_code=401, detail="unauthorized")
    return User(**dict(row))


CurrentUser = Annotated[User, Depends(require_auth)]
