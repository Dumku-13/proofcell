# Proofcell

Local tool that security-tests one HTTP endpoint of a Node/Express project the user owns, in a
throwaway Docker sandbox. Read `API.md` (contracts) and `DECISIONS.md` (why) before changing behaviour.

## Layout and owners

| Path | What | Owner session |
|---|---|---|
| `crates/pc-core`, `pc-server`, `pc-store`, `pc-deps`, `pc-scanners`, `fixtures/*-express`, `scripts/`, docs | shared types, API, storage, detectors | lead (`build/proofcell`, project root) |
| `crates/pc-analyzer`, `pc-js`, `pc-sandbox`, `fixtures/engine-*` | endpoints, dependency map, sandbox | engine (`claude/engine-ac21cc`) |
| `ui/` except `ui/src/api/generated` | React app | UI (`claude/ui-51aae2`) |
| `fixtures/try-*` | small apps for trying the product | tester (`claude/tester`) |

`rangeforge/` is an old Python prototype; leave it alone. Change only what you own; ask the owner for
the rest. `pc-core` and `API.md` are the contract: fields are added, never renamed, by the lead only.

## Commands

`cargo` is in `~/.cargo/bin` and `docker` in `C:\Program Files\Docker\Docker\resources\bin`; neither is on
the PATH of a new shell. In Bash: `export PATH="$HOME/.cargo/bin:/c/Program Files/Docker/Docker/resources/bin:$PATH"`.
The project path has a space: quote every path.

| | |
|---|---|
| Fast tests | `cargo test --workspace` |
| Lint, format | `cargo clippy --workspace --all-targets`, `cargo fmt --all` |
| Sandbox tests (Docker) | `cargo test -p pc-sandbox --test docker -- --ignored --test-threads=4` |
| Detector tests (Docker) | `cargo test -p pc-scanners --test dynamic -- --ignored --test-threads=4` |
| Acceptance (Docker) | `cargo build -p pc-server`, then `node scripts/e2e.mjs` and `node scripts/controls.mjs` |
| Accuracy (Docker) | `node fixtures/accuracy.mjs [app...]` compares findings with `fixtures/accuracy.json`; all apps take long |
| Any project | `node scripts/try.mjs <folder> "GET /path"` |
| UI | in `ui/`: `pnpm check`, `pnpm e2e`, `pnpm dev:mock` |
| UI types | `cargo test -p pc-core` writes `ui/src/api/generated`; never edit those by hand |

## Limits that never bend

- Test traffic goes only to sandboxes Proofcell created, which have no internet, LAN or host route.
- Imported projects are read, never changed. Never weaken isolation, limits, clean-up, the audit log or
  the kill switch, also not to make a test pass.
- Results are never made up. "Not tested" never looks like "passed"; stand-ins are labelled as such.
- No evasion, persistence, spreading or post-exploitation.
- Docker shares the host's kernel: never call it a boundary for malware.

## Git and machine

- Work only in your own worktree and branch. Stage explicit paths, never `git add -A`. No `reset --hard`,
  `clean`, stash, branch or worktree deletion, push or deploy. The lead merges.
- Stop processes by the id you started, never by name. No broad Docker clean-up: other projects' databases
  run on this machine.
- 16 GB RAM and little disk: `cargo -j3` at most (a build was stopped for lack of memory), no second target folder. Builds, Docker suites and Playwright
  runs go through `node overnight/heavy.mjs <command>`: at most one build and one other at a time on the whole machine.
- UTF-8 with LF. Files in `.proofcell/` are local scratch and are not committed.

## Sessions

`OVERNIGHT_TASKS.md` holds the queue (lead writes it), `OVERNIGHT_STATUS.md` the overall state, and
`overnight/<role>.md` each worker's log.
