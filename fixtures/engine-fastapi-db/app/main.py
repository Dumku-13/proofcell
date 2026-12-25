"""Proofcell analyzer fixture: SQLAlchemy on PostgreSQL and a settings class."""

from contextlib import asynccontextmanager
from typing import Annotated

from fastapi import Depends, FastAPI, HTTPException
from sqlalchemy import select
from sqlalchemy.orm import Session

from app.config import settings
from app.db import Base, engine, get_db
from app.models import Product


@asynccontextmanager
async def lifespan(app: FastAPI):
    Base.metadata.create_all(engine)
    yield


app = FastAPI(title="engine-fastapi-db", lifespan=lifespan)
Db = Annotated[Session, Depends(get_db)]


@app.get("/products")
def list_products(db: Db, limit: int = settings.page_size):
    return [p.name for p in db.scalars(select(Product).limit(limit))]


@app.get("/products/{product_id}")
def read_product(product_id: int, db: Db):
    product = db.get(Product, product_id)
    if product is None:
        raise HTTPException(status_code=404)
    return {"name": product.name}


@app.get("/ping")
def ping():
    return "pong"
