"""INTENTIONALLY VULNERABLE. Proofcell test fixture. Never deploy this.

A tiny stand-in for a MongoDB-style store: records are plain dicts, and a query
is matched field by field, operators included. Real drivers do the same for
every field unless the caller first makes sure it is a plain scalar.
"""

import re

records = [
    {"id": 1, "name": "alice", "pin": "4242"},
    {"id": 2, "name": "bob", "pin": "1337"},
]


def _matches(record: dict, query: dict) -> bool:
    for key, condition in query.items():
        value = record.get(key)
        if isinstance(condition, dict):
            if "$ne" in condition:
                if value == condition["$ne"]:
                    return False
            elif "$gt" in condition:
                if not str(value) > str(condition["$gt"]):
                    return False
            elif "$regex" in condition:
                if not re.search(str(condition["$regex"]), str(value)):
                    return False
            else:
                return False
        elif value != condition:
            return False
    return True


def find_one(query: dict) -> dict | None:
    return next((record for record in records if _matches(record, query)), None)
