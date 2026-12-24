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
- Merged: contracts (`d6795b5`), scanners task 1 (`d130845`, the current commit; last code change; results in section D).
- `target/debug/pc-server.exe` was locked: the Claude Desktop app runs it since 10:25 on port 7878 (pid 21188, from `launch.json`), probably for the
  user. Do not stop it. The lead renamed the file to `pc-server.in-use-21188.exe` and cargo writes a new one; delete the renamed file once
  that server has ended. Pipe cargo with `set -o pipefail`: the failed build looked like exit 0.
- scanners 1: replay for `redirect.open`, `header.injection`, `ssti.computed` (asked 10:55), then task 2 (measured accuracy).
- ui 3: took over at 10:54. Has to change `rmSync(out)` in `ui/e2e-real/tour.mjs` first (it would wipe the folder PROOFCELL_TOUR names); then merge
  `claude/ui-51aae2`. After that UI tasks 2, 3, 4. Phone pictures of the tour are not looked at yet.
- engine 2: image leak committed as `e80e226`, read by the lead and found good, Docker suite was running 10:55. Merge after its report and the
  security review (a `project-security` agent of lead 2, covers `e80e226` and `d6795b5`; if its result is lost, run it again). Then engine task 2.
- Not committed on purpose: `.claude/launch.json` (appeared 10:24, not made by the lead: leave it), `overnight/engine.md`, `overnight/ui.md`,
  `overnight/tester.md`, `overnight/tester-settings.mjs` (logs of earlier sessions, kept).
- Running: the watcher in its own tab (was gone at 10:08 without a trace, started again 10:13). Memory is short: at 10:50 Claude Code stopped
  a background command of the lead for it.

## D. Verification
On `82061c4` (code as in `d130845`): `cargo test -p pc-scanners -p pc-server` 124 passed (66 + 13 + 6 + 19 + 20), fmt clean. The 12 live detector tests were
not run on it; scanners ran them on `d97087d` (12/12), before the examples change.
On `d6795b5`: `cargo test -p pc-core -p pc-server` 101 passed (62 + 19 + 20), clippy and fmt of the whole workspace clean, UI `tsc` clean. Not run on it: tests of
the other crates, UI tests, every Docker suite, `e2e.mjs`, `controls.mjs`. The samples API also passed by hand on a real server with one sandbox run (10:25).
On `ab512a2`: fast Rust tests 294 passed, `pnpm check` 84/84 and build, `pnpm e2e` 51/51. On `2f23abe`: sandbox Docker suite 27/27, image tests 7/7, live
detectors 12/12. On `aa7a4f6`: `e2e.mjs` (24 runs) and `controls.mjs` passed. Names and results: `.proofcell/test-names.txt`. Not tested of the team tool: a
real usage limit, the 95% stop, the two changes of `71a3227` beyond starting the watcher.

## E. Outstanding
- The "Lead" list in `OVERNIGHT_TASKS.md`, from 2.
- Budget: weekly limit 81% used at 10:00, resets Tuesday 2026-12-29 03:30; the status line shows it. At 90%: start nothing new,
  finish, merge, run the final regression, write the final report. The tool starts nothing from 95% on.
- Engine runs on Opus because the user chose that model in the engine's tab at 09:52; the others on Sonnet.
- `OVERNIGHT_STATUS.md`, `PROGRESS.md` and `MORNING_REPORT.md` still describe last night; `MORNING_REPORT.md` says "about 36 old images", the true
  number is 658 (54 named, 604 unnamed).
- Waiting for the user, do not do: removing the 658 images, the four `proofcell-*` networks of 2026-12-23, `target` folders, temporary
  folders; stopping `pc-look.exe` (pid 25356, port 7890) and the six idle Desktop sessions; merging into `master`; adding a remote,
  pushing.

## F. Next actions
1. Start `node "C:/Projects/cybersec project/overnight/team/team.mjs" wait` in the background (run_in_background). It returns when a worker is
   idle, in trouble or replaced; deal with it, then start it again. The Stop hook insists on it.
2. Review and merge what workers report (`git diff build/proofcell...claude/<branch>`), run targeted tests on the merged commit, hand out the
   next task. For the image removal and samples: one targeted review by the `project-security` agent.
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
Take over with: `node "C:/Projects/cybersec project/overnight/team/team.mjs" ack lead --code 68db80 --next "<your first action, in your own words>"`
