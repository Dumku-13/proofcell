# Handoff: engine

Kept by engine 4. Reports go to whoever `team.mjs status` shows as lead.

## A. Project and role
Engine: `crates/pc-analyzer` (endpoints, inputs, dependency map), `crates/pc-js` (parsing), `crates/pc-sandbox` (images, containers,
clean-up), `fixtures/engine-*`. Worktree `.claude/worktrees/engine-ac21cc`, branch `claude/engine-ac21cc`. The sandbox is the security
boundary of the product. A real app to read and analyze: `C:\Projects\cybersec project\.proofcell\targets\juice-shop`; run it only
through Proofcell, never change it.

## B. Completed
Merged: up to `f65e5ee` (lead's merge `2307918`: image leak, first part), and
- `38a6ba6` + `42dbb25`, picked by the lead as `8bbaec8` + `a87c10a`: the image leak, second part. `38a6ba6`: sweeps wait for each other instead of leaving the list to
  one that may be stopped; a failed removal takes back only its own note. `42dbb25`: tests only. Three helpers built without `BUILDS`, and `forget_layers`
  removed the step all builds share while other tests were building ("unable to find image" in `an_oversized_image_is_removed`).
Only on `claude/engine-ac21cc`:
- `78e7d11` + `ace71f5` (WIP): `Param.examples`. NOT to be merged: finding 4 of the review can still show a value that guards a 401/403.

## C. Current work
Nothing running, no uncommitted files, worktree at `0aa192b` (`build/proofcell` merged in at 14:26, nothing built or tested on it). `Param.examples` stands as follows. Review of `ace71f5`:
`C:/Projects/cybersec project/.proofcell/preserved/review-a185628.md`; 1, 2, 3, 5, 8 closed. Open:
- 4, before the merge: three forms in which a guarding value still shows (a member as target, `safeParse().success` or Joi's `error`, a validator chain judged
  by the handler). Not form by form, but the one rule of that file: when the function that decides answers 401 or 403 anywhere and the condition was not
  followed to its end, no examples. Place: `guards.rs`, `guards_within` (its `return false` cases and the `_ => {}` arm) and `branches_guard`; for the chains
  `params::validators`, which today gets an empty `Code` and never calls `guards` (called in routes.rs after the handlers were read).
  Must keep working: the three cases `elsewhere` in `what_opens_a_closed_door_is_not_an_example` (a 401/403 for another reason keeps the examples).
- 6: three rarer forms; mend if small, else note as a limit.
- 7: closed in the code; the file has two sources that do fail on `78e7d11`: use them as tests, instead of the two in `usage_tests.rs`, which pass there too.

## D. Verification
- `42dbb25`, clean worktree, 12:09 to 12:28, one part after the other: image 11/11, suite1 14/14, suite2 13/13, each exit 0 and LEFT BEHIND 0.
  Clippy clean for pc-sandbox. Gone during the parts: 0, 8, 25 images, all made today by test runs: packages over the limit and steps
  (`run6-*-gone.tsv`). Old images: as many missing from the lists of 10:04 and 11:03 as before the first run, none more.
- `ace71f5`: image part FAILED, 10/11 (`run5-image.log`), LEFT BEHIND 0. Cause read from the code, not seen in Docker's events; mended by `42dbb25`.
  The failure depends on timing: one passing run after the change, no repeated runs.
- `ace71f5`, by engine 3: analyzer 107/107, clippy clean for the analyzer. `78e7d11`: 11 steps left behind (`left-by-suite3.ids`); they stay.
- NOT RUN on `42dbb25`: analyzer tests (sources unchanged since `ace71f5`), workspace tests, e2e, map comparison.

## E. Outstanding
PARKED by the lead on 2026-12-24 (weekly usage 89%), to be picked up after the reset on Tuesday 2026-12-29: `Param.examples` (findings 4, 6, 7,
map comparison) and task 3. Nothing of them was begun by engine 4.
- Map comparison old against new for all `fixtures/` and Juice Shop: `list_endpoints` and `trace` of `7233230` (before examples) against now, without `examples`;
  and `examples` of `78e7d11` against now, to see that not too many good values are lost. No tool for it yet: a temporary ignored test that writes JSON.
  Swap the sources of `crates/pc-analyzer/src` in the worktree for the old ones; no second target folder.
- `secret_values` walks all files once: its cost on Juice Shop is not measured.
- Known limits: a 401/403 sent by a helper (`return fail(res)`) is not recognised unless its name says so (deny, forbidden, unauthorized).
- Old unnamed steps (7 to 14 from killed runs, 21, and the 11 above) wait for the user. A server that stops with steps in `LEFT_OVER` leaves them; a second server
  on the same Docker is not covered by `BUILDS`. Many images make Docker slow: listing all takes 17 s.
- `examples`: a few odd ones, e.g. `//` for `GET /v1/local` (`to`), `11` for `GET /v2/lookup` (`host`).
- Task 3, plan: (1) a file that code of the endpoint reads by a fixed relative path and that the project lacks becomes a `NodeStatus::Missing` file node in the map
  (`file_access` in deps.rs, `usage.names`), with a note that names `placeholders`; (2) the sandbox logs once per file when the running app reports ENOENT
  (`missing_files` in image.rs, `Lines::finish` in watch.rs); (3) a `.json` placeholder is written as `{}`, because an empty one breaks `JSON.parse`
  (image.rs, `PLACEHOLDER` text in the analyzer). The scanners already name the file in the baseline (`response.rs`, `missing_file`).

## F. Next actions
0. **Lifted by lead 5, 2026-12-24 17:45, on the user's word; replaces 1 below.** The machine is free again. Do 2 and 3 now (cargo only, one build at a time through heavy.mjs), without Docker: the
   scanners have that slot until the lead tells you. Report the commit when finding 4 is closed by the one rule and the tests pass. Task 4 only when the lead says so.
   Weekly usage is 91%: targeted reads, commit often; at 95% finish, commit and report.
1. Wait: everything left is parked until the reset on Tuesday 2026-12-29, 03:30 (weekly usage 90%), or until the lead lifts it. No builds or Docker while the machine
   is in use or memory and disk are short (0.8 GB and 1.8 GB free at 14:25).
2. Then `git merge build/proofcell`, analyzer tests, and finding 4 (C). First add the three sources of the review to `what_opens_a_closed_door_is_not_an_example` in
   `examples_tests.rs` and see them fail: `heavy.mjs cargo test -j3 -p pc-analyzer --lib examples_tests`. Then the rule. Then 7, 6.
3. Map comparison (E). Then a commit without WIP and the report for the merge.
4. Task 3.
Docker check of the sandbox: `node "C:/Projects/cybersec project/overnight/heavy.mjs" node "C:/Projects/cybersec project/.proofcell/preserved/engine-20261224/leakcheck.mjs"
"C:/Projects/cybersec project/.claude/worktrees/engine-ac21cc" <run> image`, then `suite1`, `suite2`: never side by side, clean worktree, 4 to 6 minutes each, foreground.
It writes id, date, names and labels before the run, Docker's image events during it, and what went (`<run>-<part>-gone.tsv`).

## G. Constraints
Own only the paths in A. `pc-core`, `API.md` and the server belong to the lead. Existing unnamed images, the four `proofcell-*`
networks of 2026-12-23 and all other projects' containers and volumes stay. No broad clean-up commands. Isolation, limits, clean-up
and the kill switch are never weakened. Docker suites through `overnight/heavy.mjs`, in parts under nine minutes.

---
Take over with: `node "C:/Projects/cybersec project/overnight/team/team.mjs" ack engine --code e1b776 --next "<your first action, in your own words>"`
