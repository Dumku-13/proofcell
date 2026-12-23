# try-sqlite

SQLite queries with sql.js (in-memory). Each area has a flawed `/v1` route and a correct `/v2` twin.

- `GET /v1/products/search?q=` builds the SQL from `q`. A quote changes the query; SQL errors are returned in the body (error-based).
- `POST /v1/login` builds the SQL from `name` and `password`: `' OR '1'='1` signs in as the first user.
- `/v2/*` bind every value as a parameter and never return the database error.

Expected: `/v1/products/search` reported as SQL injection (error-based and/or boolean); `/v1/login` reported as SQL injection
with authentication bypass. No injection finding on `/v2/products/search` or `/v2/login`.
