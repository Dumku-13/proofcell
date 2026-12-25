from fastapi import APIRouter, Depends, HTTPException

from app.auth import CurrentUser
from app.schemas import User

router = APIRouter(prefix="/admin", tags=["admin"])


def require_admin(user: CurrentUser) -> User:
    if user.role != "admin":
        raise HTTPException(status_code=403, detail="forbidden")
    return user


@router.get("/stats", dependencies=[Depends(require_admin)])
def stats():
    return {"users": 3, "orders": 2, "revenue": 248}
