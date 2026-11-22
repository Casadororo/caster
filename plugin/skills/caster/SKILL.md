---
name: caster
description: Routes work in a repository run with caster (a caster.toml at its root) - read project state with the MCP status and next tools or `caster status --card --json`, pick the agent or command for each job, and keep the main session's context small. Use when asked what to do next, how a slice stands, or how to brief, launch, review, merge, push or recover in a caster project. Not for repositories without caster.toml, general coding questions, or work inside a lane or review.
---
When not to use: outside a caster project, inside a lane, reviewer or other subagent (each follows its own contract), or for ordinary coding questions.

# caster

The engine runs the project's loop: it reads `next`, performs mechanical steps itself and starts a short agent step only for reasoning. The owner's interactive session can inspect the same state, use the plugin's agents and prepare owner decisions. caster derives every state from git, an append-only ledger and review records, so read state from caster, never from memory or prose.

## Read state, never raw material

- Start with the MCP `status` tool (the StatusCard, 1,500 characters or fewer), then `next`: ranked actions, each with a ready `do` payload. Without the MCP tools, `caster status --card --json` and `caster next --json`.
- One slice in detail: MCP `slice` or `caster slice explain <ID> --json` (the evidence behind its stage).
- Never read diffs, logs or long documents in this session. Hand one item to `caster:digest`; it answers in 10 lines or fewer with `file:line`.
- Every command takes `--json`, and agents should use it. Exit codes: 0 ok, 3 refused by policy, 4 not found, 5 precondition not met, 6 owner action required, 7 provider unavailable, 10 findings.

## Job, agent, command

| Job | Who | How |
|---|---|---|
| Inspect the loop | engine | `caster engine status`; the owner starts or stops it in the app |
| Plan a slice | engine plan step | the planner returns slices; the engine applies `caster slice new <ID> --title "<title>" --commit` |
| Write a brief | engine brief step | `caster:brief-writer` returns the text; the engine lints and commits it |
| Build a lane | engine build step | `caster:lane` gets the prompt printed by `caster lane plan <ID>`, unchanged |
| Run a chain of slices | Workflow tool | the script from `caster workflow render lanes --ids <ID>...` in the owner's session |
| Review a slice | engine review step | `caster:reviewer` gets the exact text of `caster review packet <ID>` |
| Decide findings | engine decide step | `caster:decider` returns decisions; the engine records them |
| Merge a slice | engine | `caster merge stage <ID>`, then `caster merge finish <ID>` when no fix step is needed |
| Fix decided findings | engine fix step | `caster:fixer` gets the FIX items and the lane worktree |
| Push | engine | `caster push`, the only route to the remote |
| Ask the owner | an engine step or the owner's session | MCP `ask_add` with a default, then keep working on that default |
| Notes and owner summaries | `caster:scribe` | the facts to write up, and the owner's language |
| After a cut in the owner's session | `/caster:recover` | the actions of `caster recover` |

## Hygiene card

- Read the top `next` action and its `do` payload; the engine executes the loop, while the owner's session may inspect or handle work the engine leaves to the owner.
- Nothing new starts while a hold is active (MCP `owner_state`). Mechanical steps still obey the engine's hold rules.
- Foreground commands only, with a timeout of 600000 ms or less.
- Never SendMessage a workflow agent (it forks a second live copy) or an agent caster has not recorded.
- Never run owner commands (hold, go, signoff, ask answer, allow-protected, attest-private): they are the owner's, typed by the owner or confirmed in the app.
- Report to the owner in 5 lines or fewer, in the owner's language.

## References

Load one only when the job needs it:

- [references/lifecycle.md](references/lifecycle.md): stages and flags, a slice from plan to sign-off.
- [references/owner.md](references/owner.md): owner acts, holds, questions and gates.
- [references/economy.md](references/economy.md): budget verdicts, quota, pace and cost.
- [references/recovery.md](references/recovery.md): cuts, resumes and relaunches.
- [references/commands.md](references/commands.md): the commands, their effects and their refusals.
