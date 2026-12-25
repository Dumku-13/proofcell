# Handoff: scanners

Written 2026-12-26 by the scanners specialist (round 3, FastAPI live checks). The round-2 handoff is in git history.

## A. Project and role
Scanners: `crates/pc-scanners`, the sample apps `fixtures/{vuln,fixed}-{express,fastapi}`, `fixtures/try-*`,
`fixtures/accuracy.{mjs,json}`. Worktree `.claude/worktrees/scanners-semgrep-b74bf5`, branch `claude/scanners-semgrep-b74bf5`,
build folder `.claude/worktrees/scanners/target`.

## B. Completed
- e56742b `Param.form`: urlencoded (multipart with a file) in every request.
- 1584a02 Python database syntax errors and tracebacks as evidence; replay counts 422 as refused for path traversal.
- 035adfc both FastAPI apps in `accuracy.json`; 12 + 1 FastAPI Docker tests in `tests/dynamic.rs` (`tests/common/relay.py`).
- 41e8984 `static.jwt-not-verified` per function; crashes the sandbox causes are inconclusive, not an input's finding.
- 8915d18 + 9124e67 a weak JWT check in a middleware goes to the routes that run it only where certain;
  `vuln-express` expectations include Semgrep's two rule ids.
- build/proofcell merged (71380b6, 8743048).

## C. Current work
Nothing open. All on `9124e67` (build/proofcell 768e3d1 merged); this file is the only later change.

## D. Verification (2026-12-26, on 9124e67)
- Fast tests 121 passed, 29 ignored; `cargo clippy -p pc-scanners --all-targets` and `cargo fmt --all --check` clean.
- Docker: detector suite 25/25, Semgrep suite 4/4.
- `accuracy.mjs vuln-express try-jwt vuln-fastapi fixed-fastapi fixed-express`: 54 endpoints, 50 right, 1 source only
  (the secret in try-jwt `/login`), 5 safe twins inconclusive as their notes say, 0 false, 0 missed; replays 24
  confirmed, 8 not judged, 0 said gone; nothing left behind.
- Not run: e2e.mjs, controls.mjs, the other try-* apps, the workspace tests of other crates.

## E. Outstanding
- `pickle` / `yaml.load`: no live check. A proof would be a deserialization gadget and needs to know the app's
  encoding; left to the source scan (Semgrep; our own source scan reads JavaScript only).
- `POST /users/login` on vuln-fastapi gives many inconclusive checks by design: its sample pin is wrong so that
  `nosqli.operator` can show a refusal turning into a success. Same as vuln-express.
- `GET /users/profile` on vuln-fastapi stays inconclusive for three checks: the server (h11) cannot write CR/LF, NUL or a
  trailing space into the `set-cookie` header and closes the connection. No reply proves nothing.
- The source scan's middleware attribution is deliberately narrow: a second definition, any other use, a member use
  (`auth.check`) or an unread file leaves the finding with the project, so it shows on safe routes of that file too.
  A finding only Semgrep reports is attributed as before.
- `try-jwt` `POST /v2/login`: `sqli.boolean` was inconclusive in one run and passed in the next (not looked into).
- A helper that only `jwt.decode`s a token another function has verified is now reported (unless it asks for
  `complete: true`).

## F. Next actions
1. Nothing open. The lead merges `claude/scanners-semgrep-b74bf5`.

## G. Constraints
As in `overnight/roles/round-3.md`. Closed: the live login check of Juice Shop, any extension of the live NoSQL check.
