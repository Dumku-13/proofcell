import os

from fastapi import FastAPI
from sqlalchemy import create_engine, text

engine = create_engine(os.environ["DATABASE_URL"])
app = FastAPI()


@app.on_event("startup")
def seed():
    with engine.begin() as connection:
        connection.execute(text("create table if not exists items (id int primary key, name varchar(50))"))
        connection.execute(text("replace into items values (1, 'lamp'), (2, 'chair')"))


@app.get("/v1/items")
def items_v1(name: str):
    with engine.connect() as connection:
        rows = connection.execute(text(f"select id, name from items where name = '{name}'"))
        return [dict(row) for row in rows.mappings()]


@app.get("/v2/items")
def items_v2(name: str):
    with engine.connect() as connection:
        rows = connection.execute(text("select id, name from items where name = :name"), {"name": name})
        return [dict(row) for row in rows.mappings()]
