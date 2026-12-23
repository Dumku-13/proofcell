# Morning report

State of `build/proofcell` on 2026-12-23, 13:35. Everything that was started is finished and merged.

## In short

Proofcell works end to end: import a Node/Express project, see its endpoints and what each one needs,
test one in an isolated Docker sandbox, watch it live, read the result, fix the app, test again and
have the fix confirmed, export a report, and have everything removed. It finds problems on every
endpoint of the vulnerable test app and raises no false alarm on the fixed one.

The main limit: it has only been tried on small test apps, not on a real project.

Start it with one command. The first build takes three to four minutes:

```powershell
powershell -ExecutionPolicy Bypass -File start.ps1
```

## What works, and how it was checked

| Part | Evidence |
|---|---|
| Start from a clean copy | `start.ps1` in a fresh clone at 12:45: ready after 206 s, on a computer that already has the package caches |
| Full run on every fixture endpoint | `node scripts/e2e.mjs`: passes. 24 of 24 runs complete in real sandboxes, problems on 12 of 12 vulnerable endpoints, nothing above info on the fixed app |
| Fix and retest, replay, reports, cancel, kill switch, delete | `node scripts/controls.mjs`: passes, against real sandboxes. It also replaces the vulnerable app with the fixed one and requires every finding to be confirmed as fixed |
| Sandbox isolation | Docker test next to an ordinary container: that one reaches the internet, the LAN and the host, the sandbox reaches none of them. Non-root, no capabilities, read-only, limits read back |
| Clean-up, limits, hanging and crashing apps, Postgres, MySQL, MongoDB, Redis | All 23 Docker tests in `pc-sandbox` |
| Only npm registry packages are installed | A Git dependency could run code during the image build. Reproduced, fixed, tested |
| Server: failures, races, lost results | 26 tests with a stand-in engine |
| Dependency list, vulnerability check, SBOM | Automated tests use a local stand-in service. The real service (OSV) was asked once, for the 65 packages of the vulnerable test app: it knows of no vulnerability in them, so a real advisory has not been seen on screen. Nothing is sent without a confirmation each time, and each lookup is in the audit log. A security review found five flaws, among them a false "all clear" for an outdated lockfile; all five are fixed, with tests |
| Live tests | SQL, command, path and XSS injection, NoSQL, header and template injection, SSRF, open redirect, input validation, planted secrets, missing or invalid credentials, role bypass, access to another user's data |
| Source analysis | SQL, shell, path, XSS, SSRF, redirect and more, with the path from input to sink |
| UI | Looked at in a browser with real runs, at desktop and phone width. No console errors. 40 unit tests, and Playwright tests, with an accessibility check (axe) of every screen at both sizes. The Playwright tests use stand-in data, not a real sandbox |

"Fixed" is strict: a finding closes only when a later run examined the same input or file again, the app
answered normally, and the check that found it passed. Otherwise it stays open as "not verified".

## What does not work yet

- Dependencies from a pnpm lockfile are not read; only package-lock.json and yarn.lock are. For package-lock.json, a missing package is noticed, but not an installed version that no longer fits package.json.
- Source findings outside a route's own code, such as in a shared helper, show for every endpoint that uses the file. Proofcell cannot tell which of them is affected.
- An endpoint that refuses its sample request, such as a login with a wrong password, cannot be tested well: most checks show as "inconclusive". A good sample in `proofcell.json` helps.
- The headers of a test user in `proofcell.json` are left out of the injection checks, because changing the sign-in header only gets the request refused. A second header that is not for signing in is left out too. The result says which headers were not tested.
- Packages from a private npm registry or mirror are left out, on purpose for now. Endpoints that need them cannot be tested fully.
- Without a `proofcell.json` that names test users, the access checks cannot say much. The UI says so.

## Not verified

- Any real project. Juice Shop was not tried.
- Linux and macOS.
- Docker older than version 28: Proofcell refuses to start a sandbox there, which was not tried out.

## Not started

FastAPI as a second stack. Semgrep, named in the brief next to our own source analysis, was left out for now.

## Good to know

- Nothing was pushed. All work is on the local branch `build/proofcell`; `master` was not touched by this build.
- Three linked sessions built the engine, scanners and UI on their own branches, all merged here.
- Work stopped from about 02:40 to 06:50, and from about 08:10 to 11:50, because of the usage limit.
- The disk is over 90% full. `target/` here and in `.claude/worktrees/*` are build output and can be deleted.
