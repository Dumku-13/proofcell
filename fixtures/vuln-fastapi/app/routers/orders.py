from fastapi import APIRouter, HTTPException

from app.auth import CurrentUser, Db

router = APIRouter(prefix="/orders", tags=["orders"])


# Broken object level authorization: any logged-in user reads any order.
@router.get("/{id}")
def read_order(id: int, user: CurrentUser, db: Db):
    order = db.execute("SELECT * FROM orders WHERE id = ?", (id,)).fetchone()
    if order is None:
        raise HTTPException(status_code=404, detail="not found")
    return dict(order)
