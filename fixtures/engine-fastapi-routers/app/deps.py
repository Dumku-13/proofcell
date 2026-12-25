import os
from typing import Annotated

import jwt
from fastapi import Depends, HTTPException, status
from fastapi.security import APIKeyHeader, OAuth2PasswordBearer

oauth2_scheme = OAuth2PasswordBearer(tokenUrl="/api/users/login")
api_key = APIKeyHeader(name="X-Api-Key")


def current_user(token: Annotated[str, Depends(oauth2_scheme)]):
    try:
        return jwt.decode(token, os.environ["JWT_SECRET"], algorithms=["HS256"])
    except jwt.PyJWTError:
        raise HTTPException(status_code=status.HTTP_401_UNAUTHORIZED)


CurrentUser = Annotated[dict, Depends(current_user)]


def require_key(key: str = Depends(api_key)):
    if key != os.environ["SERVICE_KEY"]:
        raise HTTPException(status_code=403)


def require_admin(user: CurrentUser):
    if user.get("role") != "admin":
        raise HTTPException(status_code=403)


def pagination(skip: int = 0, limit: int = 100):
    return {"skip": skip, "limit": limit}
