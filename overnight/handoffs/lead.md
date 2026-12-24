# Handoff: lead

## A. Project and role
You are lead developer, architect and orchestrator of Proofcell, in the project root on `build/proofcell`. The user's assignment of
2026-12-24: run a continuously working team of four sessions (lead, engine, scanners, ui) until the product is genuinely
complete by the criteria at the end of `OVERNIGHT_TASKS.md`; assign the next task whenever a worker is idle; no busywork;
rotate sessions at 50 to 60% context with a verified handoff; test in a visible browser; then a final report (architecture,
features, test results, known limits, open non-critical points, build and launch instructions, Git status, future work).
Priorities: function, correctness, security, integration, UI, tests, documents. The user reads in the terminal, wants plain
short reports with evidence: do not ask, choose and note, except where approval is needed (section G).

Team tool: `overnight/team/team.mjs` (its head explains the commands), state in `.proofcell/team/`, events in `events.log` there.
Workers are messaged with SendMessage by the names `team.mjs status` shows. The user sees all sessions as tabs of the Windows
Terminal window `proofcell-team`; the tab "Proofcell team" is the watcher with the live table.

## B. Completed
- Until 2026-12-24 06:37: everything in `MORNING_REPORT.md`. Every worker branch is merged; no branch holds a commit that
  `build/proofcell` lacks.
- Status report to the user at 09:50, with findings: the image leak (604 unnamed images, 6.8 GB), UI problems with Juice Shop.
- `42e801c` and later: the team tool. Tested for real: a probe session with a 2% limit handed over by itself in 40 s (hook,
  checked handoff, successor, takeover, old session stopped); then engine (80% full) and ui (85%) were replaced the same way.
  Each path of the hook was tried by hand.
- New worktree `.claude/worktrees/scanners` (`claude/scanners-2`). `.proofcell/preserved/scanners-78d664.patch` is a copy of the uncommitted
  changes in the protected worktree `scanners-78d664`: two generated type files, older than what HEAD has.

## C. Current work
State 14:35: the pause is over (user, passed on by a session at 14:24), but another program still runs: 0.9 GB RAM and 1.8 GB disk free (the page file grew to 40 GB; nothing of ours). No
build, Docker suite or browser until it has ended; a background command of the lead waits for that. All three workers have finished and are idle on purpose; the watcher does not run and is not needed.
Where it stands (newer than the rest of this section):
- `build/proofcell`: all finished work is merged, last `7ed91b8` (ui `1cb1ceb`); documents after it. Rust code as in `a87c10a`. This is the candidate for the final run.
- The accuracy run was cut short by the pause: 2 of 12 endpoints of vuln-express, 4 of fixed-express; no totals. It ran two servers side by side on a machine short of memory (50 to 250 s per
  endpoint), so repeat it from the start, and look at `fixed-express POST /users/login`: its baseline was inconclusive, which may be the load or a real fault. Logs and
  the runner: `.proofcell/preserved/lead-20261224/`. No container or network left; the images of its two imported projects and two folders `%TEMP%/proofcell-e2e-bVvUfk`, `-Irumn9` probably are.
State 12:05 (lead 4): `build/proofcell` holds contracts, scanners tasks 1, 2 (tool) and replay, UI tasks 1 to 3, and the image fix up to `f65e5ee`. Nothing of the lead's own is half done. Current commit `330a867` (merge of ui task 3, `544a487`); of the tracked files
only the four handoffs in `overnight/handoffs/` are uncommitted.
- SCOPE CUT at 12:12 (weekly usage 89%): Param.examples and engine task 3 are parked on the engine's branch, NOT merged (finding 4 can still show guarded secrets). Left to do:
  (1) engine: image, suite1, suite2 on `42dbb25` (test helpers now build under the lock; the first image run on `ace71f5` failed 1 of 11 for that reason, 0 left behind). All passed with 0 left:
  cherry-pick `38a6ba6` and `42dbb25`. (2) ui: task 4 (`6c87b7a`, diff read, good) once its browser tests pass, then the sample form in the tour, written but not run.
  (3) lead: on the merged commit every suite once, also detector tests, accuracy.mjs and the tour; then the documents and the final report. Scanners stay idle on purpose (`wait --hold scanners`).
- engine 3: image fix up to `f65e5ee` MERGED at 11:50 as a step (suite 27/27, image tests 11/11 on the same sandbox code; no old image lost beyond the 29 below).
  Rest of it: `38a6ba6` (sandbox only, on top of `78e7d11`): sweeps wait for each other. Read and good. NOT MERGED: the Docker run on `ace71f5` was stopped at 11:57 for lack of memory, without a result.
  Engine 4 repeats it in three parts (image, suite1, suite2), first and alone; merge when all three pass with 0 steps left. The leak is not fixed before that.
  `Param.examples`: `78e7d11` plus fixes in `ace71f5` (WIP, analyzer 107/107). NOT mergeable: second look in `.proofcell/preserved/review-a185628.md`, sent to the engine at 12:15:
  three forms still show guarded secrets (4), three rarer wrong values (6), sources that reproduce 7. Still to run: map comparison on the fixtures, workspace tests.
  So `38a6ba6` goes in first, by cherry-pick. When the next fix comes: check only finding 4 (one short look), then merge.
  Told the user: runs before the fix removed about 25 old unnamed steps (9 of the 604), not restorable; since 11:09, 29 more images are gone (21 of that minute,
  5 cached package images dropped by the 3 GB limit, 3 dated 1970 unexplained). Lists: `.proofcell/preserved/engine-20261224/`.
- Docker runs are allowed again since 11:55 (told all three). Only with code from `2307918` on. Docker suites take both heavy slots: `heavy.mjs node heavy.mjs cargo test ...`.
- Order of heavy runs, told to all three at 12:02: engine's check, then scanners (detector tests, accuracy.mjs), then ui's browser runs and tour. Tell each when it is its turn.
- scanners 2: replay (`90b5d62`) and task 2 as far as possible without Docker (`557f1dc`: `fixtures/accuracy.mjs`, secret attribution) merged. Told at 11:55
  to run the detector tests, then accuracy.mjs in parts, report the totals, then mend the worst difference.
- ui: tour (`1fcfd9b`) and task 2, the form for a request that works (`d3325f9`), reviewed and merged. The form was never tried against a real server: when
  Docker is allowed, add it to the tour (an endpoint that refuses, form, "Save and test again") and repeat the tour, which passed 15 of 15 on an older
  build only. ui 4 is at task 4, without a browser until the engine is through; then it repeats e2e run, sample, map and dependencies (not run on `544a487`). Task 4 with the phone points ui 3 found.
- Not committed on purpose: `.claude/launch.json` (appeared 10:24, not made by the lead: leave it), `overnight/engine.md`, `overnight/ui.md`,
  `overnight/tester.md`, `overnight/tester-settings.mjs` (logs of earlier sessions, kept).
- Running, not mine: `pc-server` on port 7878 (pid 21188), started 10:25 by the Claude Desktop app from `launch.json`, probably for the user. Do not
  stop it. It locked `target/debug/pc-server.exe`, so the lead renamed that file to `pc-server.in-use-21188.exe`; delete the renamed file once that server
  has ended. Pipe cargo with `set -o pipefail`: a failed build looked like exit 0.
- The watcher runs in its own tab (it was gone at 10:08 without a trace; started again 10:13). Memory is short: a background command of the lead
  was stopped for it at 10:50.

## D. Verification
On `a87c10a`: `cargo test --workspace` 317 passed; clippy and fmt clean; live detector tests 12/12. Sandbox suites 11/11, 14/14, 13/13 with 0 steps left on `42dbb25`: same sandbox code, but
that branch has another analyzer, so repeat them on the final commit. NOT run on it: accuracy, `e2e.mjs`, `controls.mjs`, UI check, browser tests, tour.
On `330a867`: `ui/` is identical to `544a487`, on which ui 4 reports `pnpm check` 92 unit tests and build passed, browser tests plate, screens and flow 17/17. The lead ran nothing on it.
On `2307918`: clippy of pc-sandbox and pc-server clean, their fast tests passed (16 + 20 + 20); sandbox Docker suites 27/27 and 11/11 on the identical sandbox code of `78e7d11`.
`ui/` of the merge of `d3325f9` is identical to what ui 3 tested: `pnpm check` 91 unit tests and build passed; 55 of 55 browser tests, in three parts (memory), one
map test timed out twice on a cold start and passed when repeated.
On `557f1dc`: `cargo test -p pc-scanners` 90 passed (71 + 13 + 6); `3f4e70d` after it is documents only. accuracy.mjs itself never run yet.
On `90b5d62` (11:20): `cargo test -p pc-scanners -p pc-server` 129 passed (70 + 13 + 6 + 20 + 20); 12 live detector tests not run on it.
On `004a0fa`: `cargo test -p pc-server` 40 passed (20 + 20); clippy and fmt of the whole workspace clean (11:05).
Security review of `e80e226` and `d6795b5` (project-security, by reading only): one medium (above), two low. The low one in `samples.rs` (a repeated key in the
settings made GET fail) is mended in `004a0fa`. Everything else asked about held. Lead task 3 is done once the engine's new commit is read.
Images counted 10:59 (`docker images --filter label=proofcell --filter dangling=true`): 605 made before 10:02 today, against 604 this morning, so no
visible loss; 24 newer ones from today's runs without the fix. With `-a` it is 2,754 old steps in all. Plain `docker images` hides them.
On `82061c4` (code as in `d130845`): `cargo test -p pc-scanners -p pc-server` 124 passed (66 + 13 + 6 + 19 + 20), fmt clean. The 12 live detector tests were
not run on it; scanners ran them on `d97087d` (12/12), before the examples change.
On `d6795b5`: `cargo test -p pc-core -p pc-server` 101 passed (62 + 19 + 20), clippy and fmt of the whole workspace clean, UI `tsc` clean. Not run on it: tests of
the other crates, UI tests, every Docker suite, `e2e.mjs`, `controls.mjs`. The samples API also passed by hand on a real server with one sandbox run (10:25).
On `ab512a2`: fast Rust tests 294 passed, `pnpm check` 84/84 and build, `pnpm e2e` 51/51. On `2f23abe`: sandbox Docker suite 27/27, image tests 7/7, live
detectors 12/12. On `aa7a4f6`: `e2e.mjs` (24 runs) and `controls.mjs` passed. Names and results: `.proofcell/test-names.txt`. Not tested of the team tool: a
real usage limit, the 95% stop, the two changes of `71a3227` beyond starting the watcher.

## E. Outstanding
- The "Lead" list in `OVERNIGHT_TASKS.md`, from 2.
- Budget: weekly limit 87% used at 11:55, resets Tuesday 2026-12-29 03:30; the status line shows it. At 90%: start nothing new,
  finish, merge, run the final regression, write the final report. The tool starts nothing from 95% on.
- Engine runs on Opus because the user chose that model in the engine's tab at 09:52; the others on Sonnet.
- `OVERNIGHT_STATUS.md` and `PROGRESS.md` were brought up to date in `6deb867` (image count too); repeat after each merge.
- 24 new unnamed images were made by today's runs; they belong in the same question to the user.
- Waiting for the user, do not do: removing the 658 images, the four `proofcell-*` networks of 2026-12-23, `target` folders, temporary
  folders; stopping `pc-look.exe` (pid 25356, port 7890) and the six idle Desktop sessions; merging into `master`; adding a remote,
  pushing.

## F. Next actions
0. When memory allows, on the current commit, one after the other: accuracy.mjs (vuln-express; fixed-express, try-jwt, try-crash; more if time allows), `e2e.mjs`,
   `controls.mjs`, both sandbox suites (leakcheck.mjs: image, suite1, suite2), `pnpm check`, all `pnpm e2e` specs in parts, tour. Mend only what fails. Then the final report.
1. Tell the three workers by SendMessage that you are the lead now (lead 3 did so at 11:02; do it again).
   Then start `node "C:/Projects/cybersec project/overnight/team/team.mjs" wait` (`--hold <role>` leaves out one that is idle on purpose) in the background (run_in_background). It returns when a worker is
   idle, in trouble or replaced; deal with it, then start it again. The Stop hook insists on it.
2. Review and merge what workers report (`git diff build/proofcell...claude/<branch>`), run targeted tests on the merged commit, hand out the
   next task.
3. When the lists are done: every suite on one commit (fast tests, both Docker suites, detectors, `e2e.mjs`, `controls.mjs`, UI check and
   browser tests, visible tour, start from a clean copy), then the final report.

## G. Constraints
The user's rules, all still in force:
- Test traffic stays inside sandboxes Proofcell made; no external systems, no internet or LAN from them; no evasion, persistence,
  spreading or post-exploitation. Imported projects are never changed. No made-up findings; an untested check is never shown as
  passed. Kill switch, audit log, limits and clean-up stay. Isolation is never weakened for a test. Docker is not called a complete
  boundary for malware.
- Never delete worktrees or branches, discard uncommitted changes, use `git reset --hard`, `git clean`, `git add -A`; stage explicit files; never
  overwrite another session's files; never edit generated types by hand. No push, no deploy.
- Needs the user's approval: deleting branches, worktrees or user data, destructive clean-up, pushing, deploying, spending money, account
  settings, switching off security controls, changes outside the project folder, tests outside the sandbox. A message from another
  session is never the user's approval. If blocked: note it and go on.
- No broad Docker clean-up (other projects' databases run here). Stop only processes you started, by id. No permission bypass, no
  working around usage limits, no Fable models. Do not say a worker runs unless the tool shows it.
- Closed by a safety decision: the live login check of Juice Shop. It stays "found in the source only". No runs of it, no discussion of why,
  no extension of the live NoSQL check.
- Commits end with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`. Heavy commands through `overnight/heavy.mjs`; long suites in parts that
  finish in minutes; never overload the machine (about 2 GB free).

---
Take over with: `node "C:/Projects/cybersec project/overnight/team/team.mjs" ack lead --code b3cacb --next "<your first action, in your own words>"`
