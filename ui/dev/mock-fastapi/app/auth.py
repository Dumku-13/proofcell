# DEVELOPMENT ONLY: made up for the mock server.
from fastapi import Header, HTTPException


def current_user(authorization: str = Header(default="")):
    if not authorization.startswith("Bearer "):
        raise HTTPException(status_code=401)
    return authorization[7:]
