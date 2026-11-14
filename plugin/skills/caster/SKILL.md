---
name: caster
description: Routes work in a repository run with caster (a caster.toml at its root) - read project state with the MCP status and next tools or `caster status --card --json`, pick the agent or command for each job, and keep the main session's context small. Use when asked what to do next, how a slice stands, or how to brief, launch, review, merge, push or recover in a caster project. Not for repositories without caster.toml, general coding questions, or work inside a lane or review.
---
When not to use: outside a caster project, inside a lane, reviewer or other subagent (each follows its own contract), or for ordinary coding questions.

# caster

This repository is run by a team: an owner who decides, one orchestrator that decides and delegates, lanes
that build one slice each in their own worktree, blind reviewers, and one merger at a time. caster derives
every state from git, an append-only ledger and review records, so you read state from caster, never from
memory or prose.

## Read state, never raw material

- Start with the MCP `status` tool (the StatusCard, 1,500 characters or fewer), then `next`: ranked actions,
  each with a ready `do` payload. Without the MCP tools, `caster status --card --json` and `caster next --json`.
- One slice in detail: MCP `slice` or `caster slice explain <ID> --json` (the evidence behind its stage).
- Never read diffs, logs or long documents in this session. Hand one item to `caster:digest`; it answers in
  10 lines or fewer with `file:line`.
- Every command takes `--json`, and agents should use it. Exit codes: 0 ok, 3 refused by policy, 4 not found,
  5 precondition not met, 6 owner action required, 7 provider unavailable, 10 findings.

## Job, agent, command

| Job | Who | How |
|---|---|---|
| Plan a slice | orchestrator | `caster slice new <ID> --title "<title>" --commit` |
| Write a brief | `caster:brief-writer` | prompt `Brief <ID>.`; then `caster brief commit <ID> -m "<summary>"` |
| Launch a lane | `caster:lane` | the prompt printed by `caster lane plan <ID>`, unchanged |
| Run a chain of slices | Workflow tool | the script from `caster workflow render lanes --ids <ID>...` |
| Review a slice | `caster:reviewer` | the exact text of `caster review packet <ID>` as the prompt |
| Decide findings | orchestrator | `caster review decide <ID> <N> fix\|no-change\|later --reason "<why>"` |
| Merge a slice | `caster:merger` | the `do` payload of the `merge` action from `next` |
| Fix decided findings | `caster:fixer` | the FIX items, verbatim, and the worktree to work in |
| Push | orchestrator | `caster push`, the only route to the remote |
| Ask the owner | orchestrator | MCP `ask_add` with a default, then keep working on that default |
| Notes and owner summaries | `caster:scribe` | the facts to write up, and the owner's language |
| Route to a secondary executor | `/caster:executor` | a narrow slice with a known cause |
| After a usage cut or `/login` | `/caster:recover` | the actions of `caster recover` |

## Hygiene card

- Take the top `next` action and copy its `do` payload as is; do not compose prompts or commands yourself.
- Nothing new starts while a hold is active (MCP `owner_state`). Finished work may still merge.
- Foreground commands only, with a timeout of 600000 ms or less. The one background command is the
  orchestrator's `caster run`, started with the Bash tool's `run_in_background`.
- Never SendMessage a workflow agent (it forks a second live copy) or an agent caster has not recorded.
- Merge every ready slice, then push once.
- Never run owner commands (hold, go, signoff, ask answer, allow-protected, attest-private): they are the
  owner's, typed by the owner.
- Report to the owner in 5 lines or fewer, in the owner's language.

## References

Load one only when the job needs it:

- [references/lifecycle.md](references/lifecycle.md): stages and flags, a slice from plan to sign-off.
- [references/owner.md](references/owner.md): owner acts, holds, questions and gates.
- [references/economy.md](references/economy.md): budget verdicts, quota, pace and cost.
- [references/recovery.md](references/recovery.md): cuts, resumes and relaunches.
- [references/executors.md](references/executors.md): routing a slice to a secondary executor.
- [references/commands.md](references/commands.md): the commands, their effects and their refusals.
