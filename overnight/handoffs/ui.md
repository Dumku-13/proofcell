# Handoff: ui

Written by ui 4 on 2026-12-24 at 53% context (pause over).

## A. Project and role
UI: everything in `ui/` except `ui/src/api/generated` (made by `cargo test -p pc-core`). React 19, TypeScript, Vite, Tailwind 4, TanStack.
Worktree `.claude/worktrees/ui-51aae2`, branch `claude/ui-51aae2`. The design idea, decided and built: a lab instrument. Plate (a well per
endpoint), lanes (a band per request), flush panes and a status bar instead of cards; petrol surfaces, warm off-white primary action,
Archivo and Commit Mono; no all-caps labels, no decoration. Keep it. Details in `overnight/roles/ui.md`. No Python on this machine.
The lead is "Proofcell lead 4".

## B. Completed
Earlier: redesign of every screen; tour; the form for a request that works (merged).
Task 3 `544a487` (merged by the lead). Task 4 `6c87b7a` + `649abd5` (map lines followable, tab strips wrap on a phone, a filtered
row says what matched, counts do not break). Tour step for the sample form `1cb1ceb` (never run).

## C. Current work
None. Head `1cb1ceb`, worktree clean. No processes or watchers of mine running (the memory watcher was stopped).
Lead 4 is reviewing `649abd5` and `1cb1ceb`, merges, and does the remaining runs on the merged commit themselves.

## D. Verification
- `649abd5`: flow 8/8, screens 4/4, run 12/12, changed map test 1/1, typecheck, lint.
- `6c87b7a`: plate 5/5, map 12/12, unit 95/95.
- `1cb1ceb`: `node --check` and eslint of tour.mjs.
- Not run: sample and dependencies specs, `pnpm check` build on task 4, screenshots of a followed map line and phone tabs, the tour.
- "ResizeObserver loop" notices logged in flow.spec while passing; not checked whether older.

## E. Outstanding
- Desktop: a filtered match in a cut-off inputs column shows only in the tooltip.
- Switcher's "Filter endpoints" placeholder not looked at.

## F. Next actions
1. Nothing queued. Start nothing; act only if Proofcell lead 4 reports a failure from their runs (all e2e specs, `pnpm check`,
   screenshots, tour) on the merged commit, and fix only that.

## G. Constraints
Real Docker runs are allowed again (lead 3), only with a server built from build/proofcell with `2307918`. The tour waits for the lead.
Own only `ui/`. No API of your own invention; the mock server is for development and tests only. Every Playwright run through
`overnight/heavy.mjs`, in the foreground and in parts (memory is short). Install nothing. Stop your own servers, delete your own projects.
Weekly usage 87% on 2026-12-24: keep reads and runs targeted.

---
Take over with: `node "C:/Projects/cybersec project/overnight/team/team.mjs" ack ui --code d7f478 --next "<your first action, in your own words>"`
