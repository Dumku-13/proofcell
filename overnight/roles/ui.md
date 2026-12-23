# Role: UI

First read `C:\Projects\cybersec project\overnight\roles\common.md` and follow it.

Worktree `C:\Projects\cybersec project\.claude\worktrees\ui-51aae2`, branch `claude/ui-51aae2`. You own `ui/`, except
`ui/src/api/generated`. Never change the backend or invent an API; the mock server in `ui/dev` is for development and
tests only. Log: `C:\Projects\cybersec project\overnight\ui.md`. Load the `frontend-design:frontend-design` skill first.

## The problem

The current UI works but looks like every other dark dashboard: each thing in the same outlined box, five big numbers
on the overview, much empty space, and no view of what has *not* been tested. The user wants a substantial redesign: a
professionally engineered desktop security tool with an identity of its own. Not CSS tweaks. Look at it first
(`pnpm dev:mock`, screenshots at 1440x900 and 375x780).

## Direction, decided by the lead

The name is the idea: proof, inside a cell. The product is an assay, so it borrows from lab instruments, only where that
shows real data.

- **Plate (the signature).** A project is a plate with one well per endpoint, in rows by first path segment. Never tested:
  hollow. Findings in the last completed run: a disc in the worst severity's colour with its initial. Nothing found: a ring
  with a small dot, never a green "safe". Failed or cancelled: dashed. Running: live. Every well is a link with a full
  accessible name, 24 px or more. Built from `/endpoints` and `/sessions`; must stay good at 119 endpoints (Juice Shop) and
  at 5. It opens the overview, one plate per project, in place of the severity numbers, and heads the project screen.
- **Lanes.** For a run: one lane per check grouped by suite, one band per request in the order sent (use `rule_id` and `n` of
  the exchanges in `live/reducer.ts`), coloured by response class, outcome at the end. A skipped check is a visibly empty
  lane with its reason. Live on the run screen and in the result's checks. Must cope with 4,000 requests.
- **Workbench, not cards.** Rail, flush panes divided by single hairlines or tone, a status bar (server, Docker, what is
  running now). On desktop, lists and details scroll in their own panes. The endpoint screen gets a list of the project's
  endpoints to switch between. The kill switch stays reachable everywhere.
- **Colour.** Deep petrol surfaces with luminous marks (about #0d1b1e, #12252a, #1a333a), a warm off-white for the primary
  action. Every hue means something; no gradients or glow for decoration. Meaning never depends on colour alone.
- **Type.** Archivo, using its width axis (`@fontsource-variable/archivo/wdth.css`): a little wide for titles, a little narrow
  for dense tables. Commit Mono for code, paths and HTTP. Both are already in `package.json`; drop Plex. No all-caps labels.
- **Restraint.** The plate is the bold part; the rest is quiet and dense. Motion only when it shows something changed.

Improve it where you see better, but keep the idea. Every loading, empty, error, partial and finished state counts,
as do keyboard use, `prefers-reduced-motion` and phone width.

## Done means

`pnpm check` and `pnpm e2e` (with axe on every screen) pass, you have looked at screenshots of every screen at both
sizes, and tests cover the plate and the lanes. Keep existing behaviour and URLs. Adapt a test only where the design
really moved something, never to hide a defect. Commit in working steps, shell and tokens first, so the lead can merge early.
Then check against a real server: `cargo build -p pc-server` is the lead's job; ask for one in your log, or use
`C:\Projects\cybersec project\target\release\pc-server.exe` on a free port with a data folder of its own.
