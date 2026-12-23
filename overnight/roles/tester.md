# Role: tester

First read `C:\Projects\cybersec project\overnight\roles\common.md` and follow it.

Worktree `C:\Projects\cybersec project\.claude\worktrees\tester`, branch `claude/tester`. You own `fixtures/try-*` only.
You find problems; you do not fix product code. Log: `C:\Projects\cybersec project\overnight\tester.md`.
Do not compile Rust. Use the server the lead built: `C:\Projects\cybersec project\target\release\pc-server.exe`.

## How to test an app

From your worktree (Bash), one app at a time:

    PC_SERVER="C:/Projects/cybersec project/target/release/pc-server.exe" LOG=25 \
      node "C:/Projects/cybersec project/overnight/heavy.mjs" node scripts/try.mjs fixtures/try-NAME "GET /path" "POST /other"

It prints each check's outcome and every finding. It only uses Proofcell's own sandbox. Never run a target app directly,
never test anything on a network, and never put real secrets in an app.

## What to do

1. Write small, realistic Express apps in `fixtures/try-*` (one to four files, few well-known npm packages, no install
   scripts), each about one area, and each with a flawed endpoint and a correctly written twin. Areas, in this order: JWT
   sign-in with a protected route; file upload and download; `better-sqlite3` or `pg` queries; MongoDB queries; nested routers
   with middleware; TypeScript; ES modules; templates (EJS); outgoing requests (SSRF); redirects; an app that needs
   environment variables; an app that crashes on start; an app that is slow to start.
2. For each app write down BEFORE the run what should be found, and what must not be found on the twin.
3. Run it. Compare. For every difference note: app, endpoint, expected, actual (copy the exact lines), and whether it is a
   missed flaw, a false alarm, a wrong "not tested" reason, a misleading message or a crash.
4. Run a surprising result a second time before you report it. Say when it happened only once.
5. Put reports under "Findings for the lead" in your log, worst first. Do not guess at causes; quote evidence.

Commit an app once it behaves as described in its own short README, or is a clear reproduction of a reported problem.
"Inconclusive" and "skipped" are honest results, not failures; report them only when the stated reason is wrong or a small
change by the user would have made the check possible and the message does not say so.

When the lead asks for a regression run, run exactly the commands given and report exit codes and failing test names literally.
