from fastapi import APIRouter, Depends

from ..deps import require_key
from . import items, users

api_router = APIRouter()
api_router.include_router(users.router)
api_router.include_router(items.router, prefix="/items", dependencies=[Depends(require_key)])
