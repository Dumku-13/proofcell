from enum import Enum
from typing import Literal

from pydantic import BaseModel, Field


class Color(str, Enum):
    RED = "red"
    BLUE = "blue"


class Login(BaseModel):
    name: str
    pin: str


class Address(BaseModel):
    city: str
    country: Literal["de", "in"] = "de"


class UserBase(BaseModel):
    name: str
    age: int = Field(30, ge=18, le=120)


class UserIn(UserBase):
    address: Address
    color: Color = Color.BLUE


class ItemIn(BaseModel):
    sku: str
    quantity: int = Field(ge=1)
    tags: list[str] = []
