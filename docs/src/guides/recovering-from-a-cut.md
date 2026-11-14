# Recovering from a cut

A usage limit, a lost session or a crash stops work in the middle. Recovery reads what was recorded when it happened and resumes from it; nobody has to remember what was running. The rules are in [Resilience](../methodology/12-resilience.md).

## What is recorded

- When a session stops on a usage limit or an error, the StopFailure hook records a `cut` in the ledger, with the error class and the lanes that were running. That record is the recovery anchor.
- Every lane launch, start and report is in the ledger and in `lanes.json`, with the lane's kind (`agent` or `workflow`) and its worktree.
- Executor runs hold a lock and write their stream and summary to the ops dir.

If StopFailure did not fire (for example for a subagent's own cut), `caster recover` still treats a lane as cut when it has no report and its transcript went idle after the last cut or rate-limit error.

## After the limit resets

1. Log in again (`/login` in the orchestrator's session).
2. On resume, the SessionStart hook states the recovery facts to the orchestrator: what was cut and when. If a hold is active it says so too; a cut and a new day are never a go.
3. Run the recovery:

   ```sh
   caster recover
   ```

   or `/caster:recover`, or the MCP `recover` tool. It returns one action per cut item, each with a ready payload.

## The actions

| Cut item | Action | Payload |
|---|---|---|
| Agent lane, its session still alive | resume it | a SendMessage to the lane: run `git status && git log -3` in your worktree, continue from the brief, same final report |
| Agent lane, session lost (a new orchestrator session, or a target nobody recorded) | relaunch | a new `caster:lane` whose prompt comes from `caster lane plan <ID> --resume <worktree>`, starting from the surviving committed and uncommitted work |
| Workflow | resume by run | the Workflow tool with `resumeFromRunId`; its agents restart from zero |
| Executor run with commits on its branch | fetch | `caster executor fetch <N> <ID>` |
| Executor run without commits | run again | `caster run <ID> --executor <N>` |

The orchestrator does the actions in order. `caster next` also lists cut lanes until they are resumed or relaunched, and the `cut` flag stays on the slice until a report arrives.

## Never message a workflow agent

A SendMessage to an agent that a Workflow started does not resume it: it forks a second live copy that writes into the same worktree as the first. The SendMessage guard allows messages only to recorded Agent lanes and known sessions (R-WF-01):

- to a workflow agent: denied, "forks a second live copy; use resumeFromRunId";
- to anything else unknown: denied, "not a recorded caster agent; use the relaunch action of `recover`".

This is why single slices always run as Agent lanes, which can be resumed with what they know, and Workflows are kept for chains of slices. Workflows rendered by `caster workflow render` never commit, push or message, and start with a step that stops them on a hold or a failing brief (R-WF-02).

## Diagnose a past fork

```sh
caster measure forks <TRANSCRIPT>
```

reads an orchestrator transcript and reports the forked agents it finds. Use it after the fact, to see whether a fork happened.

## When a tool itself fails

Hook handlers fail safe. An internal error denies the tool call for a subagent and degrades to an allow with a warning ("caster guard degraded") for the orchestrator and interactive sessions. The git hooks, the merge gate and the remote stay in place as backstops, so a degraded hook never lets ungated work reach the integration branch.

`caster report --out build/report.txt` writes a redacted support bundle (versions, effective config, doctor report, recent ledger lines without prompt text, the hooks error log) for a bug report. It never includes credentials or transcripts.
