# try-mongo

MongoDB queries with the official driver. Each area has a flawed `/v1` route and a correct `/v2` twin.

- `POST /v1/search` uses the whole request body as the filter: `{"owner": {"$ne": null}}` returns every item (NoSQL operator injection).
- `POST /v2/search` requires `owner` to be a string and returns only `name` and `price`.

The app waits up to about 60 seconds for MongoDB at start, then exits with a message.

Expected: `POST /v1/search` reported as NoSQL injection (operator). `POST /v2/search` must not be reported.
