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

## Update: lead 8's review of fb83a51 (12 findings, NONE worked on since)
`build/proofcell` is merged (`3f18d63`; `pc_analyzer::is_plain_file` not used by the Python reader yet). Do these before anything else,
each with a failing test first; commit 1-4 and report to "Proofcell lead 8" so it can merge.
1. packages.rs: with another index declared, install only what a lockfile shows to be from pypi.org; essentials may stay if justified.
   (`dbcde8d` still lets the well-known names through: check that this is justified.)
2. modules.rs bases(): no folder with `__init__.py` as base of an absolute import (`app/core/redis.py` + `import redis`).
3. values.rs mentions(): closed endpoint, `PRIVILEGED = Role.admin` or `is_admin(role)` in a helper must not yield `admin`: search all
   project source outside the declaring Enum/Literal, or tell only the shape.
4. Unbounded recursion: interp.rs assign() (`a=a=a=..1`), collect_functions (`x=[x,x]` 40 times). string_value, last_name and blocks
   are fixed in `dbcde8d`; look for others.
5. calls.rs: `FastAPI(middleware=[..])`, unknown handler decorators, unreadable `dependencies=` must count as closed.
6. calls.rs: an unreadable router prefix must not become "" silently.
7. Routes in classes and everything after MAX_STEPS vanish without a word.
9. pypi/locks.rs: `index = "pypi"` / `source = "pypi"` is pypi.org.
10. pypi.rs: also read the lists in folders above the entry file.
Small: 8. a folder without `__init__.py` (`alembic/`) must not hide the installed package. 11. `from x import a as b` loses `b`
(at least uncertain). 12. `google.generativeai` maps to google-cloud-storage; sqlalchemy missing when only sqlmodel is declared.
Also: over 4,000 files or 1 MiB is only logged; show it as a map node with a note, or ask lead for a field.
Lead also asked: skip task 3, end the turn when tasks 1 and 2 are done. No `zz_dump` test is committed.

## Update 2026-12-26: the list above is closed
The review findings are fixed and merged (`217dc7b`, by the lead's subagent in this worktree). After that, on `285b415`: exact tests for
`fixtures/engine-fastapi-*` (`src/python/fixture_tests.rs`) and a `requirements.txt` for `engine-fastapi-db`, so that it is the
PostgreSQL fixture it was meant to be. pc-analyzer 160 passed, clippy clean. Not done: comparison with `app.openapi()` (optional),
task 3. Nothing else is open for this role.
