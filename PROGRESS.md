# Progress

Branch `build/proofcell`. The lead integrates; see `API.md` for contracts, `DECISIONS.md` for why.
Tonight's sessions, checks and incidents are in `OVERNIGHT_STATUS.md`, the queue is in `OVERNIGHT_TASKS.md`.

## Done
- Whole path: import, endpoints, dependency map, isolated Docker sandbox, live run, result, retest, reports, clean-up.
- Checks by request and by reading the source, a full source scan, dependency advisories, SBOM.
- Settings kept by Proofcell, placeholders for files that a build would create, stand-ins labelled as such.
- Tried on a real project, OWASP Juice Shop v20.5.0, inside the sandbox: four endpoints. Results and limits are in
  `OVERNIGHT_STATUS.md`.

- The UI is redesigned as a whole and merged: shell, dependency map for large apps, live run, results, settings.
- Large projects are read once, in parallel. pnpm lockfiles, uploads as inputs, start-up errors that say what to do.
- No check passes unless a request got through; findings name the input and the endpoint they belong to.

- Example values of inputs from the source, a request that works given in a form, a small set of other values when the ordinary
  request is refused.
- Files that only a build makes are named, on the map and in the run's log.
- Replay for redirects, injected headers and computed templates. Removed images leave no build steps behind.
- `node fixtures/accuracy.mjs`: findings on the sample apps against what they should show.

- FastAPI is a second stack through the whole path: endpoints and inputs from the source, map, PyPI packages and advisories, sandbox under
  uvicorn, live checks, retest, report. Samples: `vuln-fastapi`, `fixed-fastapi`.
- Semgrep as a second source scanner, offline, with rules of our own, installed on a click. Its findings are merged with ours.
- First run: sample projects one click away, each step explained.

## Open branches
None: every worker branch is merged. The user takes up further work on the UI later.

## Next
Known gaps, none of them started:
1. The sandbox installs exact Python versions only from `requirements*.txt`; `uv.lock`, `poetry.lock` and `Pipfile.lock` are read for the
   inventory only. Needs a way out for versions that have no wheel for Python 3.13.
2. FastAPI with MySQL, MongoDB or Redis was never tried in the sandbox.
3. A live proof for unsafe `pickle` and `yaml` loading: today the source scan finds them, for Python only with Semgrep.
4. An overall time limit for reading a project, and a word in the result when more than 200 inputs are cut.

After each change: `cargo build -p pc-server`, `node scripts/e2e.mjs`, `node scripts/controls.mjs`, and
`cargo test -p pc-sandbox --test docker -- --ignored --test-threads=4` and `cargo test -p pc-sandbox --lib -- --ignored` when the sandbox changed.

## Rules that are easy to break
- A finding is only closed by proof: `crates/pc-core/src/verdict.rs`. Checks report what they examined in `CheckResult.covered`.
- Stop servers by process id, never by name: other sessions run their own.
