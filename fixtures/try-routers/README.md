# try-routers

Nested routers with a guard. `/api/v1/admin/reports` is registered before the guard, so it is open to anyone.
`/api/v1/admin/users` and both `/api/v2/admin/*` routes are guarded.

Expected: auth.missing (anonymous gets 200) on `GET /api/v1/admin/reports`. No finding on `GET /api/v1/admin/users` or on `/api/v2/*`.
