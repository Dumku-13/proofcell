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

- Security review of server and sandbox (2026-12-23, code reading): 6 findings, all handed to the engine session.
- `start.ps1` verified from a clean clone: ready after 144 s.
- All 14 fixture endpoints complete in real sandboxes; nothing above info on the fixed twin.

## Open branches
None. The engine, scanners and UI sessions are done and merged into `build/proofcell`.

## Next
1. Try a real project, for example OWASP Juice Shop. Cloning it from GitHub needs the owner's permission.
2. FastAPI as a second stack.
3. Semgrep next to our own source analysis, named in the brief and left out so far.
4. Keep `MORNING_REPORT.md` current; every line in it must have been run.

After each change: `cargo build -p pc-server`, `node scripts/e2e.mjs`, `node scripts/controls.mjs`, and
`cargo test -p pc-sandbox --test docker -- --ignored --test-threads=4` when the sandbox changed.

## Rules that are easy to break
- A finding is only closed by proof: `crates/pc-core/src/verdict.rs`. Checks report what they examined in `CheckResult.covered`.
- Stop servers by process id, never by name: other sessions run their own.
