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
Written by lead 6, 2026-12-24 about 19:55. Candidate: `d916aa4` (merge of scanners' `67a26d4`; Rust and UI code the same as `d7be87b`). All worker branches are merged.
Engine and ui are not running; scanners 2 is idle with nothing to do. Remaining: F.
The user's old images are safe: all 2,694 unnamed ones from before the fix are still there; what the scanners saw go was the package cache (`evict`), which the product manages.

## D. Verification
On `d916aa4` (logs in `.proofcell/final/`, one line each in `results.txt`):
- Passed on `d653dd8`, same code: `cargo test --workspace` 344 passed, 0 failed; build, clippy without warnings, fmt; `pnpm check` and `pnpm build`.
- Passed: sandbox image 11, suite1 14, suite2 13, nothing left behind; detectors 12 of 12; `e2e.mjs` OK; `controls.mjs` OK.
- Passed, by hand in a real sandbox: a missing `dist/en.json` is named once in the log and in the ordinary request's note; with `placeholders` the app reads `{}` and the run is labelled mocked.
- Accuracy (scanners, code the same): 64 endpoints, 55 right, 0 missed, 7 open and 3 found in the source only, each with a written reason; two "false" were true findings, expectations mended in `67a26d4`.
- Not run yet: Playwright suite on this commit, the tour, the two mended accuracy routes.

## E. Outstanding
- Final regression and final report (`OVERNIGHT_TASKS.md`, lead 2 and 4); bring `OVERNIGHT_STATUS.md`, `PROGRESS.md`, `DECISIONS.md` up to date.
- Usage 18:20: week 2%, 5 hours 15% (it was reset). The tool starts nothing from 95% on.
- `controls.mjs` failed once long ago under load: fixed findings came out "unverified", which errs on the safe side. Cause not found.
- Uncommitted on purpose: `.claude/launch.json`, `overnight/engine.md`, `overnight/ui.md`, `overnight/tester.md`, `overnight/tester-settings.mjs`.
- Waiting for the user, do not do: removing old unnamed images (about 600 from before the fix), the four `proofcell-*` networks of 2026-12-23, `target` and temporary folders; stopping `pc-look.exe` or the
  Desktop sessions; merging into `master`; adding a remote, pushing.

## F. Next actions
1. `node fixtures/accuracy.mjs try-ts` and `try-upload` through heavy.mjs: expect 0 false.
2. In `ui/`: `node ../overnight/heavy.mjs pnpm e2e`, then `node ui/e2e-real/tour.mjs` (visible Chrome).
3. `OVERNIGHT_STATUS.md` and `OVERNIGHT_TASKS.md`, then the final report to the user: plain, short, evidence, known limits.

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
Take over with: `node "C:/Projects/cybersec project/overnight/team/team.mjs" ack lead --code c69ad0 --next "<your first action, in your own words>"`
