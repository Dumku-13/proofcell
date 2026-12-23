# Morning report

State of `build/proofcell` on 2026-12-23, 02:45. The build is still running; this file is kept current.

## In short

Proofcell works end to end: import a Node/Express project, see its endpoints and what each one needs,
test one in an isolated Docker sandbox, watch it live, read the result, export a report, and have
everything removed again. It catches a flaw on every endpoint of the vulnerable test app and raises no
false alarm on the fixed one. It is not finished: some live detectors are missing, and it has only been
tried on small test apps, not on a real project.

Start it with:

```powershell
powershell -ExecutionPolicy Bypass -File start.ps1
```

## What works, and how it was checked

| Part | Evidence |
|---|---|
| Start from a clean copy | `start.ps1` in a fresh clone: ready after 144 s |
| Full run on every fixture endpoint | `node scripts/e2e.mjs`: passes. 14 of 14 runs complete in real sandboxes; a problem found on 7 of 7 endpoints of the vulnerable app; nothing above info on the fixed app |
| Sandbox isolation | Docker test compares it with an ordinary container: that one reaches the internet, the LAN and the host, the sandbox reaches none of them. Non-root, no capabilities, read-only root, limits read back |
| Clean-up, limits, crashing and hanging apps, Postgres, MySQL, MongoDB, Redis | 18 of 18 Docker tests in `pc-sandbox` |
| Cancel, kill switch, fixing an app and comparing, exports, deleting a project | `node scripts/controls.mjs` against real sandboxes: 19 of 21 checks pass. The 2 that fail are the replay verdict, see below |
| Scanner crash, failed clean-up, interrupted runs | Server tests with a stand-in engine, 9 of 9 |
| Only registry packages are installed | A Git dependency could run code during the image build. Reproduced, fixed, and covered by tests. Such packages are now left out and shown as missing |
| Source analysis (SQL, shell, path, XSS and more, with the path from input to sink) | Finds the four planted flaws in the vulnerable app, none in the fixed one |
| Live tests: SQL injection, command injection, path traversal, reflected XSS, planted secrets, invalid credentials, role bypass, access to another user's data | Fire on the vulnerable app, quiet on the fixed one |
| UI | Looked at in a browser with real runs: overview, import, project, endpoint, live run, result, access grid, comparison, replay, findings, audit log, kill switch dialog. No console errors. Every page also at phone width, nothing overflows. 35 unit tests |

## What does not work yet

- Live detectors still missing: SSRF, template injection, open redirect, header injection, NoSQL, input validation. Source analysis covers several of these.
- Replay sends the request again but cannot say whether the problem is still there. Comparing two runs does work.
- Source findings are attributed by file, so an endpoint can show a flaw of another route in the same file.
- Packages from a private npm registry or mirror are left out, on purpose for now. Endpoints that need them cannot be tested fully.
- Five smaller findings of the security review are open: database containers can fill the Docker disk, old images are never removed, large lockfiles, the sandbox network's own gateway address is not covered by the isolation test, and cancelling during a slow install is untested.

## Not verified

- Cancelling during a slow `npm install`. Cancelling while a cached image is being prepared works.
- Any real project. Only the fixtures in `fixtures/` were tested; Juice Shop was not tried.
- Linux and macOS.

## Not started

SBOM and dependency CVE check, FastAPI as a second stack.
