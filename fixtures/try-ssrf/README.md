# try-ssrf

Outgoing requests. `/v1/fetch?url=` fetches any URL, including internal ones (SSRF). `/v2/fetch` allows https to `api.example.com` only.

Expected: ssrf.callback on `GET /v1/fetch`. No finding on `GET /v2/fetch`. The sandbox has no internet: an unreachable sample
must be reported as such, not as a pass.
