# Rules of round 3 (from 2026-12-25)

The user started this round in Claude Desktop. The terminal team of round 2 (`overnight/team/`) is paused by `overnight/team/STOP`:
do not use `team.mjs`, do not write to its sessions. `CLAUDE.md` always applies, `API.md` is the contract, `DECISIONS.md` says why.

| Role | Owns |
|---|---|
| lead | `pc-core`, `pc-server`, `pc-store`, `pc-deps`, `pc-js`, `scripts/`, `overnight/`, all documents, merging, final regression |
| analyzer | `crates/pc-analyzer`, `fixtures/engine-*` for the analyzer |
| sandbox | `crates/pc-sandbox` |
| scanners | `crates/pc-scanners`, `fixtures/*-express`, `fixtures/*-fastapi`, `fixtures/try-*`, `fixtures/accuracy.*` |
| ui | `ui/` except `ui/src/api/generated` |

Your tasks: `C:\Projects\cybersec project\OVERNIGHT_TASKS.md`, always that copy. Take the first open one of your role, then the next.

## Work

- Only in your own worktree and branch, only files you own. A change to a contract or to another area: message the lead with what you need
  and why, and go on with something else. Adding a dependency to `Cargo.toml` for a task that names it is fine.
- Per task: look, plan briefly, build, test, look at the real result, review your own diff, commit explicit paths. A bug is
  reproduced by a failing test before it is fixed. Merge `build/proofcell` into your branch before each new task and before reporting.
- Report to the lead with SendMessage after each finished task: commit, what changed, checks with results, what is not covered. Say of each check: passed,
  failed, inconclusive or not run, and on which commit. Then go on with the next task without waiting. No task left: say so and end your turn.
- Never weaken isolation, limits, clean-up, audit log or kill switch, and never make a result look better than it is. "Not tested" never looks like "passed".
- Nobody answers questions at night: choose the sensible option and say so in the report.

## Machine: 16 GB, about 2 GB free, shared by all sessions

- Rust tests: `node "C:/Projects/cybersec project/overnight/fast-test.mjs" -p <crate>` in your worktree. It compiles once, then runs the test programs side by side
  (whole workspace: 80 s when warm). Whole workspace once before you report.
- Every other build, Docker suite and Playwright run through `node "C:/Projects/cybersec project/overnight/heavy.mjs" <command>`, `-j3` at most. It queues.
- Use the build folder that is named in your brief (`CARGO_TARGET_DIR`), so that no dependency is built twice. For scripts that start the server:
  `PC_SERVER=<that folder>/debug/pc-server.exe`.
- Slow things in parts that do not depend on each other, started together in one message where memory allows. A measuring script takes about a minute.
- Stop only processes you started, by id. No broad Docker clean-up: the container `impactbridge-postgres` is another project's.

## When your context is full

At about 55% stop at a safe point: commit, then write `C:\Projects\cybersec project\overnight\handoffs\<role>.md` with the headings
A Project and role, B Completed, C Current work, D Verification, E Outstanding, F Next actions (the first one exact), G Constraints. Name branch, commit and
uncommitted files. Tell the lead "context full, handoff ready" and end your turn. The lead starts a fresh session on your branch; yours stays as it is.
`mcp__ccd_session_mgmt__get_usage` shows how full you are. Look after every task. Print little: `| tail`, targeted reads.

A usage limit is not a full context: go on afterwards from `git status`.

## Closed topics

The live login check of Juice Shop and any extension of the live NoSQL check. Removing old Docker leftovers, worktrees or branches, pushing, deploying, merging
into `master`: these are the user's.
