# Status

Kept by the lead, newest round first.

## Round 3, 2026-12-25 evening to 2026-12-26

FastAPI as a second stack, Semgrep as a second source scanner, known gaps, a better UI. Sessions in the desktop app: a lead (7, then 8), analyzer,
sandbox, scanners, UI, each on its own branch; everything is merged into `build/proofcell`. Results, limits and what needs the user: `MORNING_REPORT.md`.

| Full run on | Result |
|---|---|
| `46824b7` | one test of the clean-up and one missing entry in `accuracy.json` were wrong, the program was not |
| `bf65b22` | 13 of 15 steps; found the race between two servers and the step a stopped build leaves |
| `30b460a` | server and sandbox suites passed; a nameless image was still left once. Three UI steps failed through the script that started them |
| `a15a79a` | all 15 steps passed, nothing left behind in Docker; with the clean-up before publishing and the fix of that race (`285b415`) |

## Round of 2026-12-24

Four sessions (lead, engine, scanners, ui) that hand over to a fresh one before their context is full: `overnight/team/team.mjs`,
rules in `overnight/roles/team.md`. `team.mjs status` shows who works; this file does not. Tasks: `OVERNIGHT_TASKS.md`.

Merged into `build/proofcell`:

- Contracts: example values of an input (`Param.examples`) and one sample request per endpoint,
  `/api/projects/{id}/samples` (`d6795b5`, `004a0fa`). 
- When the ordinary request is refused, a small set of other values is tried; not for sign-in endpoints (`d130845`).

- Replay judges redirects, injected headers and computed templates too, and a server error never clears a finding (`90b5d62`).
- `fixtures/accuracy.mjs` compares the findings on the sample apps with what they should show; a secret belongs to the only route
  that reads it (`557f1dc`).
- UI: a request that works can be given in a form; a tour of the real application in a visible browser; one line per endpoint in
  large projects; a plate that names its wells and takes the filter; map lines that can be followed; all tabs visible on a phone
  (`0f1a7ee`, `330a867`, `7ed91b8`).
- Disk leak closed: removed images, failed and stopped builds take their unnamed build steps along, never those of earlier
  versions (`2307918`, `8bbaec8`, `a87c10a`).

- Example values are filled from the source, by an allow list where an endpoint refuses some callers (`c996ef3`). Files that only a
  build makes are named on the map and in the run's log; a `.json` stand-in is `{}` (`4c62b84`, `53f8f36`).
- Two false "passed" closed: a redirect that is the same as the ordinary one (`e98f1b1`), and the anonymous request when it ended in a server
  error, a rate limit or no reply (`e571333`, `291f5f8`).

### Final regression, 2026-12-24 evening

The candidate is `c47f995`. After `d916aa4` only `pc-scanners` changed, so what does not contain it was not repeated.

| Check | Commit | Result |
|---|---|---|
| `cargo test --workspace`, build, clippy, fmt | `c47f995` | 346 passed, 0 failed; no warnings |
| Live detectors | `c47f995` | 12 of 12 |
| `e2e.mjs`, `controls.mjs` | `c47f995` | passed, nothing left behind |
| Tour of the real application in visible Chrome, with Juice Shop imported | `c47f995` | 17 of 17 steps, 66 pictures |
| Sandbox suites (image, suite1, suite2) | `d916aa4` | 11, 14 and 13 passed, nothing left behind |
| `start.ps1` on a port of its own: release build, start link, API refused without token | `c47f995` | works |
| UI: types, lint, unit tests, build | `d653dd8`, same UI code | 95 passed |
| UI: browser tests with a stand-in server | `d916aa4` | 57 of 57; the last one in a second run, because a time limit of ours cut the first |
| Accuracy, 64 endpoints of the sample apps | `306f46e`, `c8bad5a`; try-ts and try-upload on `d916aa4` | 55 right, 0 missed, 0 false, 7 open, 3 found in the source only |

Accuracy was not repeated on `c47f995`: the change turns a "passed" into "inconclusive" and adds no finding.

## The night of 2026-12-23

Started 22:55. Checkpoints: tags `checkpoint/*`.

| Session | Model | Branch | State |
|---|---|---|---|
| Lead | Opus | `build/proofcell` | done |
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
- The redesigned UI (`f8acc59` and later), and maps that stay readable on Juice Shop: 170 boxes down to 67, the rest counted.
- A project is read once, in parallel (`c7db117`): the first Juice Shop map is there 1.7 s after the import (was 7 to 8 s).
- pnpm lockfiles; start-up failures that say why, with 90 s to start; upload fields as inputs, sent as a real form.
- After the tester's round on Juice Shop: no check passes when no request got through, a failing endpoint no longer blames
  its inputs, handler findings stay with their endpoint, `({ query }, res)` handlers are followed (`01eaa73` and before).
- Sample apps for 13 areas, from sign-in and uploads to crashes and slow starts (tester).

## Verified

- `e2e.mjs` and `controls.mjs` (32 of 32) passed on the release build of 23:53. Commits after that are covered by fast tests
  only until the next full run.
- `controls.mjs` failed once earlier tonight under heavy load and has passed every time since; the cause was not found.
- Fast tests on `04f6e58`: 285 passed.
- `e2e.mjs`, `controls.mjs` and the 12 live detectors passed on `01eaa73`; the sandbox suite, 27 of 27, by the engine on `15bb58f`.
- Dependency maps, old rule against new, all 145 endpoints of six projects: no file dropped, 1,286 marked as unsure.
- Full regression on `c00cd8b` by the tester: sandbox 21 of 21, detectors 12 of 12, `e2e.mjs` and `controls.mjs` passed.
- Tester: 16 of 16 checks of the settings API; template, outgoing-request, redirect and environment-leak flaws found live
  on the flawed routes.
- OWASP Juice Shop v20.5.0 (`2ce4a9b`), changed only by adding a `proofcell.json` with 10 placeholders, inside the sandbox:

| Endpoint | Run | Proven live | Not proven |
|---|---|---|---|
| `GET /rest/products/search` | completed, 73 s | SQL injection in `q` (earlier run); internal error details returned | |
| `POST /rest/user/login` | completed, 150 s | internal error details returned; malformed body handled badly | SQL injection in `email` is found in the source only |
| `GET /redirect` | completed, 49 s | missing input handled badly (low) | open redirect, found in the source only; most checks inconclusive: 406 |
| `GET /rest/languages` | completed, 67 s | internal error details returned | the rest: a file only a build makes is missing |
| `POST /profile/image/url` | completed, 44 s | no live finding | SSRF, not confirmed |

## Final round

Done at 06:35 on 2026-12-24; every suite passed. Results and commits are in `MORNING_REPORT.md`. All workers are idle and
everything they finished is merged.

## Incidents

- A few background runs were stopped for lack of memory and repeated.
- The browser tests failed once when started with two workers: they share one stand-in server. With one, as configured,
  all pass.
- About 00:05: a release build was stopped because the machine ran out of memory. Repeated with two jobs: fine.

## Needs the user

Six older Claude Desktop sessions are idle and hold memory. Closing them would speed up the night.

Leftovers that were left alone, because removing them is the user's decision: four `proofcell-*` Docker networks of 2026-12-23,
658 old Proofcell images (54 named, 604 unnamed, 6.8 GB; first reported here as "about 36"), 24 more unnamed ones made by the runs
of 2026-12-24 before the fix, and the server `pc-look.exe` on port 7890.
