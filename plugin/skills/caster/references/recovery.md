# Recovery after a cut

The engine keeps one record per step under the ops dir, with its session, pid, process start time, stream and recovery count. That record, not anyone's memory, drives recovery.

## Engine steps

- After the owner starts an interrupted engine, a live agent process is followed from its JSONL stream.
- A result already written is applied. A lost agent resumes once in its session; a second loss fails the step.
- A step cancelled by Stop stays resumable and resumes on the next start without spending its one recovery.
- A step cut by a usage limit becomes `limited`. Mechanical work continues; agent work resumes after the reset. Start the engine again to clear a persisted limit hold.
- A mechanical step interrupted midway fails, and the next `next` derives what remains.

## Interactive lanes

For lanes the owner's session launched outside the engine, run MCP `recover` (`caster recover --json`) and carry out each payload unchanged:

| Item | Action |
|---|---|
| Agent lane, its session still alive | SendMessage to the recorded agent with the message in the payload |
| Agent lane, session lost | `relaunch`: launch `caster:lane` with the prompt from `caster lane plan <ID> --resume <worktree>`, unchanged |
| Workflow | the Workflow tool with the payload's `resumeFromRunId`; its agents restart from zero |

Never SendMessage a workflow agent or an agent caster has not recorded. Never start a lane over a surviving worktree by hand; the relaunch prompt points at it, so committed and uncommitted work carry over.

## Stalls

An engine step with no stream line for `lane.stall_min` is killed and resumed once; a second stall fails it. For an interactive lane, `next` proposes `check_stalled`. Ask `caster:digest` to read its last transcript lines before deciding to resume or relaunch.
