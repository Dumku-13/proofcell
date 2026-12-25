from fastapi import APIRouter, Depends

from app.auth import require_auth

router = APIRouter(prefix="/admin", tags=["admin"])


# Missing role check: any logged-in user reaches the admin data.
@router.get("/stats", dependencies=[Depends(require_auth)])
def stats():
    return {"users": 3, "orders": 2, "revenue": 248}
