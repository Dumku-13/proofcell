# Handoff: scanners

First session of this role in the new team; written by the lead on 2026-12-24.

## A. Project and role
Scanners: `crates/pc-scanners` (static analysis in `src/statics`, live checks in `src/dynamic`, `src/replay.rs`) and the sample apps
`fixtures/vuln-express`, `fixtures/fixed-express`, `fixtures/try-*` (each `try-*` has a README with what should be found). Worktree
`.claude/worktrees/scanners`, branch `claude/scanners-2`, made for you from `build/proofcell`.

## B. Completed
Earlier sessions built it: SQL, NoSQL, command, template, header and path injection, XSS, SSRF, open redirect, access checks, canaries,
validation, source taint analysis, secrets, configuration. Last important fix (`01eaa73`): no check passes unless a request got further than a
refused one. The tester's reports on all sample apps are in `overnight/tester.md` in the project root (long: search, do not read whole).

## C. Current work
None. The worktree is clean at `ab512a2`. No processes, and no `target` folder yet: the first build compiles everything.

## D. Verification
Fast tests of the crate pass on `ab512a2` (62 + 7 + 6). Live detector tests 12/12 on `2f23abe`; `e2e.mjs` (24 runs) on `aa7a4f6`: every
planted flaw found, none on the fixed app. Not run on a later commit: the live tests. One line of `dynamic/runner.rs` changed since.

## E. Outstanding
The scanners list in `OVERNIGHT_TASKS.md`. Known limits: an endpoint that refuses the ordinary request leaves most checks
inconclusive; on the samples' sign-in 18 of 22 are. A 500 that the sandbox causes can produce findings on inputs.

## F. Next actions
1. Read `establish` in `crates/pc-scanners/src/dynamic/request.rs` (line 681 on) and `inputs` in the same file, then do task 1 with values
   you can derive now (type and name of the input, `samples`). `Param.examples` comes from the lead soon; merge when told.
2. Prove it with a test in `tests/fake_app.rs` first, then live on `fixtures/try-redirect` and `fixtures/try-upload`.
3. Then task 2.

## G. Constraints
Own only the paths in A; `pc-core` and the server belong to the lead, the analyzer to the engine. To save disk and memory set
`CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=line-tables-only` for every cargo command, `-j3` at most, through `overnight/heavy.mjs`.
Closed, do not work on: the live login check of Juice Shop, and any extension of the live NoSQL check. No guessing of passwords anywhere.
Test traffic only to Proofcell's own sandboxes. Results are never made up. `scanners-78d664` is another session's protected worktree.
