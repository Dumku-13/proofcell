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

## Open branches
None: every worker branch is merged. The user takes up further work on the UI later.

## Next
1. FastAPI as a second stack.
2. Semgrep next to our own source analysis, named in the brief and left out so far.

After each change: `cargo build -p pc-server`, `node scripts/e2e.mjs`, `node scripts/controls.mjs`, and
`cargo test -p pc-sandbox --test docker -- --ignored --test-threads=4` when the sandbox changed.

## Rules that are easy to break
- A finding is only closed by proof: `crates/pc-core/src/verdict.rs`. Checks report what they examined in `CheckResult.covered`.
- Stop servers by process id, never by name: other sessions run their own.
