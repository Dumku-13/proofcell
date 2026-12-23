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
- The source scan follows helpers declared inside a function such as `main()`.
- Findings in files an endpoint may not use are shown as unsure instead of left out.
- `Project.copied_at`, so results of older code can be marked.
- Dependency map: imports are followed by name; files only the old, wider rule reaches stay in, marked as unsure
  (engine, `080e69d`). Endpoints say where their handler is written.
- A source finding in a helper that routes share belongs to the routes whose input gets there (`dce8e7e`).
- Installed packages are kept between projects (engine, `088e655`): importing again no longer installs again.
- The source scan follows checks kept in a constant, and both redirect checks try `/\host` (`ab68b66`). Our own fixed sample
  app had that hole; it is closed.
- Sample apps for 13 areas, from sign-in and uploads to crashes and slow starts (tester).

## Verified

- `e2e.mjs` and `controls.mjs` (32 of 32) passed on the release build of 23:53. Commits after that are covered by fast tests
  only until the next full run.
- `controls.mjs` failed once earlier tonight under heavy load and has passed every time since; the cause was not found.
- Fast tests on the merged code `080e69d`: 260 passed. After `dce8e7e` only `pc-scanners` was run again: 66 passed.
- Dependency maps, old rule against new, all 145 endpoints of six projects: no file dropped, 1,286 marked as unsure.
- Full regression on `c00cd8b` by the tester: sandbox 21 of 21, detectors 12 of 12, `e2e.mjs` and `controls.mjs` passed.
- Tester: 16 of 16 checks of the settings API; template, outgoing-request, redirect and environment-leak flaws found live
  on the flawed routes.
- OWASP Juice Shop v20.5.0 (`2ce4a9b`), changed only by adding a `proofcell.json` with 10 placeholders, inside the sandbox:

| Endpoint | Run | Proven live | Not proven |
|---|---|---|---|
| `GET /rest/products/search` | completed, 73 s | SQL injection in `q` (earlier run); internal error details returned | |
| `POST /rest/user/login` | completed, 150 s | internal error details returned; malformed body handled badly | SQL injection in `email` is found in the source only |
| `GET /redirect` | completed, 55 s | missing input handled badly (low) | most checks inconclusive: 406 |
| `POST /profile/image/url` | completed, 44 s | no live finding | SSRF, not confirmed |

## Running now

- Engine: opening an endpoint of a large project is slow (7 to 8 s per map on Juice Shop, on a loaded machine).
- UI redesign: 21 of 64 screenshots reviewed, not merged. Ten points went back, six of them needed before the merge.
## Incidents

- About 00:05: a release build was stopped because the machine ran out of memory. Repeated with two jobs: fine.

## Needs the user

Six older Claude Desktop sessions are idle and hold memory. Closing them would speed up the night.

Leftovers from earlier sessions that nobody here created, so they were left alone: four `proofcell-*` Docker networks, about
36 old Proofcell images, and the server `pc-look.exe` on port 7890.
