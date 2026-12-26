import os

from fastapi import Body, FastAPI
from pymongo import MongoClient

client = MongoClient(os.environ["MONGO_URL"])
items = client.get_default_database().items
app = FastAPI()


@app.on_event("startup")
def seed():
    for number, owner in enumerate(["alice", "bob"]):
        items.replace_one({"_id": number}, {"owner": owner, "name": f"lamp of {owner}"}, upsert=True)


@app.post("/v1/search")
def search_v1(owner=Body(embed=True)):
    return [item["name"] for item in items.find({"owner": owner})]


@app.post("/v2/search")
def search_v2(owner: str = Body(embed=True)):
    return [item["name"] for item in items.find({"owner": owner})]
