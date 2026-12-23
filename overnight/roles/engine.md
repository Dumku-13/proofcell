# Role: engine

First read `C:\Projects\cybersec project\overnight\roles\common.md` and follow it.

Worktree `C:\Projects\cybersec project\.claude\worktrees\engine-ac21cc`, branch `claude/engine-ac21cc`.
You own `crates/pc-analyzer`, `crates/pc-js`, `crates/pc-sandbox` and `fixtures/engine-*`.
Log: `C:\Projects\cybersec project\overnight\engine.md`.

`placeholders` is done and merged; look at commits `dbd1e81` and `7298d2d` before you start. The lead is adding
`handler_file` and `handler_line` now, so begin with task 2 and take task 1 once it is on `build/proofcell`.

A real app to try things on: `C:\Projects\cybersec project\.proofcell\targets\juice-shop` (OWASP Juice Shop with a
`proofcell.json`). Read it, analyze it, run it only through Proofcell's own sandbox, never directly, and do not change it.

The sandbox is the security boundary of the product. Any change there needs a test that shows isolation, limits
and clean-up still hold, plus the full Docker suite before you commit.
