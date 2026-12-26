# Morning report

State of `build/proofcell` after round 3, 2026-12-25 evening to 2026-12-26. Nothing was pushed, deployed or merged into `master`.
The report of the night before is in Git (`git show c47f995:MORNING_REPORT.md`).

## In short

Proofcell now tests Python/FastAPI projects as well as Node/Express ones, along the whole path: import, endpoints, map, sandbox, live
checks, fix and test again, report. Semgrep is a second source scanner, installed on a click. The screens were gone through as a first-time
user and mended.

Start: `powershell -ExecutionPolicy Bypass -File start.ps1 -Port 7879`. The start page offers a sample of each kind. The other port is needed because a Proofcell
server of 24 December still runs on 7878 (process 21188, see "Needs you").

## New

| Area | What |
|---|---|
| FastAPI | Endpoints and inputs are read from the source without running it. The app runs under `uvicorn` on Python 3.13 in the same sandbox as Express |
| Python packages | Only ready-made wheels from pypi.org, so no code of a package runs during the install. `uv.lock`, `poetry.lock` and `Pipfile.lock` decide the versions. What is left out is named in the result |
| Databases for FastAPI | PostgreSQL, MySQL and MongoDB are part of the tests. Redis was tried once by hand with an app without flaws; no suite repeats it |
| Semgrep | 449 MB, downloaded only when you say so. Runs without network and with our own rules; no source leaves the machine. Findings are merged with ours |
| Live checks | Python tracebacks and database errors count as evidence, forms are attacked too, and a crash the sandbox itself causes blames no input |
| Screens | First run explained step by step, map by keyboard, error pages that say what failed, phone history with project and time. Before the first test nothing looks like "no problems" |

## Tests, with results

All 15 steps passed on one version, `a15a79a`, 2026-12-26 11:56 to 13:39. Logs: `.proofcell/clean/`.

| Suite | Result |
|---|---|
| Fast Rust tests, whole workspace | 443 passed, 0 failed; the 87 ignored ones need Docker and are the rows below |
| Lint, format, build | clean, no warnings |
| UI: types, lint, unit tests, production build | passed, 102 unit tests |
| `e2e.mjs`: both sample pairs, every endpoint | 48 of 48 as expected: every planted flaw found, nothing on the fixed apps |
| `controls.mjs`: fix and test again, replay, cancel, kill switch, delete | 40 of 40 |
| Live detectors (Docker) | 25 of 25 |
| Semgrep on the samples (Docker) | 4 of 4 |
| Sandbox: isolation, limits, clean-up (Docker) | 45 of 45 |
| Image building and clean-up (Docker) | 13 of 13 |
| UI in a browser with a stand-in server, with accessibility checks | 85 of 85 |
| The real program in a browser, Express | passed |
| The real program in a browser, FastAPI | passed |
| Accuracy on all sample apps | 92 endpoints, 94 expectations: 80 right, 4 found in the source only, 10 inconclusive, 0 missed, 0 false findings. Replay: 39 confirmed, 12 not judged |
| Left behind in Docker | nothing: containers, networks and nameless images the same before and after |

"Inconclusive" and "source only" are not failures of the run: nothing was proven live there, and the result says so.

## Bugs found and fixed

- The first full run (`bf65b22`) failed in 2 of 15 steps. Two servers that installed the same packages at once took the image's name from each
  other: one build failed, or an image stayed on disk without a name. The first fix (`30b460a`) left a gap of a moment, which the check after
  the next run showed; closed in `285b415`, with a test that reproduced it.
- A build stopped at the wrong moment left one step on disk (3 of 14 tries). It is now looked for and removed.
- The security review of the new Docker and pip code: its findings are fixed (`315b655`). The later fixes to naming and clean-up of images had a
  review of their own: nothing that blocks a merge; what it found small is listed below.
- A private Python index could have let a private package pass for a public one. Now only a lockfile counts as proof.
- Some Python code kept the analysis busy for so long that it looked hung.
- `jwt.decode` without a check of the signature was missed in one form, and a MongoDB query with an untyped body value in another.
- Packages of a flat `requirements.txt` were all called "direct", which that file cannot say.

## What does not work yet

- The source of a FastAPI project is only scanned with Semgrep. Without it the result says "not tested".
- Unsafe `pickle` and `yaml` loading is found in the source, not proven live.
- Of the Python lockfiles only `uv.lock` was tried in a real sandbox; `poetry.lock` and `Pipfile.lock` only in fast tests. Old-style `-nspkg.pth`
  packages and a hostile wheel were not tried.
- No overall time limit for reading a project. More than 200 inputs are cut without a word in the result.
- npm packages that were refused and bare Git addresses in a requirements file are only named in the log.
- The live NoSQL check only sees a refusal turn into a success.
- Replay says "could not judge" where the proof is only in the app's log.
- Lines cross on the map of the FastAPI sample. There is no light theme. Nobody tried a screen reader, or the Semgrep installation and the advisory
  check from the screens against the real services. The fix for a browser notice about resizing is not proven: it could not be provoked before either.
- Two servers on one Docker: one can remove a build step, or an image that has no name yet, which the other is about to use. That build fails and works when it is run
  again. A build that failed by itself makes this a little more likely than it need be: it is treated like a stopped one (`image.rs`, `made.ended`; one line to mend).
- After a stopped build, a step can still stay on disk if Docker finished two of them unseen or took longer than four seconds. While an image gets its name, the
  kill switch can take up to ten seconds, and only when another server holds the lock.
- Docker shares the kernel with this machine. The sandbox is not a boundary for malware.

## Needs you

1. Merging `build/proofcell` into `master`: it is a plain fast-forward, `master` has nothing the branch lacks.
   Pushing: this repository has no remote yet. Before it goes anywhere public:
   - Done in `a15a79a`: made-up test keys are put together from pieces, private remarks are out of `overnight/`, and the code viewer runs on DOMPurify 3.5.0
     instead of a copy of 3.4.17 with two published flaws. `pnpm audit` reports nothing. Every key-like string in the whole history was checked: all are invented.
   - Still open: older commits hold the test keys as one piece, the private remarks and a private e-mail address. For a public repository, publish one fresh commit
     with a no-reply address instead of this history.
   - There is no licence file. The Rust packages were not checked for known flaws (`cargo audit` is not installed).
2. Old Docker leftovers from before the fixes: 14 nameless images of 24 December, three Python ones of 26 December and four empty networks of 23 December
   (`proofcell-...`). They are only disk space.
3. Old worktrees and sessions. All of them are idle and merged.
4. The Proofcell server of 24 December on port 7878 (process 21188). This session did not start it, so it was left running. It shows the old version.

## Two things about how the work went

- The lead worked for most of the night in the folder of the finished UI session (`.claude/worktrees/ui-round-3-d3fd3a`) instead of the project root. The
  app refused direct writes there; edits through the command line were not checked. As far as can be seen, none of that session's work was overwritten. The
  folder still holds an uncommitted, older copy of `crates/pc-sandbox/src/image.rs`, which is not needed.
- `overnight/handoffs/ui.md` is out of date for the same reason: the app refused the write. The present state is in `overnight/handoffs/lead.md`.
