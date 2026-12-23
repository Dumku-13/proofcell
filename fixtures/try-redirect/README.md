# try-redirect

Redirects. `/v1/go?to=` redirects to any address (open redirect). `/v2/go` redirects only to a path on this site.

Expected: redirect.open on `GET /v1/go`. No finding on `GET /v2/go`.
