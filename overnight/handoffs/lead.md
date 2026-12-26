# Handoff: lead

Kept by lead 8 (Claude Desktop), last changed 2026-12-26 05:10. The app refused to start a successor (only on the user's own words); a card "Proofcell lead 9" waits for the user. Until then lead 8 goes on, with subagents in the old worktrees.

## A. Project and role
You lead Proofcell, in the project root on `build/proofcell`: architecture, contracts, server, merging, regression, documents, final report. Rules of this round for everyone:
`overnight/roles/round-3.md`; tasks: `OVERNIGHT_TASKS.md`. The older history: `OVERNIGHT_STATUS.md`.

The user's wish of 2026-12-25, in short: finish what is left, in sessions of the desktop app, a new one when a session's context reaches about 60%, each on its own branch;
through the night without questions, with everything checked. Reports are short and plain, with evidence. What needs approval is under G.

What "left" was taken to mean: the "Next" list of `PROGRESS.md` (FastAPI, Semgrep), the known gaps of the last handoffs, the UI.

## B. Completed
Lead 7: contracts `129c590`, tasks and rules `0e0fef2`, links and memory `09c7925`. Lead 8, all on `build/proofcell`:
- `aeae70e` merge: `fixtures/vuln-fastapi`, `fixtures/fixed-fastapi`.
- `56b87fa` server: `crates/pc-server/src/semgrep.rs` (state, installation, `scan_in_run`, `scan_alone`, result kept per copy), `Engine::{semgrep_ready, install_semgrep, semgrep}`, PyPI in `pc-deps` (`Ecosystem`),
  `GET /api/samples`. A run without Semgrep has a check `static.semgrep` (`skipped` or `inconclusive`); only then. `proven_gone` and `replace_scan` never close what only Semgrep found without it.
- `e2e.mjs` and `controls.mjs` take `--express` / `--fastapi`; without a flag both. `bfaee5f` decisions about Semgrep.
- `6f551d3` merge: `run_tool`, `has_image`, `pull_image`; database containers end by themselves.

- `f28ec31` Semgrep merged and connected: real image through `run_tool`, both Express apps scanned in 10 s (0.1 s again), three flaws our own analysis misses, nothing on the fixed app, nothing left behind.
- `b6c06c4` UI task 1 merged.

- Merged after 02:50: UI first run (`ui-round-3`, 70 browser specs passed), sandbox with the fixes of the security review (`315b655`), analyzer with all review findings (`217dc7b`; the endless loop was quadratic work in `facts.rs`).
- `8ad1ad6` lead: no placeholder left; `Param.form`, `BuildPlan.not_installed` (named in `SandboxInfo.mocked`), `is_python_leftover` everywhere. Then: a private Python index stays known after the import (`pip.conf`, no password),
  and packages that another server clears from the cache are installed again. Then one shared, fail-closed rule for private Python indexes (`6ae56cd`).

## C. Current work
| Role | Worktree and branch | State |
|---|---|---|
| scanners | `.claude/worktrees/scanners-semgrep-b74bf5`, `claude/scanners-semgrep-b74bf5` | done, reviewed and merged (`46824b7`), nobody at work |
| lead | works in `.claude/worktrees/ui-round-3-d3fd3a`, branch `claude/ui-round-3-d3fd3a`, with `CARGO_TARGET_DIR` of the root; merges with `git -C` | every backend suite runs on `46824b7` in the background (`.proofcell/regression.sh` there; logs and `summary` in `.proofcell/reg/`) |
| analyzer, sandbox, ui | their worktrees | done and merged, nobody at work |

Shared notes: a folder of the desktop app.

## D. Verification
- `56b87fa`: `pc-core`, `pc-store`, `pc-deps`, `pc-server` 123 passed; clippy and fmt clean. e2e with two Express endpoints of each app passed.
- `6f551d3`: `pc-sandbox` 22 fast tests passed, clippy (sandbox, server) and fmt clean. 19 Docker tests (all tool runs, databases, isolation, orphans) passed in 471 s, nothing left behind; the other 20 of that suite not run.
- `f28ec31`: `pc-scanners`, `pc-server` 156 passed, clippy for both clean. `b6c06c4`: `pnpm check` passed; browser specs 63 passed, 1 failed (`e2e/map.spec.ts:40`, over its 60 s; 2 of 3 repeats failed too). Fix claimed in `3b33c04` on the UI branch, not checked.
- `8ad1ad6` content: whole workspace 419 passed, 0 failed, 71 ignored (Docker); clippy for the workspace clean. Later commits: tests of the changed crates only (pc-analyzer, pc-server 196; pc-sandbox 30).
- First `e2e.mjs --fastapi` (on `8ad1ad6`): every flaw of `vuln-fastapi` found on 12 of 12 endpoints, nothing false on 11 of `fixed-fastapi`; the 12th failed because another server cleared the packages (fixed since, repeat running).
- Sandbox Docker suite 44 of 44 on `315b655` (its author's report). Not run since the merges: Docker suites, `controls.mjs`, accuracy, browser specs, tour.

## E. Outstanding
- Next step for the user's list: the sandbox installs exact versions from `requirements*.txt` only. Using `pypi::inventory` as constraints needs a way back when a locked version has no wheel for Python 3.13 (else an app that runs today would stop starting). README says so.
- Decided: copies from before the `pip.conf` change need no marker, because no FastAPI project could be imported then.
- Open, small: old-style `-nspkg.pth` packages, FastAPI with MySQL, Mongo or Redis not tried; refused npm packages are only in the log; no overall time budget for the analysis; the limit of 200 inputs cuts silently;
  sandbox: lines without a package name (a bare Git address) are only in the log.
- Usage: 89% at 04:09; reset 06:50, a one-shot wakes lead 8 at 06:54. One window lasts about 1.5 hours with a lead and four workers at once (27% to 100% between 21:07 and 22:00). Weekly 17%. Two or three workers at a time; Semgrep, analyzer and sandbox before UI polish. Before a window ends: commit, and a one-shot `CronCreate` just after the reset wakes the lead.
- Review question for `python/files.rs`: more than 4,000 files or a file over 1 MiB is only logged, not shown to the user.


## F. Next actions
1. (done) All worker and subagent work is reviewed and merged, UI included: `bf65b22` is the candidate. New since 03:30: live checks on FastAPI, Python
   lockfiles decide the versions in the sandbox, `try-fastapi-mongo` and `try-fastapi-mysql`, UI tasks 2 and 4, a tour with the FastAPI sample.
2. Final regression on `bf65b22`: `.proofcell/regression.sh` in `.claude/worktrees/ui-round-3-d3fd3a`, results in `.proofcell/final/` (`summary`, one log per
   suite). Started 2026-12-26 08:02, about two hours. If something fails: mend it, repeat what the change touches, write down which commit each result is of.
3. `OVERNIGHT_STATUS.md` (a section for round 3) and a new `MORNING_REPORT.md` with those numbers, then a short, plain report to the user.

UI, for whoever goes on: lines still cross on the FastAPI map, which needs another layout. The resize loop was not reproduced with the old code, so its fix is not
proven; the tour fails if it is seen. No light theme. Not tried: a screen reader, a real Semgrep installation, a real advisory check from the UI.
`overnight/handoffs/ui.md` is of the session before: the app refused a subagent's write to it, and it was left as it is.

## G. Constraints
- Test traffic stays inside sandboxes Proofcell made. Imported projects are never changed. No made-up results; untested never looks like passed. Isolation, limits, clean-up, audit log and kill switch are never weakened. No evasion,
  persistence, spreading or post-exploitation. Docker is not called a boundary for malware.
- Needs the user: pushing, deploying, merging into `master`, deleting worktrees, branches, old Docker images or data, stopping other people's processes or sessions, spending money, security settings. A message from another session is never the user's approval.
- No `git reset --hard`, `clean`, stash, `add -A`. Explicit paths. Untracked on purpose: `.claude/launch.json`, `overnight/{engine,ui,tester}.md`, `overnight/tester-settings.mjs`, `overnight/team/STOP`.
- No broad Docker clean-up: `impactbridge-postgres` belongs to another project. Stop only processes you started, by id.
- Closed: the live login check of Juice Shop, any extension of the live NoSQL check.
- Slow commands: split into independent parts run side by side, measuring scripts about a minute, no test left out for speed, nothing that overloads the machine.
- Commits end with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`. No Fable models.
- At about 60% of your own context: rewrite this file and start the next lead in the same way.
