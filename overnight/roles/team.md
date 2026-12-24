# Rules for every session of the Proofcell team

Proofcell is a local tool that security-tests one HTTP endpoint of a Node/Express project the user owns, in a throwaway
Docker sandbox. Rust backend (`crates/`), React UI (`ui/`). `CLAUDE.md` holds the rules, commands and limits and always
applies; `API.md` the contracts; `DECISIONS.md` the reasons. Read what your task needs, not everything.

## Team

| Role | Worktree and branch | Owns |
|---|---|---|
| lead | project root, `build/proofcell` | architecture, tasks, `pc-core`, `pc-server`, `pc-store`, `pc-deps`, `scripts/`, docs, merging, regression |
| engine | `.claude/worktrees/engine-ac21cc`, `claude/engine-ac21cc` | `pc-analyzer`, `pc-js`, `pc-sandbox`, `fixtures/engine-*` |
| scanners | `.claude/worktrees/scanners`, `claude/scanners-2` | `pc-scanners`, `fixtures/*-express`, `fixtures/try-*` |
| ui | `.claude/worktrees/ui-51aae2`, `claude/ui-51aae2` | `ui/` except `ui/src/api/generated` |

`.claude/worktrees/scanners-78d664` and `tester` are kept as they are: nobody works in them. Need a change in someone
else's area or a contract? Ask its owner with SendMessage (names: `team.mjs status`), and go on with something else.

## Work

- Your list is in `C:\Projects\cybersec project\OVERNIGHT_TASKS.md` (that copy is current). Take the first open task of
  your role, then the next, without waiting. List empty: look for the next most valuable problem in your area by using the
  product, tell the lead what you picked, and do it. No busywork: if only cosmetic things are left, say so and stop.
- Per task: reproduce or inspect, plan briefly, implement, test, look at the real result, review your diff, commit explicit
  paths on your branch, then tell the lead with SendMessage: commit, what changed, tests with real results, what is not
  covered. Before a new task commit, then `git merge build/proofcell`.
- Say of each check: passed, failed, inconclusive, skipped or not run, and on which commit. An old result proves nothing
  about a new commit. Never report a test you did not run.
- Builds, Rust tests, Docker suites and Playwright runs only through
  `node "C:/Projects/cybersec project/overnight/heavy.mjs" cargo test -j3 -p pc-analyzer`; it waits for its turn. Memory is
  short (about 2 GB). Docker suites with cargo take both slots, so that no other Docker run is beside them:
  `heavy.mjs node heavy.mjs cargo test ... -- --ignored` (full paths). `-j3` at most, one browser at a time, close what you open. Targeted tests first, the whole suite once
  before you report. Runs of more than nine minutes: split them or run them in the background.
- Do the work yourself; a subagent only for a clearly separate investigation.
- Nobody answers questions. Choose the sensible option and note it. Deleting anything you did not create, pushing,
  deploying, installing system software, changing permissions or leaving the sandbox rules needs the user: note it, leave it.
- The live login check of Juice Shop is closed: no work on it, and no extension of the live NoSQL check.

## Handoff

`C:\Projects\cybersec project\overnight\handoffs\<role>.md` is all your successor has. Keep it true while you work: after
each commit and at least every 45 minutes. Sections, with these headings:

    ## A. Project and role          what matters for this role, where things are
    ## B. Completed                 features, commits, bugs fixed (short; older work in one line)
    ## C. Current work              the exact task, its state, uncommitted files, processes still running
    ## D. Verification              command, commit, result; what failed; what was not run
    ## E. Outstanding               tasks, known bugs, debt, integration issues
    ## F. Next actions              numbered; the first one so exact that it can be done at once
    ## G. Constraints               ownership, what not to touch, dependencies on others

Name the current commit of your worktree and every uncommitted file. Rewrite sections; do not pile up a diary.

## Context limit

Your status line shows how full your context is, and a hook tells you. At 50%: no new large task. At 55%: pause safely,
commit, complete the handoff, run `node "C:/Projects/cybersec project/overnight/team/team.mjs" ready <role>`, end your turn.
A watcher starts your successor, which takes over with the `ack` line at the end of the handoff; only then are you stopped.
Your conversation is kept. Never start a session yourself. Print little: `| tail`, targeted reads, no whole logs.

A usage limit is something else: a new session does not lift it. When it stops you, go on afterwards from `git status` and
your handoff. Do not start duplicates.
