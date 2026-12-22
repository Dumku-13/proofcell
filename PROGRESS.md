# Progress

Branch `build/proofcell`. Lead session integrates; see `API.md` for contracts, `DECISIONS.md` for why.

**Stopped on 2026-12-22 about 23:36 because the usage limit was reached.** To continue: read this file,
check the three `claude/*` branches for newer commits, then go on with "Next".

## Done
- `pc-core`, `pc-js`, `pc-store`, `pc-server` (API with session token, run lifecycle, reports, import, kill switch), `pc-analyzer`.
- `pc-scanners` first slice: SQL injection, authorization matrix, white-box taint scan.
- `pc-sandbox` merged from a WIP commit and connected (`crates/pc-server/src/real.rs` is the full adapter).
- UI core merged; checked in a browser against the real server before the sandbox was merged.
- `node scripts/e2e.mjs "GET /users/search"`: full sandboxed run on both fixtures.

## Open branches (linked sessions, may have uncommitted work in `.claude/worktrees/`)
- `claude/engine-ac21cc`: verifying `pc-sandbox` with Docker tests, database services
- `claude/scanners-78d664`: other detectors, fixture routes, `reproduces()` (still a stub), Semgrep, and five
  review fixes including the change to `run_static -> StaticScan` (server must adapt: `inconclusive` when files were skipped)
- `claude/ui-51aae2`: result, findings, history and audit screens are committed there (7004d20, 843eb66) but NOT merged; seven visual fixes requested

## Next
1. `cleanup_orphans` removes everything labelled `proofcell=1`, so starting one server kills the sandboxes of any
   other instance, including the engine's Docker tests. Label sandboxes with the instance (data folder) and sweep only those.
2. Merge the UI and scanner branches, run `node scripts/e2e.mjs` on all endpoints, then browser QA with live runs.
3. Review and security review cycles, `start.ps1` from a clean start, extras, `MORNING_REPORT.md`.

## Broken or unverified
- Only one endpoint per fixture has had a full run. Canary, injection other than SQL and other suites are mostly missing.
- The isolation tests of `pc-sandbox` were not verified by the lead. `start.ps1` has not been run.
