# Build brief: overnight autonomous build

Working name: **Proofcell** (rename freely). Read this whole file, then `PROGRESS.md` if it exists
and resume from there.

## Product

A local-first platform for the owner's own projects and lab: import a repository, map it, pick one
HTTP endpoint, rebuild only what it needs in a temporary isolated sandbox, security-test it, watch
it live, get a report, tear everything down. Separate from the owner's VULN PROBE site.

## Stack

| Part | Choice |
|---|---|
| Core (API, orchestrator, analyzer, scanners) | Rust: Tokio, Axum, sqlx, bollard (Docker), tree-sitter |
| UI | TypeScript, React, Vite, Tailwind, TanStack Query/Router, React Flow, Monaco |
| Storage | SQLite (local file) |
| Sandboxes | Docker |
| White-box rules | Own tree-sitter source-to-sink analysis, plus Semgrep in a container |
| First target stack | Node/Express, JavaScript and TypeScript |

Check current versions and APIs in official docs before using them. If a choice proves unworkable,
pick another and record why in `DECISIONS.md`.

## Scope, in priority order

Each milestone must run end to end before the next starts.

1. **Core slice:** import a local repo, list Express endpoints, pick one, trace its imports, env
   vars and database use, build a sandbox, send test requests, show results, tear down.
2. **UI:** dashboard, repository explorer, component picker, sandbox status, live monitor,
   findings, reports, history.
3. **Security tests:** injection, input validation, authentication, authorization matrix
   (anonymous / user / other user / admin), canary data.
4. **White-box scanner:** taint paths, hard-coded secrets, dangerous calls, weak config; each
   finding with file and line.
5. **Dependency map** (real / mocked / missing) and **reports** (severity, evidence, fix, export).
6. **Extras, only after 1-5 work:** before/after regression diff, replay of a finding, dependency
   CVE check and SBOM (network lookup off by default), FastAPI as a second stack.

AI features are not part of this build.

## Do not

- Test or send traffic to anything outside a sandbox this platform created.
- Add detection evasion, persistence, self-spreading, or post-exploitation tooling.
- Modify an imported repository: work on a copy.
- Fake results. No hard-coded findings, mock dashboards or placeholder data presented as real.
- Push, publish, deploy, or spend money. Do not touch files outside this project folder, except
  build tool caches.

## Sandbox rules

- Runtime network is internal only, with no internet route. Dependency install is a separate
  build step; disable package install scripts where possible.
- Non-root, all capabilities dropped, CPU/memory/process limits, time limit.
- No Docker socket, host folders or real secrets inside a container. Seed with fake data.
- Every run is scope-checked and audit-logged, with a kill switch. Port these ideas from
  `rangeforge/core/` and keep its refusal tests.
- Label all containers, networks and images so cleanup removes only ours.

## UI bar

Professional security-research product, dark by default, dense but readable. Use the
`design-taste-frontend` and `frontend-design` skills. Verify in a real browser at desktop and
mobile widths, including empty, loading and error states.

## Testing

Write tests with the code. Keep small intentionally vulnerable and fixed fixture apps in
`fixtures/`: every detector must fire on the vulnerable one and stay quiet on the fixed one.
Juice Shop is a stretch test. Finish with a full end-to-end run from a clean start.

## How to work unattended

- Lead session owns architecture, contracts, merging and verification.
- First, alone: repo skeleton, `API.md` (HTTP and event contract), shared types, database schema.
  Commit. Only then split work.
- Then split by folder, one owner each: `engine/` (analyzer, sandbox), `scanners/` (black-box and
  white-box), `ui/`. The database stays with the lead. At most 3 at once (16 GB RAM).
- Use linked sessions in separate worktrees; start them early. If they cannot start or stop
  waking you, do the work with subagents instead so the night is not lost.
- Do not stop to ask questions. Choose the sensible option and log it in `DECISIONS.md`.
- If something is blocked (Docker down, install needs admin), log it, keep building everything
  that does not depend on it, and never claim the blocked part works.
- Commit small and often on local branches. Keep `PROGRESS.md` current (done, in progress, next,
  broken) so a restarted session can continue.

## Done means

`README.md` with one command to start it, tests and lint passing, the end-to-end flow verified on
the fixtures, and `MORNING_REPORT.md` saying what works, what was verified and how, what does not
work, and what is next. A smaller product that works beats a larger one that pretends to.
