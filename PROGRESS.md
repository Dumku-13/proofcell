# Progress

Branch `build/proofcell`. Lead session integrates; see `API.md` for contracts, `DECISIONS.md` for why.

## Done
- Contracts, shared types, guard, JS parsing crate (`pc-core`, `pc-js`).
- `pc-store`, `pc-server` as a library: API, run lifecycle, reports, import, kill switch. Tested with a fake engine.

## In progress (linked sessions, each on its own branch and worktree)
- `claude/engine-ac21cc`: `pc-analyzer`, `pc-sandbox`
- `claude/scanners-78d664`: `pc-scanners`, `fixtures/`
- `claude/ui-51aae2`: `ui/`

## Next
- When the engine and scanner crates are merged: add `pc-server/src/main.rs` and `real.rs` (adapter to
  the crates, exactly the interfaces in `API.md`), then run the whole flow on the fixtures.
- Browser QA, review cycles, security review, then extras (SBOM and CVE check, FastAPI), `MORNING_REPORT.md`.

## Broken or unverified
- Nothing runs end to end yet: there is no server binary until the engine crates are merged.
- `start.ps1` has not been run.
