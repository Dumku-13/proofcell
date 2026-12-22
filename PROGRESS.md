# Progress

Branch `build/proofcell`. Lead session integrates; see `API.md` for contracts, `DECISIONS.md` for why.

## Done
- Contracts, shared types, guard, JS parsing crate (`pc-core`, `pc-js`).
- `pc-store`, `pc-server`: API with session token, run lifecycle, reports, import, kill switch.
- `pc-analyzer` merged. `pc-scanners` first slice merged: white-box scan is exact on both fixtures through the API;
  dynamic SQL injection and authorization matrix pass their own Docker tests.
- `scripts/e2e.mjs`: full run over both fixtures (needs the sandbox).

## In progress (linked sessions, each on its own branch and worktree)
- `claude/engine-ac21cc`: `pc-sandbox`
- `claude/scanners-78d664`: remaining detectors, fixture routes, Semgrep
- `claude/ui-51aae2`: `ui/` (its mock server uses port 7879)

## Next
- When `pc-sandbox` lands: merge, replace the four refusing sandbox methods in `crates/pc-server/src/real.rs`
  with calls to `pc_sandbox` (`docker_version`, `Sandbox::start`, `destroy`, `cleanup_orphans`), run `node scripts/e2e.mjs`.
- Browser QA, review cycles, security review, then extras (SBOM and CVE check, FastAPI), `MORNING_REPORT.md`.

## Broken or unverified
- No sandboxed run through the server yet. `start.ps1` has not been run.
