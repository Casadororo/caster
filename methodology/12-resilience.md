# 12. Resilience

**Principle.** Usage cuts, lost sessions and crashed tools are normal events, not emergencies. Recovery reads what was recorded and resumes from it; it never relies on anyone remembering what was running.

## Rule

- **Record the cut when it happens.** When a session stops on a usage limit or an error, the running lanes are written down as the recovery anchor.
- **Recover with the right tool for each kind of work:**
  - an **Agent lane whose session is still alive** is resumed with SendMessage, told to run `git status && git log -3` in its worktree and continue from the brief with the same final report;
  - an **Agent lane whose session is lost** (a new orchestrator session, or a target nobody recorded) is relaunched as a new `caster:lane` whose prompt names the surviving worktree, so it continues from the committed and uncommitted work;
  - a **workflow** is resumed with `resumeFromRunId`; its agents restart from zero;
  - an **executor run** is fetched when its branch has commits, or run again otherwise.
- **Never send a message to a workflow agent.** It forks a second live copy that writes into the same worktree.
- **Single slices run as Agent lanes**, because those can be resumed with their context; workflows are for chains only.
- **Workflows never commit, push or message.** Commits happen between workflow parts.
- **A lane always ends with a report**, so a finished lane is never mistaken for a running one.

## How caster enforces it

- The StopFailure hook records `cut` with its error class and the running lanes. After `/login`, SessionStart on resume states the recovery facts to the orchestrator.
- `caster recover` returns one action per cut item, each with a ready payload: a SendMessage for a live Agent lane, a `relaunch` with the prompt from `caster lane plan <ID> --resume <worktree>`, a `resumeFromRunId` for a workflow, or `caster executor fetch` / `caster run` for an executor. If StopFailure did not fire, a lane without a report whose transcript went idle after the last cut or rate-limit error is treated as cut.
- The SendMessage hook allows only recorded Agent lanes and known sessions (R-WF-01). A workflow agent is denied with "forks a second live copy; use resumeFromRunId", and any other target with "not a recorded caster agent; use the relaunch action of `recover`".
- `caster workflow render lanes --ids ID…` emits workflow scripts with no commit, push or SendMessage step, foreground commands of 600 s or less, and a preamble that stops the workflow on a hold or a failing brief (R-WF-02).
- SubagentStop blocks once on a malformed report (R-LANE-03).
- `caster next` lists cut lanes to resume or relaunch, stalled lanes, and stalled or dead executor runs (`check_run`, flag `run_dead`).
- `caster measure forks <TRANSCRIPT>` diagnoses past fork incidents from a transcript.
- Hook handlers fail safe: an internal error denies the call for a subagent and degrades to an allow with a warning for the orchestrator; the git hooks, the merge gate and the remote remain as backstops.

## What it costs when skipped

The origin project ([case study](case-study.md)) hit all three failures. A SendMessage to a workflow agent forked a second live copy writing the same worktree. Usage limits cut lanes mid-slice, and only the lanes running as Agent subagents could be resumed with what they knew, which is why single slices stopped running as workflow agents. And Claude Code's permission classifier refused a workflow whose agent committed or pushed, which is why workflows now commit only between parts.
