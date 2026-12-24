# Tasks

The lead edits this file. Workers take the first open task in their list and log in `overnight/<role>.md`.

## Engine

All done and merged, with system variables (`HOME`, `PATH`) left alone and two findings of the security review.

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
   From the tester: `did not listen within 30 s` does not say whether the app was slow or hanging (`fixtures/try-slow-start`).
   When Proofcell invents values for environment variables, the run should say which ones (`fixtures/try-env`).
8. **File uploads.** Endpoints that take a multipart file are reported as having no input. Recognise the usual upload
   middleware and list its fields as inputs. Needs a new input location: ask the lead when you start.

## UI

All done and merged, with a pass over real results.

1. **Redesign** by the plan in `overnight/roles/ui.md`: shell and tokens, plate, lanes, then every screen.
2. **Stand-ins are invisible:** show `SandboxInfo.mocked` in the sandbox panel and in the result.
3. **Clean-up errors** must be visible outside the folded crash trace.
4. **Project settings screen** on `/api/projects/{id}/settings` (merged).
5. Check it on the real server, not only on the mock.

## Tester

1. Try the release build on varied small Express apps written for it, and on Juice Shop; report wrong, missing and misleading
   results with the exact evidence. Details in `overnight/roles/tester.md`.
2. Regression runs on `build/proofcell` when the lead asks.

## Lead

- [x] `handler_file` / `handler_line` in `pc-core`; findings point at the handler once the engine fills them.
- [x] `/api/projects/{id}/settings`: settings kept by Proofcell, so the user's folder need not change.
- [x] `Session.warnings`; clearer reasons for inconclusive checks; fewer false "needs no credentials".
- [x] Source scan: helpers declared inside a function such as `main()` are followed (tester, area 3).
- [x] Source findings in a shared helper belong to the routes whose input gets there.
- [x] Source scan understands a redirect check kept in a constant; both checks know that `/\host` leaves the site.
- [x] An endpoint that only takes a file upload should say so instead of "no input".
- [x] Review, merge, full regression, report.
