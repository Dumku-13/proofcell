# try-fastapi-mysql

MySQL queries from FastAPI with SQLAlchemy and PyMySQL. Each area has a flawed `/v1` route and a correct `/v2` twin.

- `GET /v1/items` builds the statement from `name` (SQL injection).
- `GET /v2/items` binds `name` as a parameter.

Expected: `GET /v1/items` reported as SQL injection, live and from the source. `GET /v2/items` must not be reported.
