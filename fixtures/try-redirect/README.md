# try-redirect

Redirects. `/v1/go?to=` redirects to any address (open redirect). `/v2/go` redirects only to a path on this site.

Expected: redirect.open on `GET /v1/go`. No finding on `GET /v2/go`.

`GET /v1/local?to=` refuses anything not starting with "/" or starting with "//", but not backslashes: `/\host` is sent
unchanged and browsers read it as `//host`. Expected: redirect.open on `/v1/local`, and on `/v1/go`. No finding on `/v2/go`.
