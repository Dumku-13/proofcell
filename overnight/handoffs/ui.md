# Handoff: ui

Written by ui (round 3, second session) on 2026-12-26. Stopped on the lead's word: the usage window was filling.

## Where it stands
Worktree `.claude/worktrees/ui-round-3-d3fd3a`, branch `claude/ui-round-3-d3fd3a`, `build/proofcell` (to ea230bf) merged in.
Done: task 1; task 3 (first run); a result without Semgrep says why, once; the slow map folder test.
Screenshots: `.proofcell/ui-r3/c-before/` (every screen, mock, names end -d 1440, -m 1024, -p 375; taken after task 3).
Phone shots are full page, so the sticky status bar shows in the middle: an artefact of the screenshot.

## Left, not started
**Task 2, every screen** at 1440/1024/375, with the mock and the real server. Known:
- Changes tab asks `/sessions/{id}/diff` with no earlier run: 404 in the console at all three widths. The only console
  message and the only HTTP error seen over all screens; no screen was wider than its window.
- "ResizeObserver loop" notice: `measure` in `DependencyMap.tsx` calls `setPanel` inside the observer. Put it in the
  `requestAnimationFrame` beside the refit.
- On the real Express sample the map puts server.js beside the endpoint, with crossing lines.
- A match in a cut-off inputs column shows only in the tooltip.
- The "Filter endpoints" switcher was photographed (`switcher-*`), not looked at.

**Task 4, accessibility and speed:**
- Enter on a focused box of the map does not open a folder or select it (`onNodeClick` only; read in the code, not
  tried). The table below the map does both by keyboard.
- Large map (282 start-only files), dev server: long tasks of 0.6 to 1.3 s while it opens. Not measured on a build.
- Not measured: Juice Shop's 119 endpoints (mock option `endpoints`). Axe is not run on every screen state.
- A box below the edge of the map is reached only by dragging the map (no wheel zoom, on purpose).

**Real server:** FastAPI screens never run against it (needs a rebuilt `pc-server`); `/api/samples` not tried from the UI
against it; a real Semgrep installation not clicked through (the download is the user's to start).
