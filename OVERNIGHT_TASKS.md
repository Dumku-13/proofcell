# Tasks

The lead edits this file. Each role takes the first open task in its list, then the next, by the rules in
`overnight/roles/team.md`. Finished rounds are in `MORNING_REPORT.md` and the Git history.

**Budget:** the weekly usage limit stood at 81% on 2026-12-24 and resets on Tuesday 2026-12-29 at 03:30. Few, valuable tasks;
targeted reads and tests; no exploration for its own sake.

**Now (lead 5, 2026-12-24 17:45):** the user asked to finish the rest with several sessions; what counts is that the sandbox and the
attack tests work well. The machine is free again: builds and Docker are allowed. Weekly usage 91%: from 95% on nothing new is started, so commit often.
Open: engine 2 (no longer parked), scanners 2 and 3, lead 2 and 4. Engine 3 only if budget is left after 2. **UI: nothing; the user takes it up later.**
Docker: scanners first (detector tests, accuracy), engine without Docker until the lead says so.

**Goal of this round:** Proofcell meets the completion criteria at the end of this file, tested on one final commit.

## Engine

1. [x] **Removed images leave a layer behind (disk leak).** 604 untagged images, 6.8 GB; 553 end at `USER node`, the step before
   the last `LABEL` in `app_steps`. Removing the tagged image seems not to remove the unnamed steps below it (containerd
   image store). Reproduce in a Docker test with its own label, then fix: nothing unnamed is left after removing a project's
   images, after pruning old ones, after evicting packages, after a failed or cancelled build. Never touch an image that
   another image or a build in progress needs. **Do not sweep up the 604 that exist**: removing those waits for the user.
   So the fix follows the image being removed, not a search over everything with our label.
2. [ ] **Values an endpoint accepts.** (finding 4 of `.proofcell/preserved/review-a185628.md` first, by the one rule, not form by form; 6 only if small) So that the scanners can form an ordinary request that works: per input, what the source
   says it is compared with or limited to (string constants, `includes` lists, enum and schema validators, numeric use,
   ids in seed data). Contract by the lead: `Param.examples` (see "Lead" 1). A few good values each, never a secret.
3. [parked] **A file only a build makes** (Juice Shop `GET /rest/languages`: `frontend/dist/.../i18n/en.json`): name it in the run, and
   offer it as a placeholder, instead of letting the app answer 500 without a word why.

## Scanners

1. [x] **An ordinary request that works.** `establish` in `dynamic/request.rs` tries each identity with one set of values. When all
   are refused, try a small bounded set of others: `Param.examples`, a number for ids, a plausible email or URL by name; stop at the
   first that gets through and say in the baseline note which one did. Not for sign-in endpoints: no guessing of passwords.
   A refused request must still never lead to "passed".
2. [ ] **Measured accuracy.** (the tool is there: run it on every app in parts, one server at a time, then mend; look first at `fixed-express`: `authz.role-bypass` stays
   open on every safe twin, and the baseline of `POST /users/login` was inconclusive) One command that runs the sample apps (`vuln-express`, `fixed-express`, `try-*`) and compares every
   finding with a written expectation per endpoint: missed, false, right, inconclusive. Keep it affordable (choose apps, reuse
   images). Then mend the worst difference it shows. Known candidates from the tester: a 500 caused by the sandbox gives findings
   on inputs (`/rest/languages`); app-wide static findings attached to a safe twin.
3. [ ] **Replay and evidence:** every live finding replays to the same verdict and its evidence marks the proof. Check over task 2.

## UI

1. [x] **Look at the real application in a visible browser.** `ui/e2e-real/tour.mjs`: starts the real server on a free port with a
   data folder of its own, opens visible Chrome (`channel: "chrome"`, `headless: false`, `slowMo`), goes through import, project,
   endpoint, map, settings, a live run, result, finding, replay, report downloads, history, audit log, kill switch, and takes
   screenshots at desktop and phone width; fails on page errors and unexpected HTTP errors. `--headless` for later use. Then look
   at the pictures and mend what is wrong.
2. [x] **A request that works, without editing JSON.** On the endpoint page and from an inconclusive result: a form for params,
   query, headers and body, filled from the request that was refused, saved by `PUT /api/projects/{id}/samples` (contract by
   the lead, in `API.md`), then "Save and test again".
3. [x] **Large projects.** Endpoint list: one line per row, middleware shortened with the rest on request, so far more than four of
   119 rows fit. Plate: names readable without pointing, plus the same filter as the list. Judge with Juice Shop.
4. [x] **Dependency map of large apps:** lines that can be followed. Phone: it must be visible that more result tabs exist.

## Lead

1. [x] Contracts: `Param.examples` in `pc-core`; `GET`/`PUT`/`DELETE /api/projects/{id}/samples`; `API.md`.
2. [ ] Merge, regression on the merged commit, keep `PROGRESS.md`, `DECISIONS.md`, `OVERNIGHT_STATUS.md` true.
3. [x] Targeted security review of the changes to image removal and samples.
4. [ ] Final regression of every suite on one commit; final report.

## Done means

On one commit, each with evidence: import, endpoint analysis, dependency map, sandbox creation and clean-up (nothing left
behind, images included), static and live scanners, findings with evidence, replay, reports, audit log, kill switch, front
end with the real back end in a visible browser, all suites passed, limits documented, no critical open issue.
