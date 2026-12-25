from fastapi import Depends, FastAPI

from .deps import require_admin

admin_app = FastAPI(dependencies=[Depends(require_admin)])


@admin_app.get("/stats")
def stats():
    return {"users": 1}


@admin_app.delete("/users/{user_id}")
def delete_user(user_id: int):
    return {"deleted": user_id}
