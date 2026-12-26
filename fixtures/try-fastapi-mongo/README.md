# try-fastapi-mongo

MongoDB queries from FastAPI with the official driver. Each area has a flawed `/v1` route and a correct `/v2` twin.

- `POST /v1/search` takes `owner` without a type: `{"owner": {"$ne": null}}` returns every item (NoSQL operator injection).
- `POST /v2/search` requires `owner` to be a string.

Expected: `POST /v1/search` reported as NoSQL injection, from the source only: the ordinary request already succeeds, and the live check
shows only a refusal that turns into a success. `POST /v2/search` must not be reported.
