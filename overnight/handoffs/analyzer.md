# Handoff: analyzer, round 3 (2026-12-25)

## A. Project and role
Proofcell, analyzer role. Owns `crates/pc-analyzer`, `fixtures/engine-*`. Branch `claude/analyzer-fastapi-0f6871`, its worktree
`.claude/worktrees/analyzer-fastapi-0f6871`. Cargo: `CARGO_TARGET_DIR=".../.claude/worktrees/engine-ac21cc/target"`.

## B. Completed
- `fb83a51`: FastAPI projects are read (`src/python/`): endpoints, inputs, map, plan, settings classes; `pypi::inventory`
  (task 2). `build/proofcell` merged after it.
- The commit after the merge: four findings of an automated security review fixed (stack overflow on deeply nested
  source, names taken from pypi.org although another index is set up, Poetry list dependencies), with tests; three
  fixtures `fixtures/engine-fastapi-{routers,src,db}`.

## C. Current work
Verifying the fixes of the security review.

## D. Verification
- On `fb83a51`: analyzer tests 129 passed; clippy for pc-analyzer and pc-server clean; fmt applied.
- The three new tests failed before the fixes (stack overflow among them).
- After the fixes: tests NOT RUN to the end, clippy NOT RUN. Whole-workspace tests NOT RUN at all.
- Fixtures: NOT TESTED, not compared with `app.openapi()`, not built in a sandbox.
- By hand: `fixtures/vuln-fastapi` gives 12 endpoints and a plausible plan and map for `GET /orders/:id`.

## E. Outstanding
- Fixture tests; comparison with FastAPI's own list in `python:3.13-slim`.
- Contract: form fields are `Body`, scanners send JSON and get 422. Sandbox: `app_env` overwrites the database URL
  with `postgres://`, which SQLAlchemy rejects. Both in the shared notes folder,
  `analyzer-for-sandbox-and-scanners.md`.
- Whether the import drops a project's `pip.conf` (it may hold a password): lead's code, not checked.
- Task 3 (round 2 limits): not started.

## F. Next actions
1. `node "C:/Projects/cybersec project/overnight/fast-test.mjs" -p pc-analyzer`
2. clippy, then the workspace tests once; tests for the three fixtures.

## G. Constraints
As in `CLAUDE.md` and `overnight/roles/round-3.md`. No push; the lead merges.
