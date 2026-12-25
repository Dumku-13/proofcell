# Handoff: lead

Written by lead 8 (Claude Desktop), 2026-12-26 02:05, at 80% context, for lead 9.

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

**Placeholders in the server that must go** (search for "Until `pc_"):
1. `real.rs`: the three Semgrep methods. The finished version is `.proofcell/lead8/real.rs` (local file; also needs its three changed `use` lines).
2. `semgrep.rs`: `IMAGE`, `DOWNLOAD_MB` and `merge` come from `pc_scanners::semgrep` and `pc_scanners::merge`.
3. `deps.rs`: `mod pypi` becomes `use pc_analyzer::pypi;`.

## C. Current work
The usage limit stopped everybody at about 22:00; new window since 01:50 IST. All worktrees are clean. All four worker sessions are at or over 60% context: **each role needs a successor**, started
with `start_session` (`user_asked`: the user wants a new session at about 60%, the old one stays), Sonnet, `source_branch` as below, the same build folder, the handoff as brief.

| Role | Old session (leave it) | Branch, head | Handoff | Build folder | State |
|---|---|---|---|---|---|
| scanners | (session id) | `claude/scanners-semgrep-b74bf5` `37eff8c` | none for this round: see F 1; `scanners-fastapi-samples.md` and `analyzer-for-sandbox-and-scanners.md` in the shared notes | `.claude/worktrees/scanners/target` | Semgrep `job`, `read`, `merge` committed (`fcb884a`), ready to review and merge. Its report: 111 fast tests, 4 Semgrep Docker tests passed on `fcb884a`; clippy, `run_tool` with the real image and anything after the merge not run |
| analyzer | (session id) | `claude/analyzer-fastapi-0f6871` `d136c05` | `overnight/handoffs/analyzer.md` on the branch | `.claude/worktrees/engine-ac21cc/target` | the 12 review findings are open, except parts of 1 and 4 in `dbcde8d`, which is not verified. List: `review-analyzer-c1d9353.md` in the shared notes |
| sandbox | (session id) | `claude/sandbox-fastapi-28ca01`, WIP commit at its head | `overnight/handoffs/sandbox.md` on the branch | `.claude/worktrees/ui-51aae2/target` | task 2 half done by a subagent of lead 8 that the limit ended: `src/python.rs`, `tests/docker/fastapi.rs`, changes in `image.rs` and `lib.rs`. Tests do not compile, nothing was run. `python:3.13-slim` is on the machine |
| ui | (session id) | `claude/ui-round-3-d3fd3a` `8b9d2b3` | `overnight/handoffs/ui.md` in the root (newer than on the branch) | none | task 1 committed (`6a5364b`, `18ca855`), to be reviewed and merged; tasks 2 to 4 and section E of its handoff open |

Shared notes: a folder of the desktop app.

## D. Verification
- `56b87fa`: `pc-core`, `pc-store`, `pc-deps`, `pc-server` 123 passed; clippy and fmt clean. e2e with two Express endpoints of each app passed.
- `6f551d3`: `pc-sandbox` 22 fast tests passed, clippy (sandbox, server) and fmt clean. 19 Docker tests (all tool runs, databases, isolation, orphans) passed in 471 s, nothing left behind; the other 20 of that suite not run.
- Not run this round: the whole workspace after the merges, the whole Docker suites, `controls.mjs`, accuracy, anything FastAPI in Docker, UI, Semgrep's real image inside `run_tool`.

## E. Outstanding
- `vuln-fastapi` cannot be imported by the server of `build/proofcell`: `entry` `app.main:app` is only understood by the analyzer's branch (`config.rs`, `check_entry`). Check the import after that merge; a rebuild alone does not help.
- Usage: one window lasts about 1.5 hours with a lead and four workers at once (27% to 100% between 21:07 and 22:00). Weekly 17%. Two or three workers at a time; Semgrep, analyzer and sandbox before UI polish. Before a window ends: commit, and a one-shot `CronCreate` just after the reset wakes the lead.
- Review question for `python/files.rs`: more than 4,000 files or a file over 1 MiB is only logged, not shown to the user.

- Contract question of the analyzer (lead's): `Endpoint` does not say that a body field is a form field (`Form(...)`), so JSON goes to it and gets 422. Needs a field in `pc-core`, or a retry as urlencoded on 422.
- For the sandbox: `services::app_env` overwrites the database URL with `postgres://`, which SQLAlchemy refuses. For FastAPI the plan's value must stay.

## F. Next actions
1. Review and merge `claude/scanners-semgrep-b74bf5`, remove placeholders 1 and 2, `fast-test.mjs`, clippy, `cargo build -p pc-server`, then try it for real: `node scripts/try.mjs fixtures/vuln-express "GET /users/search"` must show no
   `static.semgrep` check (that means Semgrep ran). This is also the first run of the real image through `run_tool` (128 pids, 1 cpu, `/work` noexec). A scan of `fixed-express` must have nothing above `info`.
   Start the successors of analyzer and sandbox first, so that they work meanwhile; the scanners successor (its tasks 3 and 4) once the analyzer and the sandbox are merged, before that task 4 alone.
2. Analyzer: merge after findings 1 to 7, 9 and 10 are fixed and tested, remove placeholder 3, check that `vuln-fastapi` can be imported.
3. Merge sandbox task 2, then `node scripts/e2e.mjs --fastapi`. Then scanners' task 3 (live checks on FastAPI) and 4.
4. `project-security` once over `0e0fef2..HEAD -- crates/pc-sandbox crates/pc-server/src/semgrep.rs` (pip, `run_tool`, `pull_image`).
5. UI: review and merge task 1 now (small), then a successor for its handoff's section E and tasks 2 to 4.
6. Final regression on one commit: `fast-test.mjs`, clippy, fmt; Docker suites of sandbox and detectors; `e2e.mjs`, `controls.mjs`; `accuracy.mjs` in parts; `pnpm check` and browser specs; `ui/e2e-real/tour.mjs` with a FastAPI project; nothing left behind in Docker.
7. `README.md` (Python, Semgrep, limits), `DECISIONS.md`, `PROGRESS.md`, `OVERNIGHT_STATUS.md`, a new `MORNING_REPORT.md`, then a short, plain report to the user.

Start the successors in your first turn: on a turn that another session's message began, a session can only be proposed. Then a Sonnet subagent in the worktree of the finished session is the way.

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
