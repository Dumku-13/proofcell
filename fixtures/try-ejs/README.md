# try-ejs

EJS templates. `/v1/greet?name=` renders the name with `<%- %>` (unescaped, XSS). `/v2/greet` uses `<%= %>` (escaped).

Expected: xss.reflected on `GET /v1/greet` (query `name`). No finding on `GET /v2/greet`.
