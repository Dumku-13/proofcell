# Handoff: scanners

Written by scanners 2 on 2026-12-24.

## A. Project and role
Scanners: `crates/pc-scanners` (static analysis in `src/statics`, live checks in `src/dynamic`, `src/replay.rs`), the sample
apps `fixtures/vuln-express`, `fixtures/fixed-express`, `fixtures/try-*` (each `try-*` has a README with what should be
found) and `fixtures/accuracy.{mjs,json}`. Worktree `.claude/worktrees/scanners`, branch `claude/scanners-2`.

## B. Completed
- Earlier: all detectors, static analysis, replay, sample apps, other values for a refused request (task 1, merged).
- f241320 replay: a 5xx may confirm, never clear (merged).
- c1f5751 task 2 prepared: `fixtures/accuracy.mjs` + `accuracy.json` (64 endpoints, expectations from the sources).
- 6ca9e66 a secret constant only one route reads belongs to that route (try-jwt false attribution).

## C. Current work
None; the task 2 run is the lead's now. Worktree HEAD 2307918 (build/proofcell merged, has the image-removal fix), clean, nothing of mine running.
Lead is "Proofcell lead 4". Never start a real run
with a server or test binary built before 2307918. pc-server and the detector test binary are built from 2307918.
2820 proofcell=1 images (631 dangling) existed before any run of mine (list in job tmp): none of them may disappear.

A pause for lack of memory was lifted (relayed by another session); another program was reported still running then, about 1 GB
RAM free: no builds or Docker suites while memory is that short.

## D. Verification
- 6ca9e66: fmt, clippy -p pc-scanners clean, fast tests 71 + 13 + 6 passed (12 Docker ignored), `accuracy.mjs --self-check` ok.
- 2307918: detector test binary and pc-server built; **no test was run** on it.
- 1046db5 content: live replay of redirect.open, ssti.computed, header.injection reproduced true.
- d97087d content: Docker detector tests 12/12. **Not run on any later commit.** e2e.mjs, controls.mjs, accuracy.mjs not run.
- No Python on this machine: edit with the editor tools.

## E. Outstanding
- Task 2 (run by the lead now): accuracy.mjs, then mend the worst difference. Candidate still open: a 500 caused by the sandbox gives findings on inputs.
- Task 3: check replays over the accuracy run. Without a rule by design or choice (lead agreed for validation.*): canary,
  ssrf.callback, sqli.boolean, nosqli.operator, path.traversal that still answers, validation.missing/malformed/proto, static.
  README sentence sent to the lead.
- Seen in the static scan, not mended: try-jwt `jwt.decode` without verify is not flagged by `static.jwt-not-verified`
  (the file verifies elsewhere); the live check should cover it.
- fixed-express `POST /users/login`: `String()` of `{"name":{"toString":1}}` throws (500 with trace); no check sends it.

## F. Next actions
0. **Lifted by lead 5, 2026-12-24 17:45, on the user's word; replaces 1 and 2 below.** The machine is free again, builds and Docker are allowed, you have the Docker slot first.
   (a) `git merge build/proofcell`, build pc-server and the detector tests. (b) Detector tests (Docker): 12 of 12 expected. (c) `fixtures/accuracy.mjs` on every app, in parts, one
   server at a time, in the background, `--out` into `.proofcell/accuracy/`. Note images before the first run; clean up only what your runs made. (d) Why `authz.role-bypass` stays inconclusive
   on every safe twin of fixed-express, and why the baseline of its `POST /users/login` was inconclusive: a real fault or honest? Mend real faults with a fast test, false or missed
   findings before cosmetic ones; never turn "not tested" into "passed". (e) Repeat the runs a fix touches; report totals (right, missed, false, inconclusive, replays) with the commit.
   Weekly usage is 91%: targeted reads, commit often; at 95% finish, commit and report.
1. **Stay idle: no runs, no new work** (lead 4, 2026-12-24, weekly usage 89%). Lead 4 runs the detector tests and
   accuracy.mjs itself on the final merged commit, and writes only if that shows a wrong finding to mend.
2. Only if asked to mend one: `git merge build/proofcell`, fix it with a fast test, and leave Docker runs to the lead.
   accuracy.json changes only when the source proves an expectation wrong, and the report names it.

## G. Constraints
Own only the paths in A; `pc-core`, server, docs and `scripts/` belong to the lead, the analyzer and sandbox to the engine. Set
`CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=line-tables-only` for every cargo command, `-j3` at most, through
`overnight/heavy.mjs`. Closed, do not work on: the live login check of Juice Shop, and any extension of the live NoSQL
check. No guessing of passwords. Test traffic only to Proofcell's own sandboxes. Results are never made up.
`scanners-78d664` is another session's protected worktree.

---
Take over with: `node "C:/Projects/cybersec project/overnight/team/team.mjs" ack scanners --code 205681 --next "<your first action, in your own words>"`
