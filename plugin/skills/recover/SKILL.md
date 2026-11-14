---
name: recover
description: Recovers a caster project after a usage cut or /login - runs `caster recover` and carries out each action - resume live Agent lanes, relaunch lost ones from their surviving worktree, resume workflows by run ID, fetch or rerun executor runs. Not for ordinary launches, failed gates or rejected slices.
disable-model-invocation: true
---
When not to use: for a normal launch, a red gate or a rejected slice; nothing was cut, so `next` already has the right action.

# Recover

1. Run MCP `recover` (or `caster recover --json`). It returns one action per cut item.
2. Carry out each action with its payload, unchanged:
   - **Agent lane, session alive**: SendMessage to the recorded agent with the payload's message.
   - **Agent lane, session lost** (`relaunch`): the Agent tool with `caster:lane` and the payload's prompt,
     which comes from `caster lane plan <ID> --resume <worktree>` and starts from the surviving work.
   - **Workflow**: the Workflow tool with the payload's `resumeFromRunId`. Restart its cut agents that way;
     never message a workflow agent, because that forks a second live copy writing the same worktree.
   - **Executor run with commits**: `caster executor fetch <name> <ID>`, then review it like a lane.
   - **Executor run without commits**: a fresh `caster run <ID> --executor <name>`, in the background.
3. Run MCP `status` and confirm that each item is building again or has reported.
4. Report to the owner in 5 lines or fewer: what resumed, what was relaunched, what needs a decision.

Never message an agent caster has not recorded; when SendMessage is refused, use the relaunch action.
