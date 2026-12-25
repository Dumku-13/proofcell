# Handoff: ui

Written by ui (round 3) on 2026-12-25 at 56% context, 5-hour plan limit at 96% (resets about 01:50 local).

## A. Project and role
UI: everything in `ui/` except `ui/src/api/generated`. Round 3 rules `overnight/roles/round-3.md`, tasks "UI" in `OVERNIGHT_TASKS.md`,
design direction `overnight/roles/ui.md`. Worktree `.claude/worktrees/ui-round-3-d3fd3a`, branch `claude/ui-round-3-d3fd3a`.

## B. Completed
Task 1 (FastAPI as second stack, Semgrep): `6a5364b` + `18ca855`. `build/proofcell` merged in (`8b9d2b3`, no ui changes by that merge).

## C. Current work
None. Head `8b9d2b3`, worktree clean, no uncommitted files, no processes of mine running (mock and pc-server stopped, ports checked).

## D. Verification (on the ui/ content of `18ca855`)
- Passed: `pnpm check` (101 unit tests, build); e2e stack, screens, run (23 tests, axe and phone width included).
- Passed on `6a5364b`, not rerun after `18ca855`: flow, dependencies, sample, map, plate. `18ca855` changes the Semgrep block's layout
  and when a result says "Source not tested".
- Real server (binary of 21:16, its Semgrep a stub): Express sample imported, scan, static-only run, install failure shown; no console errors.
- Not run: FastAPI against the real server (that binary could not import `fixtures/vuln-fastapi`: "`entry` app.main:app is not a file");
  a real Semgrep installation (not clicked through, the image download is the user's to start).
- Screenshots: `.proofcell/ui-r3/before/` and `after/` (names end -d 1440, -m 1024, -p 375; `real-*` are the real server).

## E. Outstanding
- Tasks 2, 3, 4 not started.
- Task 2 ideas seen so far: the Changes tab asks for `/sessions/{id}/diff` with no earlier run and logs a 404; "ResizeObserver loop"
  notices in flow.spec (likely `DependencyMap.tsx` setting state inside its ResizeObserver: wrap in requestAnimationFrame); on the real
  Express sample the map puts server.js beside the endpoint with crossing lines; on a result, the reason and the Semgrep offer both say
  "not installed"; a match in a cut-off inputs column only in the tooltip; the "Filter endpoints" switcher never looked at.
- Task 3: `GET /api/samples` now exists (API.md) and the real server answers it; neither the UI nor the mock uses it yet.

- From lead 8, not yet in the UI or mock: a run without Semgrep has one more check, `static.semgrep` (skipped, or inconclusive if it
  failed), and for FastAPI `static` is then inconclusive with "0 files read". The mock does not emit it, and `SourceNotTested` shows the
  first static note, so on the real server it would say "0 files read" instead of why. Take the `static.semgrep` note first, add it to the mock.
- Lead 8 asked to wait with tasks 2 to 4 until they say to go on (usage is scarce).

## F. Next actions
1. In `ui/dev/mock-server.mjs` add `GET /api/samples` as in API.md, then a `samplesQuery` in `ui/src/api/queries.ts` and offer the
   samples on the empty Overview and on Import (404 or empty list: no offer). Failing browser test first.
2. Task 2, every screen at 1440/1024/375, starting with the list in E. 3. Task 4.
4. After the lead rebuilds `pc-server`, run the FastAPI screens against it.

## G. Constraints
Own only `ui/`. Every Playwright run and build through `node overnight/heavy.mjs`. Vite allows one dev server per project: stop `dev:mock`
before the specs. Stop only your own processes, by id. No installs without cause; downloads are the user's to approve.
`ui/dev/mock-fastapi/` is made-up source the mock only displays (it has a planted shell=True on purpose).
