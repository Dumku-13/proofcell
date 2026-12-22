# Progress

Branch `build/proofcell`. Lead session integrates; see `API.md` for contracts, `DECISIONS.md` for why.

## Done
- `pc-core`, `pc-js`, `pc-store`, `pc-server` (API with session token, run lifecycle, reports, import, kill switch), `pc-analyzer`.
- `pc-scanners` first slice: SQL injection, authorization matrix, white-box taint scan.
- `pc-sandbox` merged from a WIP commit and connected (`crates/pc-server/src/real.rs` is the full adapter).
- UI core merged; checked in a browser against the real server before the sandbox was merged.
- `node scripts/e2e.mjs "GET /users/search"`: full sandboxed run on both fixtures.

- UI result, findings, history and audit screens merged. Main flow checked in a browser on the real server:
  import, pick `GET /orders/:id`, live sandboxed run, finished with the cross-user access finding.

## Open branches (linked sessions, resumed 01:54 on 2026-12-23)
- `claude/engine-ac21cc`: three failing Docker tests, robustness against crashing apps, more app shapes
- `claude/scanners-78d664`: review fixes (`StaticScan`), remaining detectors, `reproduces()`, fixture routes, Semgrep
- `claude/ui-51aae2`: visual fixes, live run and result screens on real data, accessibility

## Next
1. Merge the branches as they commit; run `node scripts/e2e.mjs` on all endpoints after each merge.
2. Browser QA of the result page, comparison, replay, kill switch, phone width.
3. Review and security review cycles (commit `d98f59f` has had no automated security review),
   `start.ps1` from a clean start, extras, `MORNING_REPORT.md`.

## Broken or unverified
- Only one endpoint per fixture has had a full run. Canary, injection other than SQL and other suites are mostly missing.
- `pc-sandbox` Docker tests: 7 of 10 pass, including no route to internet, LAN or host (compared with an ordinary
  container). Open: MySQL login, state after a crash on start, a too strict env check in the hardening test. `start.ps1` has not been run.
