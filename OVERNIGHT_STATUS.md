# Status

Kept by the lead. Started 2026-12-23, 22:55. Checkpoints: tags `checkpoint/*`.

| Session | Branch | State |
|---|---|---|
| Lead | `build/proofcell` | running |
| Engine | `claude/engine-ac21cc` | see `overnight/engine.md` |
| UI | `claude/ui-51aae2` | see `overnight/ui.md` |
| Tester | `claude/tester` | see `overnight/tester.md` |

## Verified tonight

- Merged HEAD `39c6b57`: 222 fast tests, 20 sandbox and 12 detector tests in Docker, `e2e.mjs`, UI typecheck,
  lint and 46 unit tests passed. `controls.mjs` failed once under heavy load and passed 3 of 3 repeats.
- `placeholders` works: unit tests and a Docker test.
- OWASP Juice Shop v20.5.0 (`2ce4a9b`), changed only by adding a `proofcell.json` with 10 placeholders, in the sandbox:

| Endpoint | Run | Proven live | Not proven |
|---|---|---|---|
| `GET /rest/products/search` | completed, 157 s, 116 requests | SQL injection in `q`; internal error details returned | "Needs no credentials" is reported as high, though this search is public by design: a questionable finding |
| `POST /rest/user/login` | completed, 167 s, 126 requests | malformed body handled badly (low) | SQL injection in `email` found in the source only: the sample request gets 401 |
| `GET /redirect` | completed, 55 s, 86 requests | missing input handled badly (low) | most checks inconclusive: 406 |
| `POST /profile/image/url` | completed, 44 s, 97 requests | no live finding | SSRF, not confirmed |
