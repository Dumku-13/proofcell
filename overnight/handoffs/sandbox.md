# Handoff: sandbox (round 3)

Written 2026-12-25 by the first sandbox session of round 3, because its context was full (75%). On the branch and not in
the main checkout: the worktree guard refuses writes there.

## A. Project and role
Sandbox: `crates/pc-sandbox`, the security boundary of the product. Worktree `.claude/worktrees/sandbox-fastapi-28ca01`,
branch `claude/sandbox-fastapi-28ca01`. Rules: `overnight/roles/round-3.md`; tasks: "Sandbox" in `OVERNIGHT_TASKS.md`;
contracts: `API.md` ("Rust interfaces between crates", "Sandbox design", "Stacks"). Lead: "Proofcell lead 7",
(session id).

## B. Completed
`71e3f39`, merged with `build/proofcell` at `4fb08ad`; this file is the commit after it. Reported to the lead.
- Task 1: `run_tool`, `has_image`, `pull_image` (`src/tool.rs`; `split_reference`, `pull`, `NO_NETWORK` in `docker.rs`).
  Tests in `tests/docker/tool.rs`, a module of `tests/docker.rs`; put the FastAPI tests next to it the same way.
- Fix: database containers never stopped after their lifetime (`services.rs`, `LIMITED`).
- `destroy(id)` marks a running tool run, so that it ends as an error and not as exit code 137.

## C. Current work
Nothing half done. Uncommitted: nothing. Running: nothing. Tasks 2 (FastAPI) and 3 (`.json` stand-in Docker test) are not
started.

## D. Verification
- `71e3f39`: 10 tool Docker tests passed; `postgres_and_redis_stop_by_themselves_too`, `mysql_and_mongo_...`,
  `containers_stop_...`, `mysql_and_redis_are_started`, both mongo tests and `typescript_app_on_postgres_end_to_end`
  passed (before the last change, which touched only `tool.rs` and `destroy`); 22 lib tests, clippy and fmt passed;
  nothing left behind (the 5 new unnamed images are steps of the cache image `proofcell-deps:bf4b9636917908658dea`).
- `4fb08ad`: lib tests, clippy (`-p pc-sandbox`) and fmt passed. Docker tests not run.
- NOT RUN: the whole Docker suite of the sandbox, the workspace tests, e2e, controls, accuracy, the real Semgrep image.
- One control check ("control has internet", 1.1.1.1) timed out once under load and passed on the next runs.

## E. Outstanding
Task 2, Task 3, then the whole Node suites unchanged, then one `project-security` pass over `0e0fef2..HEAD --
crates/pc-sandbox` (not done). Task 3: extend `an_app_that_was_never_built_starts_with_placeholders` in `tests/docker.rs`.

## F. Next actions
1. `git merge build/proofcell`, then start Task 2 by reading `image.rs::context` (line ~480).

Looked at for Task 2, not tried:
- `lib.rs::launch`: default port 8000; command `python -m uvicorn <asgi> --host 0.0.0.0 --port <port>` (no preload needed);
  `user: "node"` and `uid=1000` of the `/app` and `/run/secrets` tmpfs need a Python counterpart (numeric 1000:1000);
  set `PYTHONDONTWRITEBYTECODE=1`, `PYTHONUNBUFFERED=1`. The gateway stays on the Node image.
- `image.rs`: `from_node` and `app_steps` (`USER node`) need Python variants; `evict` subtracts the size of `NODE_IMAGE`
  from every packages image, which needs to be per base.
- `missing_files` knows Node's words only; add Python's `FileNotFoundError: [Errno 2] No such file or directory: '...'`.
  `blocked_script` does not apply.
- `docker::ensure_image` now takes a digest (`python:3.13-slim@sha256:...`). No Python image is on this machine yet.
- `pc_analyzer::pypi` was not there at `4fb08ad`; `pc_analyzer::stack` is. Write the `BuildPlan` by hand in the tests.
- pip: parse requirement lines and write your own; `--only-binary :all:`, the pypi.org index only, no config of the project.

## G. Constraints
Own only `crates/pc-sandbox`. Isolation, limits, clean-up, audit and kill switch are never weakened (no `CAP_KILL` for the
databases). The four `proofcell-*` networks of 2026-12-23 and other projects' containers stay.
`export CARGO_TARGET_DIR="C:/Projects/cybersec project/.claude/worktrees/ui-51aae2/target"`. Cargo and Docker suites
through `overnight/heavy.mjs`, `-j3`. Leak check: ids of containers, networks and `docker images -a` before and after
(script `state.sh <file>` in the shared notes folder), or `.proofcell/preserved/engine-20261224/leakcheck.mjs`.
No Python on this machine.
