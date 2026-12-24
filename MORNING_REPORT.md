# Morning report

State of `build/proofcell`, night of 2026-12-23 to 24. Everything the four sessions finished is merged. Nothing was
pushed or deployed.

## In short

Proofcell now works on a real application, OWASP Juice Shop, and not only on its own samples. The UI is new from the
ground up. And a result says less than before where less is known: several checks used to say "passed" although no request
had reached the code. That was the most important thing found tonight, and it is fixed.

Start: `powershell -ExecutionPolicy Bypass -File start.ps1`

## New

| Area | What |
|---|---|
| UI | A complete redesign: a plate with one well for each endpoint, lanes for the live run, panes instead of cards, two typefaces of its own, a settings editor, keyboard and phone use |
| Large projects | Read once, in parallel. The first map of Juice Shop (119 endpoints) appears 1.7 s after the import; it took 7 to 8 s for each map |
| Dependency map | Follows imports by name. What may be used but is not certain is marked, never dropped. Juice Shop's product search: 170 boxes down to 67, the rest counted behind a switch |
| Settings | `proofcell.json` can be kept in Proofcell, so the project needs no extra file |
| Unbuilt apps | `placeholders` for files that only a build makes |
| Packages | pnpm lockfiles (versions 6 and 9). Installed packages are kept for the next run, 3 GB at most. A lockfile that does not match `package.json` stops the run and names the packages |
| Uploads | File fields are found and sent as a real form. The file name is attacked like any other input |
| Start-up | 90 s instead of 30, and a reason when it fails: other port, still working, waiting, missing file, made-up values |
| Source scan | Handlers written as `({ query }, res)`, checks kept in constants, redirects with a backslash, unsafe upload names. A finding belongs to the endpoint whose handler it is in |

## Tests, with results

| Suite | Commit | Result |
|---|---|---|
| Fast Rust tests, whole workspace | `d6208cb` with the fixes of `2f23abe` | 292 passed. Later changes: the tests of the crates they touch, all passed |
| Lint and format | `633ea75` | clean |
| Sandbox isolation, limits, clean-up (Docker) | `2f23abe` | 27 of 27 |
| Image building (Docker) | `2f23abe` | 7 of 7 |
| Live detectors (Docker) | `2f23abe` | 12 of 12 |
| `e2e.mjs`, 24 runs on both sample apps | `aa7a4f6` | passed: every planted flaw found, none reported on the fixed app |
| `controls.mjs`: fix and retest, replay, cancel, kill switch, delete | `aa7a4f6` | passed |
| UI: types, lint, unit tests, production build | `52b61b2` | 84 of 84, build passes |
| UI in a browser, with accessibility checks, against a stand-in server | `719a971` | 51 of 51; the 8 that the last change touches again on `52b61b2` |
| Start from a clean copy | `52b61b2` | ready after 22 minutes with two build jobs on a busy machine (3.5 minutes on a free one yesterday). The start link works; without its token the server answers 401 |
| The real program in a browser | `52b61b2` | three runs with the program from the clean copy, looked at on desktop and phone width: right results, no page errors, nothing left behind |

After the Docker suites ran, only a note's wording and the run record changed in the server.

## Juice Shop v20.5.0, only inside the sandbox

| Endpoint | Proven live | Found in the source only, or not proven |
|---|---|---|
| `GET /rest/products/search` | SQL injection in `q`; error details returned | |
| `GET /redirect` | a missing input is handled badly | open redirect (`routes/redirect.ts:18`). The app refused every test request, so the live check says "inconclusive" |
| `GET /rest/languages` | error details returned | the rest: a file that only a build makes is missing |
| `GET /rest/user/whoami` | | nothing live |
| `POST /rest/user/login` | error details returned; malformed body handled badly | SQL injection in `email` |
| `POST /profile/image/url` | | SSRF |

The project was changed only by adding a `proofcell.json` with ten placeholders to our copy.

## Bugs found and fixed

- Checks passed although no request got further than a refused one. On `/redirect`, "open redirect: passed" stood next to
  a real one. The overview showed such runs as clear.
- An endpoint that always fails blamed inputs that had nothing to do with it.
- Findings in one handler were shown for other endpoints that load the same file.
- A crafted `pnpm-lock.yaml` of about 200 KB could use up the memory (security review; fixed, with a test).
- Cached packages stayed on an old Node after the base image was updated (security review; fixed, with a test).
- `HOME`, `PATH` and similar got made-up values, which can stop an app that would otherwise run.
- npm quietly installed other versions than those locked when the lockfile was out of date.
- An app that crashed at start was shown as a failed build.
- A failed clean-up was hidden inside the app's crash trace.
- Our own fixed sample app had a hole: a redirect to `/\host`.

The security review covered tonight's changes to the sandbox and server, by reading only. It found no new way out of the
sandbox, no injection, and no way for one project to tamper with the packages of another.

## What does not work yet

- An endpoint that refuses the ordinary request needs one that works, under `samples`. Until then most of its checks are
  inconclusive; the result says so first and links to the settings.
- A login is tested well only with a sample that has a working password.
