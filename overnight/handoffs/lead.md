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
State 2026-12-24 18:55, written by lead 5. The user asked at 17:35: finish the rest with several sessions; sandbox and attack tests must work well; no UI work (the user takes it up later); no session above 60%.
- ALL WORK IS MERGED. The candidate is `d7be87b` on `build/proofcell` (plus commits that touch handoffs only). No worker branch holds a commit that it lacks. Merged in this round: request form no longer inside a
  paragraph (UI), a redirect never passes an access check (was a real false "passed"), corrected accuracy expectations, `Param.examples` with an allow list for closed endpoints, the map names files the project
  lacks, the sandbox logs files the running app did not find, a `.json` stand-in is `{}`.
- engine: list done, session stopped by the lead at 18:55 to free memory; needed only if a fault shows. ui: off on purpose.
- scanners 1: still running `accuracy.mjs` on the try-* apps (its worktree has the scanner code of the candidate, but not the last analyzer and sandbox commits). Last part running since 18:44: try-routers, try-sqlite,
  try-ssrf; then the rest and repeats of the routes declared public in `c8bad5a`. Results: `.claude/worktrees/scanners/.proofcell/accuracy/try*.log`.
- In work: the final regression (F). `cargo test --workspace` was stopped at 18:50 while compiling, for lack of memory, beside the scanners' Docker run. No result, no failure.
- Not mine: `pc-server` pid 21188 on port 7878 (Desktop app), seven idle Desktop sessions of the user.
- Uncommitted: `overnight/handoffs/scanners.md` (scanners write it) and the files named in E.

## D. Verification
On the candidate `d7be87b`: `cargo fmt --check` passed. EVERYTHING ELSE IS NOT RUN ON IT YET.
Before it:
- `c996ef3` (engine): workspace 342 passed, clippy and fmt clean; maps of 200 endpoints the same apart from examples and the new missing files. Lead's own 16 unseen denial forms on `f99f3b1`: 15 told nothing, the
  16th ("Invalid token" with 400) closed in `c996ef3` with 18 wordings tested.
- `306f46e` (scanners): accuracy vuln-express 13 right of 13, replays 13 confirmed, 4 not judged by design; fixed-express 10 right, 2 open for an honest reason, 0 false; nothing left behind. Live detectors 12/12 on `cce1413`;
  on `306f46e` not reported to the lead.
- try-* so far: try1 (8 routes) 3 right, 4 open (declared since), 1 "missed" that was the script's fault (`74e4d44`); try2 (12) 8 right, 2 source only, 2 open. 0 false.
- UI on `53992a6` (no UI source changed since): typecheck, lint, 95 unit tests, 45 browser tests; dependencies 12 just before it. `pnpm build` to be repeated.
- Sandbox suites: last on `42dbb25`. `image.rs`, `watch.rs` and `lib.rs` changed since: they must run again. The `{}` stand-in and the new log line were never seen in a real sandbox.

## E. Outstanding
- Final regression and final report (`OVERNIGHT_TASKS.md`, lead 2 and 4); bring `OVERNIGHT_STATUS.md`, `PROGRESS.md`, `DECISIONS.md` up to date.
- Usage 18:20: week 2%, 5 hours 15% (it was reset). The tool starts nothing from 95% on.
- `controls.mjs` failed once long ago under load: fixed findings came out "unverified", which errs on the safe side. Cause not found.
- Uncommitted on purpose: `.claude/launch.json`, `overnight/engine.md`, `overnight/ui.md`, `overnight/tester.md`, `overnight/tester-settings.mjs`.
- Waiting for the user, do not do: removing old unnamed images (about 600 from before the fix), the four `proofcell-*` networks of 2026-12-23, `target` and temporary folders; stopping `pc-look.exe` or the
  Desktop sessions; merging into `master`; adding a remote, pushing.

## F. Next actions
1. Tell scanners by SendMessage that you are the lead ("Proofcell scanners 1", `notify_when_idle`). Wait until its accuracy run has ended: a build and a Docker run side by side do not fit into memory (both of the lead's
   background commands were stopped by Claude Code for that). From then on ONE heavy thing at a time, more than 1.8 GB free first. Long commands in the foreground in parts under ten minutes: those are not stopped.
2. Build part, `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=line-tables-only`, each through `node overnight/heavy.mjs`, logs in `.proofcell/final/`: `cargo test -j3 --workspace`, `cargo build -j3 -p pc-server`,
   `cargo clippy -j3 --workspace --all-targets`; in `ui/`: `pnpm build`.
3. Docker part, one name per call: `node .proofcell/final/docker-part.mjs image`, then `suite1`, `suite2`, `detectors`, `e2e`, `controls`. It gates on memory, writes `results.txt` with commit and exit code.
4. Real check of the two new things: a small temporary app that reads `dist/en.json` with `JSON.parse`, once without and once with `placeholders` (`node scripts/try.mjs <folder> "GET /path"`).
5. `node ui/e2e-real/tour.mjs` (visible Chrome). Then stop the scanners session if its list is done.
6. Mend only what fails; then `OVERNIGHT_STATUS.md`, `PROGRESS.md`, `OVERNIGHT_TASKS.md`, and the final report to the user: plain, short, evidence, known limits (engine handoff E, scanners handoff E).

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
