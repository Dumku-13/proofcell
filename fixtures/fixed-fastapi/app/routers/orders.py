from fastapi import APIRouter, HTTPException

from app.auth import CurrentUser, Db

router = APIRouter(prefix="/orders", tags=["orders"])


# Owner or admin only.
@router.get("/{id}")
def read_order(id: int, user: CurrentUser, db: Db):
    order = db.execute("SELECT * FROM orders WHERE id = ?", (id,)).fetchone()
    if order is None or (order["user_id"] != user.id and user.role != "admin"):
        raise HTTPException(status_code=404, detail="not found")
    return dict(order)
