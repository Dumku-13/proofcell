from typing import Annotated

from fastapi import APIRouter, Cookie, Depends, Header, Path, Query

from ..deps import CurrentUser, pagination
from ..schemas import Login, UserIn

router = APIRouter(prefix="/users", tags=["users"])


@router.post("/login")
def login(body: Login):
    return {"name": body.name}


@router.get("/me")
def me(user: CurrentUser, session: Annotated[str | None, Cookie()] = None):
    return user


@router.get("/{user_id}")
def read_user(
    user_id: Annotated[int, Path(ge=1)],
    user: CurrentUser,
    page: Annotated[dict, Depends(pagination)],
    search: str | None = Query(None, alias="q"),
    x_request_id: Annotated[str | None, Header()] = None,
):
    return {"id": user_id}


@router.put("/{user_id}")
def replace_user(user_id: int, body: UserIn, user: CurrentUser, notify: bool = False):
    return body
