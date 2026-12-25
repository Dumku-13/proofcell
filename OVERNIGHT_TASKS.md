# Tasks

The lead edits this file. Rules: `overnight/roles/round-3.md`. Finished rounds: `OVERNIGHT_STATUS.md`, `MORNING_REPORT.md`, Git.

**Goal of round 3 (from 2026-12-25 21:00):** what `BUILD_BRIEF.md` names and is still missing, FastAPI as a second stack and Semgrep, plus the known gaps and a better UI;
then every suite on one commit. Contracts first: `API.md`, sections "Rust interfaces" and "Stacks".

## Analyzer

1. [ ] **FastAPI projects are read.** New module `crates/pc-analyzer/src/python/`, parser `tree-sitter-python`. `Workspace::open`, `endpoints`, `trace`, `plan` and
   `load_config` dispatch on `stack(root)`; Express behaves exactly as before.
   - Endpoints: `@app.get(...)` and the other methods, `api_route`, `add_api_route`, `APIRouter(prefix, dependencies)`, `include_router(prefix, dependencies)`, nested routers,
     across files (absolute and relative imports, `__init__.py`, `src/` layouts). Paths in Express form. `handler_file` and lines.
   - Inputs from the signature: path, query (also `Query`, `Annotated`), `Body`, Pydantic models with nested fields (dotted) and inheritance, `Form`, `File`/`UploadFile`,
     `Header` (underscores become dashes), `Cookie`, and what `Request` is asked for by name. Not dependencies or `BackgroundTasks`. `examples` from `Literal`, `Enum`, defaults, `ge`/`le`,
     `examples=`; the rule about closed endpoints in `DECISIONS.md` holds: never the value that opens a door.
   - `middlewares`: names of `Depends(...)`, as `API.md` says.
   - Map: files by import, packages (import name to PyPI name, e.g. `jwt` is `PyJWT`), environment (`os.environ`, `os.getenv`, `BaseSettings` fields), databases
     (SQLAlchemy, psycopg, asyncpg, pymysql, motor/pymongo, redis; SQLite is a file). Never says a file is unused unless that is certain.
   - Plan: `entry`, `asgi`, files (package `__init__.py` files, templates, data files that are read), packages, made-up environment values that validate, services.
2. [ ] **Python packages.** `pypi::inventory`: `uv.lock`, `poetry.lock`, `Pipfile.lock`, `requirements*.txt` with `==` (also `-r`). What is not from pypi.org, or is a path, URL or Git
   source, is named as left out. Without exact versions: `unlisted`, not a guess.
3. [ ] Known limits of round 2, only if small: `overnight/handoffs/engine.md`, section E.

## Sandbox

1. [x] **`run_tool`, `has_image`, `pull_image`** as in `API.md`. Isolation proven by Docker tests like those of the app container: no network, no mounts, not root, no capabilities, limits,
   gone afterwards, also after a time-out, a kill and a dropped future; `destroy(id)` and `cleanup_orphans` find it.
2. [ ] **FastAPI apps run.** Image from a pinned `python:3.13-slim`; packages in an image of their own with the same cache, limits and eviction as npm's; `pip` with wheels only, from pypi.org only,
   no code of a package during the install. The project's versions if it pins them. `uvicorn` is added when the project does not list it, and that is said. Same hardening, canaries, callback listener,
   missing-file log, start-up reasons and restarts as for Node. `/app` in memory, no `.pyc` writing.
3. [ ] The `.json` stand-in and the missing-file log line in a Docker test (never seen outside unit tests): extend `an_app_that_was_never_built_starts_with_placeholders`.

## Scanners

1. [x] **Semgrep.** `pc_scanners::semgrep` and `merge` as in `API.md`. Our own rules only, for JavaScript/TypeScript and for Python (FastAPI sources: handler parameters, model fields, `Request`):
   SQL, command, path, SSRF, redirect, template, `eval`, unsafe deserialization, secrets in code, weak JWT, debug and CORS settings. Fixed fixture stays quiet. Offline (`--metrics off`, no registry).
   A file Semgrep could not parse or that timed out is in `skipped`.
2. [x] **Sample apps `vuln-fastapi` and `fixed-fastapi`**: same routes and flaws as the Express pair where Python has them, with `proofcell.json`, pinned `requirements.txt` whose packages have wheels.
3. [ ] **Live checks on FastAPI**, once analyzer and sandbox are merged: 422 is a refusal, Python tracebacks and database errors as evidence, Jinja2 templates, `subprocess`, `pickle`/`yaml` only if a live proof is harmless.
   Both apps in `accuracy.json`; Docker tests like those of the Express pair.
4. [ ] Known gaps: `jwt.decode` without `verify` (`try-jwt`), and a 500 the sandbox itself causes must not give findings on inputs.

## UI

1. [x] **Second stack and Semgrep**: `Project.stack` where it helps (import screen, project head, wording that says "Express" or "npm" everywhere), `Finding.tool`, a place to install Semgrep that
   says what is downloaded and what is not sent (`GET /api/semgrep`, `POST /api/semgrep/install`, poll while `installing`). Mock server and tests too.
2. [ ] **Go through every screen as a first-time user** at 1440, 1024 and 375 px, with the mock server and the real one, and mend what is unclear, slow, cramped or ugly. Keep the design idea
   (`overnight/roles/ui.md`). Known: a match in a cut-off inputs column shows only in the tooltip; "ResizeObserver loop" notices; the "Filter endpoints" switcher was never looked at.
3. [ ] **First run**: from an empty start to a first result without reading the README. A sample project one click away, what each step does, how long it takes.
4. [ ] Accessibility and speed: axe clean on every screen, keyboard through the whole flow, no long task over 200 ms with Juice Shop's 119 endpoints.

## Lead

1. [x] Contracts, stack detection, storage.
2. [ ] Server: Semgrep state and installation, its run in scans and sessions, caching per copy; import, advisories and SBOM for PyPI.
3. [ ] Merge, targeted security review (new Docker paths, pip, rules), final regression on one commit, documents, report.

## Done means

On one commit, with evidence: both sample pairs give every planted flaw and nothing false; e2e, controls, sandbox suites, live detectors, accuracy, UI checks and browser tests passed; the tour of the
real program with a FastAPI project; nothing left behind in Docker; limits documented.
