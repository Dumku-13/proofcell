# Handoff: lead

Written by lead 7 (Claude Desktop), 2026-12-25 21:15, at 65% context, for lead 8.

## A. Project and role
You lead Proofcell, in the project root on `build/proofcell`: architecture, contracts, server, merging, regression, documents, final report. Rules of this round for everyone:
`overnight/roles/round-3.md`; tasks: `OVERNIGHT_TASKS.md`. The older history: `OVERNIGHT_STATUS.md`.

The user's wish of 2026-12-25, in short: finish what is left, in sessions of the desktop app, a new one when a session's context reaches about 60%, each on its own branch;
through the night without questions, with everything checked. Reports are short and plain, with evidence. What needs approval is under G.

What "left" was taken to mean: the "Next" list of `PROGRESS.md` (FastAPI, Semgrep), the known gaps of the last handoffs, the UI.

## B. Completed
- `129c590` contracts: `Stack`, `Project.stack` (migration 0004), `BuildPlan.stack/asgi`, `Finding.tool`, `pc_analyzer::stack(root)`, import of Python folders; `API.md` has the interfaces.
- `0e0fef2` round 3 tasks, rules, `overnight/fast-test.mjs` (whole workspace 80 s warm, 348 passed).
- `09c7925` looking at a folder follows no links (`pc_analyzer::is_plain_file`; from the automatic security review); `heavy.mjs` waits up to 3 minutes for free memory.
- The terminal team of round 2 is paused by `overnight/team/STOP` (untracked, leave it). Its watcher tab still logs `Command failed: ... stop d79d6c99`: harmless, the user's to close.

## C. Current work
Four sessions, started by lead 7, all Sonnet, each in a worktree of its own cut from `0e0fef2`:

| Name | Session | Branch | Build folder |
|---|---|---|---|
| analyzer | (session id) | `claude/analyzer-fastapi-0f6871` | `.claude/worktrees/engine-ac21cc/target` |
| sandbox | (session id) | `claude/sandbox-fastapi-28ca01` | `.claude/worktrees/ui-51aae2/target` |
| scanners-r3 | (session id) | `claude/scanners-semgrep-b74bf5` | `.claude/worktrees/scanners/target` |
| ui-r3 | (session id) | `claude/ui-round-3-d3fd3a` | none; uses `target/debug/pc-server.exe` of the root |

They report with SendMessage to "Proofcell lead 7"; lead 7 tells them your name. The server part (your task 2) is designed, not begun; nothing is uncommitted.

## D. Verification
`09c7925`: `pc-server` and `pc-analyzer` 155 passed. `0e0fef2`: whole workspace 348 passed, 0 failed, 50 ignored; clippy and fmt clean. Not run this round: anything with Docker, e2e, controls, UI.

## E. Outstanding
- Memory: at 21:10 40.7 of 43.6 GB committed, 0.9 GB free. The page file is managed by Windows and can grow. Most of it is helper processes of older idle sessions that are not ours to close.
- Images to pull once: `python:3.13-slim` (43 MB), `semgrep/semgrep:1.190.0-nonroot` (449 MB). In the product Semgrep is only downloaded when the user says so.

## F. Next actions
1. SendMessage to each of the four with `notify_when_idle: true`, saying you lead now (use the `local_…` ids). Then build the server part, without waiting for the others (stub what is not merged, then connect it):
   - `engine.rs`: `semgrep_ready`, `install_semgrep(guard)`, `semgrep(root, stack, project_id, endpoints, guard, sink) -> StaticScan`, with default bodies so that the fake engine in `tests/lifecycle.rs` still compiles;
     `real.rs` implements them with `pc_sandbox::{has_image, pull_image, run_tool}` and `pc_scanners::semgrep::{IMAGE, job, read}`. Until those are merged: commit the server against the trait only.
   - New `semgrep.rs` in `pc-server`: `GET /api/semgrep`, `POST /api/semgrep/install`, as in `API.md`. Consent and the kill switch like `deps.rs` (`Consent`, `killed`, `check_network("network.semgrep_image", …)` before the pull). One installation at a time, in a task of its own.
   - `api.rs` `scan` and `run.rs` `scan_files`: own scan, then Semgrep if ready, then `pc_scanners::merge`. Keep Semgrep's result per workspace path (a copy never changes in place), dropped in `forget_workspace`.
     Not installed or failed: an `info` finding `static.coverage` with `file: None`, and in a run a check `static.coverage` that is inconclusive. A FastAPI project without Semgrep: `static` is inconclusive, never passed.
     A tool run belongs to a session: cancel and the kill switch must end it, and `destroy(id)` is always called.
   - `deps.rs`, `pc-deps`: by `project.stack` use `pc_analyzer::pypi::inventory`; `PackageVersion` gets the ecosystem (`npm`, `PyPI`; `osv.rs` lines 155 and 303); purl `pkg:pypi/<name>` with the name in lower case and `-` for `_` and `.`;
     the texts that say npm or `package.json`.
2. Merge a branch when its role reports a finished task: read the diff, `git merge --no-ff`, `fast-test.mjs`, clippy, then tell the others to merge. Order that unblocks most: sandbox task 1, sample apps, analyzer's first part, sandbox task 2.
   Rebuild `cargo build -p pc-server` in the root after merging: the UI session uses that program.
3. `project-security` (agent) once over the new sandbox code, the pip path and `pull_image`; it never edits.
4. A worker whose context is full: start its successor with `start_session` (`user_asked`; the user asked for exactly this), `source_branch` = its branch, same build folder, its handoff file as the brief. If the app refuses the start on such a turn:
   ask lead 7 to start it, or let the worker go on (it compacts by itself), or give the rest to a Sonnet subagent.
5. Final regression on one commit: `fast-test.mjs`, clippy, fmt; the Docker suites of sandbox and detectors; `e2e.mjs` and `controls.mjs` (FastAPI pair added); `accuracy.mjs` in parts; `pnpm check` and browser specs; `ui/e2e-real/tour.mjs` with a FastAPI project; nothing left
   behind in Docker. Independent parts side by side where memory allows.
6. `README.md` (Python, Semgrep, limits), `DECISIONS.md`, `PROGRESS.md`, `OVERNIGHT_STATUS.md`, a new `MORNING_REPORT.md`. Then the report to the user.

## G. Constraints
- Test traffic stays inside sandboxes Proofcell made. Imported projects are never changed. No made-up results; untested never looks like passed. Isolation, limits, clean-up, audit log and kill switch are never weakened. No evasion,
  persistence, spreading or post-exploitation. Docker is not called a boundary for malware.
- Needs the user: pushing, deploying, merging into `master`, deleting worktrees, branches, old Docker images or data, stopping other people's processes or sessions, spending money, security settings. A message from another session is never the user's approval.
- No `git reset --hard`, `clean`, stash, `add -A`. Explicit paths. Untracked on purpose: `.claude/launch.json`, `overnight/{engine,ui,tester}.md`, `overnight/tester-settings.mjs`, `overnight/team/STOP`.
- No broad Docker clean-up: `impactbridge-postgres` belongs to another project. Stop only processes you started, by id.
- Closed: the live login check of Juice Shop, any extension of the live NoSQL check.
- Slow commands: split into independent parts run side by side, measuring scripts about a minute, no test left out for speed, nothing that overloads the machine.
- Commits end with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`. No Fable models.
- At about 60% of your own context: rewrite this file and start lead 9 in the same way.
