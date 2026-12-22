# Morning report

State of `build/proofcell` on 2026-12-23, 02:25. The build is still running; this file is kept current.

## In short

Proofcell works end to end: import a Node/Express project, see its endpoints and what each one needs,
test one in an isolated Docker sandbox, watch it live, read the result, export a report, and have
everything removed again. It is not finished: several live detectors are missing, and one serious
security issue is open.

**Until that issue is fixed, import only projects you trust.** A project with a Git dependency may be
able to run its own code while the sandbox image is being built, when the network is available.

Start it with:

```powershell
powershell -ExecutionPolicy Bypass -File start.ps1
```

## What works, and how it was checked

| Part | Evidence |
|---|---|
| Start from a clean copy | `start.ps1` in a fresh clone: ready after 144 s |
| Full run on every fixture endpoint | `node scripts/e2e.mjs`: 14 of 14 runs complete in real sandboxes; no findings above info on the fixed app; problems found on 6 of 7 endpoints of the vulnerable app |
| Sandbox isolation | Docker test compares it with an ordinary container: that one reaches the internet, the LAN and the host, the sandbox reaches none of them. Non-root, no capabilities, read-only root, limits read back |
| Clean-up, limits, crashing and hanging apps, Postgres, MySQL, MongoDB, Redis | 17 of 17 Docker tests in `pc-sandbox` |
| Cancel, kill switch, scanner crash, failed clean-up, interrupted runs | Server tests with a stand-in engine, 9 of 9 |
| Source analysis (SQL, shell, path, XSS and more, with the path from input to sink) | Finds the four planted flaws in the vulnerable app, none in the fixed one |
| Live tests: SQL injection, invalid credentials, role bypass, access to another user's data | Fire on the vulnerable app, quiet on the fixed one |
| UI | Looked at in a browser with real runs: overview, import, project, endpoint, live run, result, access grid, comparison, replay, findings, audit log, kill switch dialog. No console errors, no requests to other hosts. 35 unit tests |

## What does not work yet

- **Security, open:** code execution during the image build through a Git dependency (from a code review, not tried out). Five smaller findings from the same review are open too.
- Live detectors still missing: command injection, path traversal, XSS, SSRF, template injection, open redirect, header injection, NoSQL, input validation, planted secrets (canary). Source analysis covers several of these.
- The environment leak in `GET /debug` of the vulnerable fixture goes unnoticed.
- The command injection in `POST /tools/ping` is also reported as SQL injection, which is wrong.
- Replay sends the request again but cannot say whether the problem is still there.
- Source findings are attributed by file, so an endpoint can show a flaw of another route in the same file.

## Not verified

- The kill switch and cancel during a slow `npm install`.
- Any real project. Only the fixtures in `fixtures/` were tested; Juice Shop was not tried.
- Linux and macOS.

## Not started

SBOM and dependency CVE check, FastAPI as a second stack.
