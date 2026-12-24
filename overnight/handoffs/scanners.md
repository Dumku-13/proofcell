# Handoff: scanners

Written by scanners 1 (206140bd), taken over by scanners 2, 2026-12-24 19:05.

## A. Project and role
Scanners: `crates/pc-scanners` (static analysis in `src/statics`, live checks in `src/dynamic`, `src/replay.rs`), the sample
apps `fixtures/vuln-express`, `fixtures/fixed-express`, `fixtures/try-*` (each `try-*` has a README with what should be
found) and `fixtures/accuracy.{mjs,json}`. Worktree `.claude/worktrees/scanners`, branch `claude/scanners-2`.

## B. Completed
- Earlier: all detectors, static analysis, replay, sample apps, other values for a refused request (task 1, merged).
- f241320 replay: a 5xx may confirm, never clear. c1f5751 accuracy script + expectations. 6ca9e66 secret attribution.
- Task 2 done (scanners 1): e98f1b1 access checks no longer pass a route that answers no/forged credentials with the same
  redirect as the ordinary request (was a false "passed"); cce1413 + c8bad5a sample apps declare public routes (safe
  login uses pin 4242); 306f46e + 67a26d4 + 74e4d44 accuracy expectations and judging corrected.

## C. Current work
Done for lead 6: access.probe is inconclusive on a 5xx (e571333), a 429 and no reply (291f5f8). Reported to the lead; nothing
open. Worktree HEAD 291f5f8, clean, no process, container or build of mine. No Docker runs: the lead does them.

## D. Verification
- 291f5f8: 429 and no-reply tests failed before the fix, pass after; fmt, clippy -p pc-scanners clean, fast tests 71 + 17 + 6
  passed. 12 Docker tests, e2e, controls, accuracy not run on e571333 or 291f5f8.
- e571333: new assertion failed before the fix, passes after; fmt, clippy -p pc-scanners clean, fast tests 71 + 15 + 6 passed. Docker not run.
- 306f46e: Docker detector tests 12/12. Accuracy twins (306f46e) and try-* (c8bad5a, same code), 64 endpoints: 55 right,
  7 open (all with a note in accuracy.json), 0 missed, 3 source only, 2 reported false (both true by source, expectations
  fixed in 67a26d4, not re-run); replays 30 confirmed, 7 not judged, 0 said gone; 0 left behind.
- e98f1b1: 2 new fake_app tests failed before the fix; fmt, clippy -p pc-scanners clean, fast tests 71 + 15 + 6 passed.
- 67a26d4: `accuracy.mjs --self-check` ok. Not run: `cargo test --workspace`, e2e.mjs, controls.mjs.
- Results in `.proofcell/accuracy/*.{log,json}` of the worktree.

## E. Outstanding
- Images: 32 of the 2851 `proofcell=1` ids that existed before the accuracy runs are gone (10 deps, 20 untagged, 2 test),
  list in `%USERPROFILE%\.claude\jobs\206140bd\tmp\images-before.txt`. Likely the sandbox's eviction/rebuild
  (KEEP_IMAGES=5, pc-sandbox image.rs:57, engine's), NOT verified. Told lead 6.
- Task 3 (replays): the 7 not judged have no rule by design (canary, ssrf.callback, nosqli.operator, path.traversal that
  still answers); none said gone.
- Not mended: a 500 caused by the sandbox may give findings on inputs; try-jwt `jwt.decode` without verify is not flagged
  by `static.jwt-not-verified`; fixed-express login `String()` of `{"name":{"toString":1}}` throws (no check sends it).

## F. Next actions
1. Do nothing until a lead asks. Then: check `git log` against C, and only mend a wrong finding the lead names, with a
   fast test in `crates/pc-scanners/tests/fake_app.rs`; leave Docker runs to the lead.

## G. Constraints
Own only the paths in A; `pc-core`, server, docs and `scripts/` belong to the lead, the analyzer and sandbox to the engine.
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=line-tables-only`, `-j3` at most, through `overnight/heavy.mjs`.
Closed: the live login check of Juice Shop, and any extension of the live NoSQL check. No guessing of passwords. Test
traffic only to Proofcell's own sandboxes. Results are never made up. `scanners-78d664` is another session's worktree.
`pc-server --port 7878` from the project root is not ours. Weekly usage was 91% at 17:45: at 95% nothing new.

---
Take over with: `node "C:/Projects/cybersec project/overnight/team/team.mjs" ack scanners --code 8411d0 --next "<your first action, in your own words>"`
