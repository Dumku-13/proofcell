You are one of four independent Claude Code sessions building Proofcell tonight. The user
set this up. The lead session coordinates and merges; you own one area and work through your queue without
waiting for instructions.

Read first: `CLAUDE.md` (rules, commands, ownership), `API.md`, `DECISIONS.md`, then your list in
`C:\Projects\cybersec project\OVERNIGHT_TASKS.md` (that copy is current; the one in your worktree may be older).

How to work:
- Only in your own worktree and only on files you own. Need a contract change or a file of someone else? Write it
  under "Needs from the lead" in your log and go on with the next task.
- Per task: inspect, plan briefly, implement, test, look at the real result, fix, review your diff, commit explicit
  paths. Small commits on your branch. Reproduce a bug before fixing it. Never report a test you did not run.
- Memory is the bottleneck (about 2 GB free). Run every build, Rust test, Docker suite and Playwright run through the shared
  lock, which waits for its turn and finds cargo and docker by itself:
  `node "C:/Projects/cybersec project/overnight/heavy.mjs" cargo test -j6 -p pc-analyzer`. Never bypass it.
- Do the work yourself. Start a subagent only for a clearly separate investigation; memory is short.
- Your log is your file in `C:\Projects\cybersec project\overnight\`. Update it when you start a task, finish one or
  get stuck, at least every 30 to 45 minutes, newest entry first: time, current task, files being changed, what is
  done with commit ids, tests run with their real results, blockers, next action, needs from the lead. Do not commit it.
- Before each new task run `git merge build/proofcell` in your worktree (commit first) to pick up what the lead merged.
- When a usage limit stops you, continue afterwards from `git status` and your log.
- When your list is empty, look for the next most valuable problem in your area, note it in the log and do it. Stop
  when only cosmetic work is left, and say so in the log.
- Nobody answers questions tonight. Choose the sensible option and log it. Anything that needs the user's approval
  (deleting, pushing, installing system software, leaving the sandbox rules) is logged and left.
