# Handoff: engine

Written by the lead on 2026-12-24 from the engine's log and Git, because the session stood at 80% of its context with all
its work merged.

## A. Project and role
Engine: `crates/pc-analyzer` (endpoints, inputs, dependency map), `crates/pc-js` (parsing), `crates/pc-sandbox` (images, containers,
clean-up), `fixtures/engine-*`. Worktree `.claude/worktrees/engine-ac21cc`, branch `claude/engine-ac21cc`. The sandbox is the security
boundary of the product. A real app to read and analyze: `C:\Projects\cybersec project\.proofcell\targets\juice-shop`; run it only
through Proofcell, never change it.

## B. Completed
All merged into `build/proofcell`; last own commit `2f23abe`. Handler locations; used/unsure/unused parts of the map; one shared package
layer per set of packages with a bounded cache (`image.rs`: `deps_image`, `app_steps`, `used`, `evict`); pnpm lockfiles; stale lockfiles
stop the build; start-up messages that say what to do; made-up environment values named; multipart fields as inputs; parallel parsing;
two security findings (pnpm memory use, stale base image).

## C. Current work
None. The worktree is clean at `2f23abe`, eleven commits behind `build/proofcell`. No processes.

## D. Verification
On `2f23abe`: sandbox Docker suite 27/27, image Docker tests 7/7, analyzer 89, sandbox unit 15, clippy clean. Not run: the Docker
suites on any later commit; the `yarn.lock` check against a real file.

## E. Outstanding
The engine list in `OVERNIGHT_TASKS.md`, first the image leak. Facts about it, measured on 2026-12-24: 604 unnamed images with label
`proofcell=1`, no children, parents still present; last step `USER node` in 553, `COPY dir in ./` in 45, the sqlite3 `find ... rm` in 6.
Labels: 382 only `proofcell`, 166 with deps and layer, 44 also with base, 12 with base. Docker uses the containerd store (overlayfs
snapshotter). The current classic build (`docker.build_image` without BuildKit) makes one image per step. `controls.mjs` says "deleting the project removes
its 2 images" and passes, because it looks at named ones only.

## F. Next actions
1. In the worktree: `git merge build/proofcell` (fast-forward), then read `app_steps`, `build`, `used`, `evict`, `remove`, `check_size` in
   `crates/pc-sandbox/src/image.rs` and the Docker tests from line 1360 on.
2. Write the failing Docker test for task 1: build, remove, count images by the test's own label including unnamed ones
   (`all: true`). Then fix it.
3. Run the image tests and the sandbox suite, commit, report to the lead, go on with task 2.

## G. Constraints
Own only the paths in A. `pc-core`, `API.md` and the server belong to the lead. Existing unnamed images, the four `proofcell-*`
networks of 2026-12-23 and all other projects' containers and volumes stay. No broad clean-up commands. Isolation, limits, clean-up
and the kill switch are never weakened. Docker suites through `overnight/heavy.mjs`, in parts under nine minutes.
