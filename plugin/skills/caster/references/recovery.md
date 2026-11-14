# Recovery after a cut

A usage cut stops agents mid-work. caster records it (`cut` in the ledger) when the session's turn fails,
and treats a lane without a report whose transcript went idle after the cut as cut too.

## After `/login`

1. Read the recovery facts in the session context, or run MCP `recover` (`caster recover --json`).
2. Carry out each action it returns, in order:

| Item | Action |
|---|---|
| Agent lane, its session still alive | SendMessage to the recorded agent with the message in the payload: resume from `git status && git log -3`, same final report |
| Agent lane, session lost | `relaunch`: launch `caster:lane` with the payload's prompt (from `caster lane plan <ID> --resume <worktree>`), unchanged |
| Workflow | the Workflow tool with the payload's `resumeFromRunId`; its agents restart from zero |
| Executor run with commits | `caster executor fetch <name> <ID>`, then review it like a lane |
| Executor run without commits | a fresh `caster run <ID> --executor <name>` in the background |

3. Report to the owner what resumed, what was relaunched and what needs a decision.

## Never

- Never SendMessage a workflow agent: it forks a second live copy that writes the same worktree.
- Never SendMessage an agent caster has not recorded; use the relaunch action instead.
- Never start a lane over a surviving worktree by hand; the relaunch prompt points at it, so committed and
  uncommitted work carry over.

## Stalls

- `stalled` lanes: `next` proposes `check_stalled`. Ask `caster:digest` to read the lane's last transcript
  lines before deciding to resume or relaunch.
- `run_dead` executor runs: `next` proposes `check_run`; `recover` offers a fetch or a fresh run.
