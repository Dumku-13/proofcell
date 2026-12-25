from fastapi import APIRouter, Body

from ..schemas import Color, ItemIn

router = APIRouter()
variants = APIRouter(prefix="/{item_id}/variants")


def list_items(color: Color = Color.RED, limit: int = 20):
    return []


router.add_api_route("/", list_items, methods=["GET"])


@router.post("/", status_code=201)
def create_item(item: ItemIn, note: str = Body("none")):
    return item


@router.get("/files/{name:path}")
def read_file(name: str):
    return name


@variants.get("/{variant_id}")
def read_variant(item_id: int, variant_id: str):
    return variant_id


router.include_router(variants)
