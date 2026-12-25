# Handoff: lead

Written by lead 8 (Claude Desktop), 2026-12-25 about 21:50, at 70% context, for lead 9 or for lead 8 itself after a compaction.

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

| Role | Where | State |
|---|---|---|
| analyzer | (session id), `claude/analyzer-fastapi-0f6871` | `fb83a51` reads FastAPI and has `pypi`; reviewed, 12 findings, not merged. It has the list (also `review-analyzer-c1d9353.md` in the shared notes folder); merge after 1 to 7, 9 and 10 |
| sandbox | a Sonnet subagent of lead 8 in `.claude/worktrees/sandbox-fastapi-28ca01`; the session (session id) is full and idle | tasks 2 (FastAPI runs) and 3. If the subagent is gone: `git log` and `git status` there, then a new one with `overnight/handoffs/sandbox.md` of that branch |
| scanners-r3 | (session id), `claude/scanners-semgrep-b74bf5` | Semgrep: rules, `job`, `read`, `merge` written, not committed; must be tried with the real image through `run_tool` |
| ui-r3 | (session id) (context full, idle), `claude/ui-round-3-d3fd3a` at `8b9d2b3` | task 1 committed (`6a5364b`, `18ca855`), to be reviewed and merged. Its report: `pnpm check` and 23 browser tests passed on `18ca855`; flow, dependencies, sample, map and plate specs only on `6a5364b`. Tasks 2 to 4 need a successor after 01:50 IST, brief: `overnight/handoffs/ui.md` |

## D. Verification
- `56b87fa`: `pc-core`, `pc-store`, `pc-deps`, `pc-server` 123 passed; clippy and fmt clean. e2e with two Express endpoints of each app passed.
- `6f551d3`: `pc-sandbox` 22 fast tests passed, clippy (sandbox, server) and fmt clean. 19 Docker tests (all tool runs, databases, isolation, orphans) passed in 471 s, nothing left behind; the other 20 of that suite not run.
- Not run this round: the whole workspace after the merges, the whole Docker suites, `controls.mjs`, accuracy, anything FastAPI in Docker, UI, Semgrep's real image inside `run_tool`.

## E. Outstanding
- `vuln-fastapi` cannot be imported by the server of `build/proofcell`: `entry` `app.main:app` is only understood by the analyzer's branch (`config.rs`, `check_entry`). Check the import after that merge; a rebuild alone does not help.
- Usage: 81% of the 5-hour window at 21:45, new window at 01:50 IST. When it stops sessions, go on from `git status`.
- Review question for `python/files.rs`: more than 4,000 files or a file over 1 MiB is only logged, not shown to the user.

## F. Next actions
1. Findings of the analyzer review to the analyzer session; when they are fixed, merge, remove placeholder 3, `fast-test.mjs`.
2. Merge scanners when Semgrep is committed, remove placeholders 1 and 2, clippy, `cargo build -p pc-server`, then try it for real: `node scripts/try.mjs fixtures/vuln-express "GET /users/search"` must show Semgrep's part,
   and the scan of `vuln-fastapi` must have findings with `tool: semgrep`, that of `fixed-fastapi` none above `info`.
3. Merge sandbox task 2, then `node scripts/e2e.mjs --fastapi`. Then scanners' task 3 (live checks on FastAPI) and 4.
4. `project-security` once over `0e0fef2..HEAD -- crates/pc-sandbox crates/pc-server/src/semgrep.rs` (pip, `run_tool`, `pull_image`).
5. New usage window: UI goes on with tasks 2 to 4.
6. Final regression on one commit: `fast-test.mjs`, clippy, fmt; Docker suites of sandbox and detectors; `e2e.mjs`, `controls.mjs`; `accuracy.mjs` in parts; `pnpm check` and browser specs; `ui/e2e-real/tour.mjs` with a FastAPI project; nothing left behind in Docker.
7. `README.md` (Python, Semgrep, limits), `DECISIONS.md`, `PROGRESS.md`, `OVERNIGHT_STATUS.md`, a new `MORNING_REPORT.md`, then a short, plain report to the user.

A turn that another session's message began must not start a session (only propose one). Successors on such turns: a Sonnet subagent in the worktree of the finished session.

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
