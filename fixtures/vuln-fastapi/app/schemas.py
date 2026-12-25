from typing import Any

from pydantic import BaseModel


class User(BaseModel):
    id: int
    name: str
    role: str


class Login(BaseModel):
    # Anything JSON can hold, so an object reaches the store as it is.
    name: Any = None
    pin: Any = None


class Ping(BaseModel):
    host: str = "127.0.0.1"
