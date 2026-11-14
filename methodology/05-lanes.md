# 05. Lanes

**Principle.** Parallel work is safe when each worker has its own tree, its own branch and a contract it cannot drift from. A lane is a disposable agent with one slice, one worktree and one report.

## Rule

- **A lane is an Agent subagent** of type `caster:lane`, running in its own git worktree. Single-slice work always runs as an Agent lane, because an Agent can be resumed after a usage cut; Claude Code Workflows are for chains of slices only ([12](12-resilience.md)).
- **Its prompt comes from `caster lane plan <ID>`**, never from the orchestrator's own words. The prompt names the slice, the brief and its commit, the base commit and any commits to pick.
- **The contract**, in order:
  1. `caster lane setup --id <ID>`, then `git status && git log -3`, then read only the brief;
  2. build;
  3. test through the entry point named in the brief;
  4. commit with `caster lane commit <ID> -m "<summary>"`, which runs the gate;
  5. end with the report.
- **Foreground only.** Every command has a timeout of 600000 ms or less. A gate that takes longer runs as `caster gate run --detach` followed by `caster gate wait --timeout 540`, repeated until it finishes.
- **Scratch goes to `build/<ID>/`**, which is gitignored.
- **A lane never pushes**, never edits STATUS, DECISIONS or protected paths, never leaves its worktree, and never starts another Claude Code session.
- **The report** is the final message, `report_max_lines` (10) lines of `Key: value`:

  ```
  Slice: T1-S2
  Commit: 9c1e2d4
  Accepted: yes
  Changed: src/parser.rs, tests/cli.rs (+212 -18)
  Numbers: p95 41 ms (bar 50); 34 tests
  Deviations: none
  Open: none
  Gate: passed full 3m12s
  ```

- **At most `max_parallel` lanes run at once** (4 by default), and never two whose `touches` overlap.

## How caster enforces it

- The Agent launch hook checks that the brief exists, is committed and lints clean, that no hold is active, and that the budget verdict is not `hold`; a launch without a base gets denied with the exact prompt from `caster lane plan`. It records the pending launch, and SubagentStart records `lane.started`.
- `caster lane setup` runs the project's `[lane] setup` steps, timed, hard-links immutable caches from `link_dirs` and copies `copy_dirs`.
- `caster lane commit` commits with the main root's hooks dir pinned, so a lane's edited copy of the hooks never runs, then confirms a gate record exists for the new tree.
- SubagentStop parses the report into `lane.reported`; a malformed report is blocked once with the expected format (R-LANE-03). `caster lane report <ID> --stdin` records one by hand when needed.
- PreToolUse policy: R-LANE-01 (no background commands), R-LANE-02 (no STATUS or DECISIONS edits), R-LANE-04 (no protected paths), R-PATH-02 (writes only inside the worktree), R-GIT-04 (own branch, no config writes), R-CLAUDE-01 (no sessions), R-GIT-01 (no pushes).
- If plugin agents fail to load, `caster lane plan <ID> --inline` emits a prompt for a general-purpose agent that carries the whole contract; doctor check `AGT002` verifies that the agent types load.
- `caster lane list` shows the lanes; `caster lane clean --merged` removes merged worktrees.

## What it costs when skipped

The origin project ran up to four Claude lanes at once in worktrees ([case study](case-study.md)). Two failures shaped this chapter. A subagent that was stopped never marked itself finished, so a lane without a report looked alive; the report rule and SubagentStop parsing make the end explicit. And when usage limits cut lanes mid-slice, only Agent lanes could be resumed with their context, which is why single slices never run as workflow agents. In one Claude Code release plugin agents failed to load at all, which is why the inline fallback exists.
