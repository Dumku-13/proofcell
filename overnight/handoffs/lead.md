# Handoff: lead

Kept by lead 8 (Claude Desktop), last changed 2026-12-26 02:40. The app refused to start a successor (only on the user's own words); a card "Proofcell lead 9" waits for the user. Until then lead 8 goes on, with subagents in the old worktrees.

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

**One placeholder is left** in `deps.rs`: `mod pypi` becomes `use pc_analyzer::pypi;` when the analyzer is merged.

## C. Current work
Three Sonnet subagents of lead 8, each alone in the worktree of the old session (those sessions are full, idle and stay as they are). If one is gone: `git log`, `git status` in its worktree, then a new one.

| Role | Worktree and branch | Task | Brief |
|---|---|---|---|
| analyzer | `.claude/worktrees/analyzer-fastapi-0f6871`, `claude/analyzer-fastapi-0f6871` | first an endless loop in a test of `dbcde8d`, then the 12 review findings (1 to 7, 9, 10 before the merge), then `is_python_leftover` shared (a project's own folder `env/`) | `overnight/handoffs/analyzer.md` on the branch, `review-analyzer-c1d9353.md` in the shared notes |
| sandbox | `.claude/worktrees/sandbox-fastapi-28ca01`, `claude/sandbox-fastapi-28ca01` | FastAPI runs (`c618505`; its author reports 43 of 43 Docker tests on `25a51d2`, not repeated by the lead). Now the four fixes of the security review, see E. Merge after those | `overnight/handoffs/sandbox.md` on the branch |
| ui | `.claude/worktrees/ui-round-3-d3fd3a`, `claude/ui-round-3-d3fd3a` | told to finish the first run, commit and stop, because of the usage limit; tasks 2 and 4 are open | `overnight/handoffs/ui.md` in the root |
| scanners | `.claude/worktrees/scanners-semgrep-b74bf5`, `claude/scanners-semgrep-b74bf5` | nobody at work; tasks 3 and 4 when analyzer and sandbox are merged | task list; `analyzer-for-sandbox-and-scanners.md` in the shared notes |

Shared notes: a folder of the desktop app.

## D. Verification
- `56b87fa`: `pc-core`, `pc-store`, `pc-deps`, `pc-server` 123 passed; clippy and fmt clean. e2e with two Express endpoints of each app passed.
- `6f551d3`: `pc-sandbox` 22 fast tests passed, clippy (sandbox, server) and fmt clean. 19 Docker tests (all tool runs, databases, isolation, orphans) passed in 471 s, nothing left behind; the other 20 of that suite not run.
- `f28ec31`: `pc-scanners`, `pc-server` 156 passed, clippy for both clean. `b6c06c4`: `pnpm check` passed; browser specs 63 passed, 1 failed (`e2e/map.spec.ts:40`, over its 60 s; 2 of 3 repeats failed too). Fix claimed in `3b33c04` on the UI branch, not checked.
- Not run this round: the whole workspace after the merges, the whole Docker suites, `controls.mjs`, accuracy, anything FastAPI in Docker.

## E. Outstanding
- Security review of 2026-12-26, 02:30 (read only, no way out of the sandbox found; 3 medium, 3 low). With the sandbox: pip installs as root into `/usr/local` (a wheel can replace `sh`, `timeout`, or modules pip loads later) -> own build user
  and prefix, absolute paths, numeric user; packages left out are missing from `info.mocked`; `proofcell.json`'s database address reaches a FastAPI app. Lead: secrets in Semgrep's error output (fixed). Analyzer, then lead at the merge: a project's
  own `env/` folder is skipped silently -> use `pc_analyzer::is_python_leftover` in `import.rs` and `semgrep/mod.rs::python_files`.
- Before the merge of the sandbox, look at the diff of those fixes; a second full security review is not needed.
- `vuln-fastapi` cannot be imported by the server of `build/proofcell`: `entry` `app.main:app` is only understood by the analyzer's branch (`config.rs`, `check_entry`). Check the import after that merge; a rebuild alone does not help.
- Usage: 11% to 34% between 02:20 and 02:32; reset 06:50, a one-shot wakes lead 8 at 06:54. One window lasts about 1.5 hours with a lead and four workers at once (27% to 100% between 21:07 and 22:00). Weekly 17%. Two or three workers at a time; Semgrep, analyzer and sandbox before UI polish. Before a window ends: commit, and a one-shot `CronCreate` just after the reset wakes the lead.
- Review question for `python/files.rs`: more than 4,000 files or a file over 1 MiB is only logged, not shown to the user.

- Contract question of the analyzer (lead's): `Endpoint` does not say that a body field is a form field (`Form(...)`), so JSON goes to it and gets 422. Needs a field in `pc-core`, or a retry as urlencoded on 422. Decided: `Param.form: bool` (default false, left out of the JSON when false), added by the lead right after the analyzer is merged; the analyzer sets it for `Form(...)`, the live checks then send such a body urlencoded.

## F. Next actions
1. (done) Semgrep merged and connected.
2. Analyzer: merge after findings 1 to 7, 9 and 10 are fixed and tested, remove placeholder 3, check that `vuln-fastapi` can be imported.
3. Merge sandbox task 2, then `node scripts/e2e.mjs --fastapi`. Then scanners' task 3 (live checks on FastAPI) and 4.
4. (done) security review; its fixes are in E.
5. UI: review and merge what the subagent commits; look at the screens.
6. Final regression on one commit: `fast-test.mjs`, clippy, fmt; Docker suites of sandbox and detectors; `e2e.mjs`, `controls.mjs`; `accuracy.mjs` in parts; `pnpm check` and browser specs; `ui/e2e-real/tour.mjs` with a FastAPI project; nothing left behind in Docker.
7. `README.md` (Python, Semgrep, limits), `DECISIONS.md`, `PROGRESS.md`, `OVERNIGHT_STATUS.md`, a new `MORNING_REPORT.md`, then a short, plain report to the user.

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
