from pydantic import BaseModel, Field


class User(BaseModel):
    id: int
    name: str
    role: str


class Login(BaseModel):
    # Plain strings only: an operator object is refused with 422.
    name: str = ""
    pin: str = ""


class Ping(BaseModel):
    host: str = Field("127.0.0.1", pattern=r"^[a-zA-Z0-9.-]{1,100}$")
