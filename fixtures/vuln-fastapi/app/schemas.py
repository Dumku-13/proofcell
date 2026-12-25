from pydantic import BaseModel


class User(BaseModel):
    id: int
    name: str
    role: str


class Ping(BaseModel):
    host: str = "127.0.0.1"
