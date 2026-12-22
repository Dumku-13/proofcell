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

## Open branches (linked sessions)
- `claude/engine-ac21cc`: security fixes first (git dependencies can run code at build time, bridge gateway address,
  read-only service containers, cancel during a build, image clean-up), then more app shapes
- `claude/scanners-78d664`: remaining dynamic detectors, `reproduces()`, route attribution, neutral check titles, Semgrep
- `claude/ui-51aae2`: second visual pass, accessibility, Playwright tests

## Next
1. Merge as they commit; run `node scripts/e2e.mjs` after each merge.
2. When the engine adds `remove_images(instance, project)` and `SandboxSpec.project`: call it from delete and sync in `api.rs`.
3. Code review of the whole change, second security review, extras (SBOM and CVE check, FastAPI).
4. Keep `MORNING_REPORT.md` current after every merge; every line in it must have been run.

## Broken or unverified
- OPEN SECURITY ISSUE: a hostile project with a git dependency may run code during the image build, which has network access.
- `GET /debug` of the vulnerable fixture leaks its environment and nothing reports it yet (canary suite missing).
- `POST /tools/ping` is wrongly also reported as SQL injection.
- Replay cannot judge yet (`reproduces()` is a stub that says "unknown").
