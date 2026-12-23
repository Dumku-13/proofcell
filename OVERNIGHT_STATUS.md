# Status

Kept by the lead. Started 2026-12-23, 22:55. Checkpoints: tags `checkpoint/*`.

| Session | Model | Branch | State |
|---|---|---|---|
| Lead | Opus | `build/proofcell` | running |
| Engine | Sonnet | `claude/engine-ac21cc` | see `overnight/engine.md` |
| UI | Sonnet | `claude/ui-51aae2` | see `overnight/ui.md` |
| Tester | Haiku | `claude/tester` | see `overnight/tester.md` |

Each is its own Claude Code process with a Windows Terminal tab. `claude agents` lists them, `claude attach <id>` opens
one, `overnight/start-workers.ps1` starts one. Closing a tab does not stop the session.

## Merged tonight

- `placeholders`: apps that were never built can start.
- Settings kept by Proofcell (`/api/projects/{id}/settings`), so a project needs no extra file.
- `Session.warnings`: a sandbox left behind is no longer hidden in a crash trace or behind "cancelled".
- Public pages behind session middleware are no longer reported as missing a sign-in.
- Inconclusive checks say what to add to the settings.
- The scan engine can be tested in milliseconds against an in-process app (`crates/pc-scanners/tests/fake_app.rs`).
- Sample apps for sign-in, uploads and SQLite (tester).

## Verified

- Fast tests of `pc-core`, `pc-server`, `pc-store` and `pc-scanners` pass on `12888fc`.
- `controls.mjs` failed once earlier tonight under heavy load and passed 3 of 3 repeats; the cause was not found.
- OWASP Juice Shop v20.5.0 (`2ce4a9b`), changed only by adding a `proofcell.json` with 10 placeholders, inside the sandbox:

| Endpoint | Run | Proven live | Not proven |
|---|---|---|---|
| `GET /rest/products/search` | completed, 73 s | SQL injection in `q` (earlier run); internal error details returned | |
| `POST /rest/user/login` | completed, 150 s | internal error details returned; malformed body handled badly | SQL injection in `email` is found in the source only |
| `GET /redirect` | completed, 55 s | missing input handled badly (low) | most checks inconclusive: 406 |
| `POST /profile/image/url` | completed, 44 s | no live finding | SSRF, not confirmed |

## Needs the user

Leftovers from earlier sessions that nobody here created, so they were left alone: four `proofcell-*` Docker networks, about
36 old Proofcell images, and the server `pc-look.exe` on port 7890.
