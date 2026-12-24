# Handoff: engine

Kept by engine 2 (session 4accae47, since 2026-12-24 18:22). Reports go to whoever `team.mjs status` shows as lead (now lead 5).

## A. Project and role
Engine: `crates/pc-analyzer` (endpoints, inputs, dependency map), `crates/pc-js` (parsing), `crates/pc-sandbox` (images, containers,
clean-up), `fixtures/engine-*`. Worktree `.claude/worktrees/engine-ac21cc`, branch `claude/engine-ac21cc`. The sandbox is the security
boundary of the product. A real app to read and analyze: `C:\Projects\cybersec project\.proofcell\targets\juice-shop`; run it only
through Proofcell, never change it.

## B. Completed
Merged by the lead: everything, up to `c996ef3`; the release candidate is `d7be87b` on `build/proofcell`. The last three commits:
- `4c62b84` task 3 (2): the running app's missing files are logged once per file, at most 10, as "system" (`Lines::finish` in watch.rs).
- `53f8f36` task 3 (3): a `.json` stand-in is `{}`; `pc_analyzer::placeholder(path) -> (content, text)` replaces `PLACEHOLDER`.
- `c996ef3`: "Invalid token" and the like close an endpoint (`denies` in guards.rs), the one form the lead's own 16 found open.
The rule in short: an endpoint is closed when code of its chain answers 401/403 or in such words, or is not read (`Chain::read` in chain.rs,
`Scan::loses_request` in params.rs, `Interp::is_unread`). Then `Basis` (examples.rs) decides: `Free` stays, `Condition` goes, `Allowed(place)` stays
unless `Chain::mentions` finds the value outside its place. Places come from `refusal`, `outcome` and `record` in guards.rs.

## C. Current work
Worktree at `c996ef3`. Uncommitted: nothing. Running: nothing. The engine's list is done. Lead 5 asked to start nothing new and needs no successor;
he writes only if the final regression shows a fault in the sandbox or the analyzer.

## D. Verification
- `c996ef3`: `cargo test --workspace` 342 passed, 0 failed, 50 ignored (Docker). Clippy on the workspace and fmt clean.
- Maps, 21 fixtures and Juice Shop, 200 endpoints: `c134e73` against `f99f3b1` only `examples` differ: 41 kept, 2 lost (Juice Shop, `paymentId` [wallet] of
  the checkout, `paymentMode` [wallet, card] of deluxe-membership). `f99f3b1` against `c996ef3`: all the same but for the text of a .json stand-in, evened out in the
  comparison; 0 examples lost.
- Mutation: with `Chain::mentions` always false, two tests of `examples_tests.rs` fail.
- Listing Juice Shop, debug build, one run each: 10.7 to 14.3 s (12.4 s and 11.4 s at `c134e73` and `5b3cc75`, one after the other).
- `42dbb25` (older sandbox code): Docker parts image 11/11, suite1 14/14, suite2 13/13, LEFT BEHIND 0.
- NOT RUN on anything after `42dbb25`: Docker suites. NOT RUN by the engine: e2e, controls, accuracy. The new log line and the `{}` file were seen in unit tests only.
- Tool: `.proofcell/preserved/engine-mapcompare`: copy `tmp_map_dump.rs` to `crates/pc-analyzer/tests`, set OUTS, `dump.sh <versions>`, then `node cmp2.mjs <OUTS>`
  (compares the folder `f99f3b1` with `HEAD`; change the names in it). It swaps the sources, so commit first; remove the copied test after.

## E. Outstanding
- The Docker suites on the new sandbox code, once the lead gives the slot. `an_app_that_was_never_built_starts_with_placeholders` in docker.rs covers the empty file,
  not the `.json` one and not the new log line: extend it then.
- Known limits of the examples: an error handler that answers 401 for what is thrown is not part of the chain; a text put together from parts, a boolean asked again
  and a comparison with something that cannot be read off the code are no second mention; the plain `1` of `Number()` is always told; a helper that cannot be read
  and gets only `res` is not noticed; middleware lists cut at `MAX_ITEMS` are not marked as unread.
- Old unnamed steps (7 to 14 from killed runs, 21, and 11 of `left-by-suite3.ids`) wait for the user. A server that stops with steps in `LEFT_OVER` leaves them; a
  second server on the same Docker is not covered by `BUILDS`. Many images make Docker slow: listing all takes 17 s.

## F. Next actions
1. Nothing until the lead reports a fault from the final regression on `d7be87b`: then `git merge build/proofcell`, reproduce it with a test that fails, mend it, report.
2. When he gives the Docker slot: extend the test named in E, then run the sandbox check below in its three parts and report.
3. In a new round: `git merge build/proofcell`, then the first open engine task in `OVERNIGHT_TASKS.md`.
Fast tests: `heavy.mjs cargo test -j3 -p pc-analyzer --lib`. One cargo at a time, more than 1.5 GB free before it starts.
Docker check of the sandbox: `node "C:/Projects/cybersec project/overnight/heavy.mjs" node "C:/Projects/cybersec project/.proofcell/preserved/engine-20261224/leakcheck.mjs"
"C:/Projects/cybersec project/.claude/worktrees/engine-ac21cc" <run> image`, then `suite1`, `suite2`: never side by side, clean worktree, 4 to 6 minutes each, foreground.
It writes id, date, names and labels before the run, Docker's image events during it, and what went (`<run>-<part>-gone.tsv`).

## G. Constraints
Own only the paths in A. `pc-core`, `API.md` and the server belong to the lead. Existing unnamed images, the four `proofcell-*`
networks of 2026-12-23 and all other projects' containers and volumes stay. No broad clean-up commands. Isolation, limits, clean-up
and the kill switch are never weakened. Docker suites through `overnight/heavy.mjs`, in parts under nine minutes, and only when the lead gives the slot.
No Python on this machine: edit scripts run with Node.
