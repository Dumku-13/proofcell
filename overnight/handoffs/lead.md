# Handoff: lead

Kept by lead 8 (Claude Desktop), last changed 2026-12-26 13:50. Round 3 is finished; no successor is needed for it.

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
None. Every worker session is idle and everything is merged. The lead works in the project root on `build/proofcell`.

## D. Verification
Final regression on `a15a79a`, 2026-12-26 11:56 to 13:39: all 15 steps passed, nothing left behind in Docker. Numbers: `MORNING_REPORT.md`; logs and `summary`:
`.proofcell/clean/`; script: `.proofcell/regression-clean.sh` (needs a new results folder for each run, it deletes nothing). Only documents changed after it.
Earlier runs and what they found: `OVERNIGHT_STATUS.md`.

## E. Outstanding
- Decided: copies from before the `pip.conf` change need no marker, because no FastAPI project could be imported then.
- Open, small: old-style `-nspkg.pth` packages; FastAPI with Redis was tried once by hand, no suite has it; refused npm packages are only in the log; no overall time budget for the analysis; the limit of 200 inputs cuts silently;
  sandbox: lines without a package name (a bare Git address) are only in the log.
- Small, from the second review of the image clean-up: a build that failed by itself comes back from bollard as `DockerStreamError` and is treated as stopped (`image.rs`, `made.ended`);
  the kill switch is not watched while a server waits for the naming lock (up to 10 s); the build guard for DOMPurify does not look at worker bundles.
- Usage: two or three workers at a time; one window lasts about 1.5 hours with a lead and four.
- Review question for `python/files.rs`: more than 4,000 files or a file over 1 MiB is only logged, not shown to the user.


## F. Next actions
1. The user decides on the merge into `master` (a plain fast-forward), on publishing, and on the old Docker leftovers and worktrees: "Needs you" in `MORNING_REPORT.md`.
2. If work goes on: the small points of E first.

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
