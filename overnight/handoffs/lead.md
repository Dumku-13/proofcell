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
Workers started at 10:02: engine 2 on the image leak, ui 2 on the visible tour of the real application, scanners 1 on finding an
ordinary request that works. Nothing of the lead's own is half done. Worktree at `41ff6e0` or one commit later (this file). Not committed on purpose:
`overnight/engine.md`, `overnight/ui.md`, `overnight/tester.md`, `overnight/tester-settings.mjs` (logs of earlier sessions, kept). Running: the
watcher (its own tab). No servers or tests of mine.

## D. Verification
On `ab512a2` (no code changed since): fast Rust tests 294 passed, clippy and fmt clean, `pnpm check` 84/84 and build, `pnpm e2e` 51/51.
On `2f23abe`: sandbox Docker suite 27/27, image tests 7/7, live detectors 12/12. On `aa7a4f6`: `e2e.mjs` (24 runs) and `controls.mjs` passed.
Not run on HEAD: the Docker suites and the two scripts; about 77 lines of core, server and scanner code changed since. Names and
results: `.proofcell/test-names.txt`. Not tested of the team tool: a real usage limit, and the 95% stop (read from the same
figures, but never reached).

## E. Outstanding
- The "Lead" list in `OVERNIGHT_TASKS.md`; first the two contracts, because engine 2 and ui 2 will need them.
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
2. Do the contracts: (a) `Param.examples: Vec<String>` in `crates/pc-core/src/model.rs` (line 69; `#[serde(default, skip_serializing_if = "Vec::is_empty")]`,
   as neighbouring fields do), filled by the engine, used by the scanners. (b) `GET`, `PUT` and `DELETE /api/projects/{id}/samples?endpoint=<id>`:
   PUT takes a `Sample`, writes it under `samples` into the settings text Proofcell keeps, leaves everything else in it as it is,
   validates like `PUT /settings` and is written to the audit log. Tests in `crates/pc-server/tests/lifecycle.rs`; `cargo test -p pc-core` writes the UI
   types; describe both in `API.md`. Commit, then tell engine, scanners and ui to merge `build/proofcell`.
3. Review and merge what workers report (`git diff build/proofcell...claude/<branch>`), run targeted tests on the merged commit, hand out the
   next task. For the image removal and samples: one targeted review by the `project-security` agent.
4. When the lists are done: every suite on one commit (fast tests, both Docker suites, detectors, `e2e.mjs`, `controls.mjs`, UI check and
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
