# Progress

Branch `build/proofcell`. The lead integrates; see `API.md` for contracts, `DECISIONS.md` for why.
Tonight's sessions, checks and incidents are in `OVERNIGHT_STATUS.md`, the queue is in `OVERNIGHT_TASKS.md`.

## Done
- Whole path: import, endpoints, dependency map, isolated Docker sandbox, live run, result, retest, reports, clean-up.
- Checks by request and by reading the source, a full source scan, dependency advisories, SBOM.
- Settings kept by Proofcell, placeholders for files that a build would create, stand-ins labelled as such.
- Tried on a real project, OWASP Juice Shop v20.5.0, inside the sandbox: four endpoints. Results and limits are in
  `OVERNIGHT_STATUS.md`.

## Open branches
- `claude/ui-51aae2`: redesign of the whole UI, in review.
- `claude/engine-ac21cc`: reused installs, then the rest of the engine queue.
- `claude/tester`: sample apps; merged up to `0e68646`.

## Next
1. Merge the redesign after its checks pass, then run every suite once more on the merged branch.
2. The engine queue: lockfiles, start-up errors, file uploads as inputs.
3. FastAPI as a second stack.
4. Semgrep next to our own source analysis, named in the brief and left out so far.

After each change: `cargo build -p pc-server`, `node scripts/e2e.mjs`, `node scripts/controls.mjs`, and
`cargo test -p pc-sandbox --test docker -- --ignored --test-threads=4` when the sandbox changed.

## Rules that are easy to break
- A finding is only closed by proof: `crates/pc-core/src/verdict.rs`. Checks report what they examined in `CheckResult.covered`.
- Stop servers by process id, never by name: other sessions run their own.
