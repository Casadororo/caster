# 05. Lanes

**Principle.** Parallel work is safe when each worker has its own tree, its own branch and a contract it cannot drift from. A lane is a disposable agent step with one slice, one worktree and one report.

## Rule

- **A lane is an engine build step** of role `caster:lane`, running as a short `claude -p` session in its own git worktree. The owner's interactive session can also launch Agent lanes and Claude Code Workflows; their recovery stays interactive ([12](12-resilience.md)).
- **Its prompt comes from `caster lane plan <ID>`**, never from another agent's own words. The prompt names the slice, the brief and its commit, the base commit and any commits to pick.
- **The engine prepares the worktree** as `lane/<ID>` under `[engine] worktrees`, runs `caster lane setup --id <ID>`, and only then starts the build step.
- **The contract**, in order:
  1. check `git status && git log -3`, then read only the brief;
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

- **At most `max_parallel` lanes run at once** (4 by default), never two whose `touches` overlap, and `[engine] max_agents` (2 by default) caps all running agent steps. A slice with a step under way gets no second step.

## How caster enforces it

- The step token registers the lane's role, slice and worktree before the agent starts. PreToolUse policy applies R-LANE-01 (no background commands), R-LANE-02 (no STATUS, DECISIONS, review, decision or merge writes), R-LANE-04 (no protected paths), R-PATH-02 (writes only inside the worktree), R-GIT-04 (own branch, no config writes), R-CLAUDE-01 (no sessions) and R-GIT-01 (no pushes).
- `caster lane setup` runs the project's `[lane] setup` steps, timed, hard-links immutable caches from `link_dirs` and copies `copy_dirs`.
- `caster lane commit` commits with the main root's hooks dir pinned, so a lane's edited copy of the hooks never runs, then confirms a gate record exists for the new tree.
- The engine applies the final report through `caster lane report <ID> --stdin`. An interactive lane's SubagentStop hook parses it instead; a malformed report is blocked once with the expected format (R-LANE-03).
- If plugin agents fail to load, `caster lane plan <ID> --inline` emits a prompt for a general-purpose agent that carries the whole contract; doctor check `AGT002` verifies that the agent types load.
- `caster lane list` shows the lanes. The engine removes its own worktree, branch and scratch dir after a clean merge; `caster lane clean --merged` handles interactive lanes.

## What it costs when skipped

The origin project ran up to four Claude lanes at once in worktrees ([case study](case-study.md)). A subagent that was stopped never marked itself finished, so a lane without a report looked alive; the explicit report and step record make the end visible. Usage cuts also showed why recovery needs a surviving worktree and session record rather than a retelling in chat.
