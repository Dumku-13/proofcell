# try-jwt

Sign-in with JWT (HS256) and protected routes. Each area has a flawed `/v1` route and a correct `/v2` twin.

- `POST /login` signs with a constant secret in the source (`dev-secret-123`): a weak, guessable secret.
- `GET /v1/profile` and `GET /v1/admin/users` decode the token without verifying it.
- `GET /v2/profile` and `GET /v2/admin/users` verify signature and algorithm; the sign-in token expires after 15 minutes. The fixture identities in `proofcell.json` use tokens without `exp` (signed with the fixture secret from `proofcell.json`), so that expiry is not exercised by the run.

Expected: `/v1/profile` and `/v1/admin/users` are reported as accepting a token that is not verified.
The `/v2` routes must produce no finding of that kind.
Not a finding by itself: `/v2/login` is a correct sign-in.
