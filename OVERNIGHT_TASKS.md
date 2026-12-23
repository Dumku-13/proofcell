# Tasks

The lead edits this file. Workers take the first open task in their list and log in `overnight/<role>.md`.

## Engine

1. **Handler location.** `Endpoint.file` is where a route is registered; for Juice Shop's
   `GET /rest/products/search` that is `server.ts:639` while the handler is in `routes/search.ts`. The lead adds
   `Endpoint.handler_file: Option<String>` and `handler_line: Option<u32>` to `pc-core`; fill them.
2. **"Used by the endpoint" is too wide.** The map for that same endpoint counts `routes/vulnCodeFixes.ts` and
   `routes/vulnCodeSnippet.ts` as used, so their path traversal findings are shown for product search. Find out
   why (`usage.rs`) and fix it without ever dropping a file that is used.
3. **Reused installs.** Deleting a project removes its images and with them the npm layer, so the next import
   installs everything again (Juice Shop: about 60 s to minutes). Keep the layer cache bounded but useful.
4. **pnpm lockfiles** are not read, neither for the install nor for the inventory.
5. **Stale `package-lock.json`:** an installed version that no longer satisfies `package.json` is not noticed.
6. **Errors:** a clean-up error is appended to the app's crash trace, where nobody sees it. Go through the start-up
   failures and make each say what happened and what to do.
7. **Start-up under load:** `controls.mjs` failed once while a release build ran (runs not completed, cause not
   recorded). See whether a slow start is told apart from a hanging app.

## UI

1. **Redesign** by the plan in `overnight/roles/ui.md`: shell and tokens, plate, lanes, then every screen.
2. **Stand-ins are invisible:** show `SandboxInfo.mocked` in the sandbox panel and in the result.
3. **Clean-up errors** must be visible outside the folded crash trace.
4. **Project settings screen** once the lead has merged `PUT /api/projects/{id}/config`.
5. Check it on the real server, not only on the mock.

## Tester

1. Try the release build on varied small Express apps written for it, and on Juice Shop; report wrong, missing and misleading
   results with the exact evidence. Details in `overnight/roles/tester.md`.
2. Regression runs on `build/proofcell` when the lead asks.

## Lead

1. `handler_file` / `handler_line` in `pc-core`; findings point at the handler.
2. `PUT /api/projects/{id}/config`: settings kept by Proofcell, so the user's folder need not change.
3. Juice Shop: endpoints whose sample request is refused (login 401, redirect 406) are mostly inconclusive.
4. Review, merge, full regression, report.
