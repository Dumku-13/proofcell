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
State 2026-12-24 18:20, lead 5 (session "Website readiness and sandbox testing", adopted as lead; it has no team hook, so it watches its own context). The user asked at 17:35: finish the rest
with several sessions; the sandbox and the attack tests must work well; UI is fine for now, no UI work; no session above 60% context.
- `build/proofcell` at `c93082c`: team tool `--off`, UI fix `53992a6` (form inside a paragraph), sample apps `cce1413`. Uncommitted: handoffs only, plus the old files named in E.
- scanners (Sonnet), branch `claude/scanners-2`: `e98f1b1` (a redirect no longer passes auth.missing / auth.invalid-credentials) and `306f46e` (accuracy.json) read and APPROVED by the lead;
  merge when it reports the live detector tests on them. It then repeats the twins and runs the try-* apps, one server at a time.
- engine (Opus), branch `claude/engine-ac21cc`: `78e7d11`, `ace71f5`, `2803704` (Param.examples) NOT merged. The review of `2803704` found 7 forms that still show guarding values. Decision: an allow list for
  endpoints that can answer 401/403, instead of following outcomes; the seven cases as tests (message to the engine, 18:20). If one still shows a guarding value afterwards: the feature stays out of
  this release. Task 3 (file only a build makes) is in work in separate commits; it can go in without the examples only by cherry-pick.
- The background command `team.mjs wait` was stopped for lack of memory at 18:08. Use SendMessage with `notify_when_idle` instead: it costs nothing.
- Not mine: `pc-server` pid 21188 on port 7878 (Desktop app), seven idle Desktop sessions of the user.

## D. Verification
- UI on `53992a6`: typecheck, lint, 95 unit tests; browser: sample 4, run 12, map 12, plate 5, screens 4, flow 8 passed. Dependencies 12 passed just before that fix. `pnpm build` passed before it: repeat.
- `cce1413` (scanners): live detectors 12/12; accuracy of the twins: 22 right, 0 missed, 3 open, 1 "false" that is a true XSS (list corrected), replays 13 confirmed and 4 not judged by design, 0 left behind.
- `e98f1b1` (scanners): fast tests 71 + 15 + 6, clippy clean. Live detectors: not reported yet.
- `2803704` (engine): workspace 337 passed, clippy and fmt clean; maps of 200 endpoints unchanged apart from examples.
- Earlier, `a87c10a`: 317 fast tests; sandbox suites 11, 14, 13 on the same sandbox code (`42dbb25`).
- NOT RUN in this round on the merged commit: fast tests, clippy, fmt, sandbox suites, `e2e.mjs`, `controls.mjs`, tour.

## E. Outstanding
- Final regression and final report (`OVERNIGHT_TASKS.md`, lead 2 and 4); bring `OVERNIGHT_STATUS.md`, `PROGRESS.md`, `DECISIONS.md` up to date.
- Usage 18:20: week 2%, 5 hours 15% (it was reset). The tool starts nothing from 95% on.
- `controls.mjs` failed once long ago under load: fixed findings came out "unverified", which errs on the safe side. Cause not found.
- Uncommitted on purpose: `.claude/launch.json`, `overnight/engine.md`, `overnight/ui.md`, `overnight/tester.md`, `overnight/tester-settings.mjs`.
- Waiting for the user, do not do: removing old unnamed images (about 600 from before the fix), the four `proofcell-*` networks of 2026-12-23, `target` and temporary folders; stopping `pc-look.exe` or the
  Desktop sessions; merging into `master`; adding a remote, pushing.

## F. Next actions
1. `node overnight/team/team.mjs status`, then tell engine and scanners by SendMessage that you are the lead, with `notify_when_idle`.
2. Merge scanners' commits when the detectors passed on them. Engine: check its new commit against the seven cases, then merge or cherry-pick without examples.
3. Final regression on ONE merged commit. Build first (`cargo build -p pc-server`, `pnpm build`), then fast tests, clippy, fmt; Docker one after the other through `heavy.mjs`: sandbox suites
   (`.proofcell/preserved/engine-20261224/leakcheck.mjs <root> <run> image|suite1|suite2`), detectors, `e2e.mjs`, `controls.mjs`, tour in visible Chrome. More than 1.5 GB free before each.
4. Documents, final report to the user: plain, short, with evidence and known limits.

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
