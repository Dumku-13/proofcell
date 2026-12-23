# try-env

Needs `API_BASE_URL` and `API_TOKEN`; exits at start without them. `/v1/debug` returns the whole environment (secret leak).
`/v2/status` returns only the host name.

Expected: canary.leak (or a secret finding) on `GET /v1/debug`. No finding on `GET /v2/status`. Without the variables set, the
run must say the app stopped at start because the variables are missing.
