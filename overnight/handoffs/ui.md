# Handoff: ui

Written by the lead on 2026-12-24 from the UI's log and Git, because the session stood at 85% of its context with all its work
merged.

## A. Project and role
UI: everything in `ui/` except `ui/src/api/generated` (made by `cargo test -p pc-core`). React 19, TypeScript, Vite, Tailwind 4, TanStack.
Worktree `.claude/worktrees/ui-51aae2`, branch `claude/ui-51aae2`. The design idea, decided and built: a lab instrument. Plate (a well per
endpoint), lanes (a band per request), flush panes and a status bar instead of cards; petrol surfaces, warm off-white primary action,
Archivo and Commit Mono; no all-caps labels, no decoration. Keep it. Details in `overnight/roles/ui.md`.

## B. Completed
All merged; last own commit `9bb6cb4`. The redesign of every screen; settings screen; stand-ins and made-up values shown; a mostly
inconclusive run leads with that and is never "clear" (`ui/src/lib/verdict.ts`, `plate.ts`). The lead then merged `52b61b2`.

## C. Current work
None. The worktree is clean at `9bb6cb4`, five commits behind `build/proofcell`. No processes.

## D. Verification
On `ab512a2` (build/proofcell): `pnpm check` 84/84 and build, `pnpm e2e` 51/51 with one worker (9.7 min). Against the real server the lead
looked at overview, results, editors, source scan and Juice Shop's project, plate and map: no page errors. Not looked at in the
real application: replay, report downloads, audit log with many entries, kill switch.

## E. Outstanding
The UI list in `OVERNIGHT_TASKS.md`. Seen in the real application with Juice Shop (119 endpoints): endpoint rows are about 140 px tall
because the middleware column wraps, so four fit on a screen, and "Never tested" is centred while the rest is aligned to the top;
the plate is unnamed circles until pointed at; lines of the map run close together; on a phone the last result tabs are cut off.
Fixing an inconclusive run means editing JSON.

## F. Next actions
1. In the worktree: `git merge build/proofcell` (fast-forward). Then task 1, the visible tour of the real application. Start from the
   lead's scripts `.proofcell/drive-final.mjs` and `.proofcell/inspect-editors.mjs` in the project root (selectors that work). Server:
   copy `C:\Projects\cybersec project\.proofcell\server-clean.exe` (built from `52b61b2`, same UI as now) or set another by argument.
2. Task 3 next (large projects); it needs no contract. Task 2 when the lead says the samples API is merged.

## G. Constraints
Own only `ui/`. No API of your own invention; the mock server is for development and tests only. Playwright with one worker (shared
stand-in server), through `overnight/heavy.mjs`. Chrome and Edge are installed; install nothing. Live runs only on `fixtures/*` and Juice Shop's
copy, through Proofcell's sandbox; no login run on Juice Shop. Stop your own servers, delete your own projects.
