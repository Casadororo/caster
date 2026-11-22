# Recovering from a cut

A usage limit, a lost process or a crash stops work in the middle. Recovery reads what was recorded and resumes from it; nobody has to remember what was running. The rules are in [Resilience](../methodology/12-resilience.md).

## Engine steps

Every engine step has a JSON record under the ops dir. It holds the session ID, pid and process start time, worktree, stream path, state, recovery count and result. Worktrees and branches survive the engine.

After a crash or reboot, **Resume engine…** in the app or `caster engine start` in your terminal starts recovery:

| Recorded state | What the engine does |
|---|---|
| agent process still alive, with matching start time | follows its JSONL stream again |
| process gone, final result already in the stream | applies that result |
| process lost without a result | resumes the session once; a second loss fails the step |
| cancelled by Stop | resumes on the next start without counting as a recovery |
| mechanical step interrupted | fails the step; the next `next` derives what remains |

A pid without its matching start time is never followed or killed: it may belong to another process. Before a resume, the engine marks the stream so an older result cannot be applied to the new run.

## Stalls and usage limits

No stream line for `lane.stall_min` kills the agent's process tree and resumes it once with “Continue where you stopped.” A second stall fails the step.

A confirmed usage-limit error instead marks the step `limited`. The engine holds new agent steps until the reset while mechanical steps continue. The cut session resumes automatically after the reset, up to five cuts. `caster engine status` and the Engine panel show the hold and its reset. Starting the engine again clears a persisted limit hold when the owner chooses.

## Questions after a crash

A step whose last turn ended `Status: waiting on Q<n>` remains `waiting_owner`, even when the engine only reads that ending after a restart. Once its questions are answered, the engine resumes it with the answers. **Send answers…** releases it immediately and applies defaults where needed.

## Interactive lanes and workflows

For work launched in the owner's own Claude Code session rather than by the engine, run:

```sh
caster recover
```

or `/caster:recover`, or the MCP `recover` tool. It returns one action per cut item:

| Cut item | Action |
|---|---|
| Agent lane, session still alive | SendMessage the recorded payload: inspect the worktree and continue from the brief |
| Agent lane, session lost | launch `caster:lane` with the unchanged relaunch prompt from `caster lane plan <ID> --resume <worktree>` |
| Workflow | resume with its recorded `resumeFromRunId`; its agents restart from zero |

Never message a workflow agent: that forks a second live copy writing the same worktree. Never message an unknown agent or start manually over a surviving worktree; use the recorded relaunch payload.

## Diagnose and report

```sh
caster measure forks <TRANSCRIPT>
caster report --out build/report.txt
```

`measure forks` diagnoses past fork incidents. `report` writes a redacted support bundle with versions, effective config, doctor findings and recent ledger lines, never credentials or transcripts.

Hook failures fail closed for engine steps and subagents. The git hooks, merge gate and remote remain as backstops, so a degraded hook never lets ungated work reach the integration branch.
