# try-ts

TypeScript run by Node 24 type stripping (ES module; no tsx, so no install scripts). `/v1/notes/:id` returns any user's note; `/v2/notes/:id` returns only the caller's own note.

Expected: authz.idor on `GET /v1/notes/:id` (alice reads bob's note 2). No finding on `GET /v2/notes/:id`.
