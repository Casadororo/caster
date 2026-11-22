---
name: recover
description: Recovers work after a usage cut or /login - runs `caster recover` for interactive Agent and Workflow lanes, and checks engine steps after an interrupted engine. Not for ordinary launches, failed gates or rejected slices.
disable-model-invocation: true
---
When not to use: for a normal launch, a red gate or a rejected slice; nothing was cut, so `next` already has the right action.

# Recover

The engine recovers its own steps after the owner starts it again: it follows a live process by pid and start time, applies a result already written, or resumes a lost agent once. A stop leaves agent steps resumable. Use `caster engine status` and the app's Agents screen to inspect them; do not start a second copy of an engine step.

For lanes launched interactively rather than by the engine:

1. Run MCP `recover` (or `caster recover --json`). It returns one action per cut item.
2. Carry out each action with its payload, unchanged:
   - **Agent lane, session alive**: SendMessage to the recorded agent with the payload's message.
   - **Agent lane, session lost** (`relaunch`): the Agent tool with `caster:lane` and the payload's prompt, which comes from `caster lane plan <ID> --resume <worktree>` and starts from the surviving work.
   - **Workflow**: the Workflow tool with the payload's `resumeFromRunId`. Restart its cut agents that way; never message a workflow agent, because that forks a second live copy writing the same worktree.
3. Run MCP `status` and confirm that each item is building again or has reported.
4. Report to the owner in 5 lines or fewer: what resumed, what was relaunched, what needs a decision.

Never message an agent caster has not recorded; when SendMessage is refused, use the relaunch action.
