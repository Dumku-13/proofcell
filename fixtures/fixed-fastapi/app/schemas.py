from pydantic import BaseModel, Field


class User(BaseModel):
    id: int
    name: str
    role: str


class Ping(BaseModel):
    host: str = Field("127.0.0.1", pattern=r"^[a-zA-Z0-9.-]{1,100}$")
