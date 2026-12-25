"""Fixed twin of vuln-fastapi/app/store.py: a plain match of two strings, never
an operator query, so a caller cannot shape the condition itself."""

records = [
    {"id": 1, "name": "alice", "pin": "4242"},
    {"id": 2, "name": "bob", "pin": "1337"},
]


def find_one(name: str, pin: str) -> dict | None:
    return next(
        (r for r in records if r["name"] == name and r["pin"] == pin),
        None,
    )
