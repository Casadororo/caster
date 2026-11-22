# 12. Resilience

**Principle.** Usage limits, lost processes and crashed tools are normal events, not emergencies. Recovery reads the engine's records and resumes from them; it never relies on anyone remembering what was running.

## Rule

- **Every engine step has a record** under the ops dir: state, session, pid and process start time, stream, attempts, recoveries and result. Worktrees and lane branches survive an engine stop or a reboot.
- **The owner restarts an interrupted engine** in the app or with `caster engine start`. A live child is followed from its stream; a finished result already written is applied; a lost agent resumes once. A second loss fails the step.
- **Stop leaves work resumable.** It cancels running agent trees, marks their steps resumable and releases the engine lock. The next start resumes them without spending their one recovery.
- **A mechanical step interrupted midway fails.** Its operation either completed or rolled back; the next `next` derives what remains.
- **A stall resumes once.** No stream line for `lane.stall_min` kills the process tree and resumes the session. A second stall fails the step.
- **A usage limit holds agent work, not mechanical work.** The cut step becomes `limited` and resumes after the reset. No agent step starts while the hold lasts. Five cuts of one step, or five unbacked hits since a successful agent step, stop further automatic recovery and leave a clear reason for the owner.
- **The owner can clear a persisted limit** by starting the engine again.
- **Interactive lanes use `caster recover`.** A live Agent lane gets its recorded SendMessage payload, a lost one relaunches from its surviving worktree, and a Workflow resumes by `resumeFromRunId`.
- **Never send a message to a workflow agent.** It forks a second live copy that writes into the same worktree.

## How caster enforces it

- A pid counts only with its recorded start time, so a reused pid is neither followed nor killed. Before every resume the engine marks the JSONL stream, and only a result after that mark counts.
- The engine restores `limited_until` and its limit counters from `state.json`. A hold's reason remains visible beside a limit's reason.
- `caster engine status` lists running, waiting, limited, failed and interrupted work. The app offers Resume engine when the previous engine did not stop cleanly.
- `caster recover` reads engine steps as well as interactive lanes. For the latter it returns one checked payload per cut item; R-WF-01 denies messages to workflow agents and unknown targets.
- `caster workflow render` emits no commit, push or SendMessage step, and includes a preamble that stops on a hold or a failing brief (R-WF-02).
- Hook handlers fail closed for engine steps and subagents; git hooks, the merge gate and the remote remain as backstops.

## What it costs when skipped

The origin project ([case study](case-study.md)) lost work continuity to usage cuts and saw a message to a workflow agent fork a second writer into one worktree. Step records, bounded resumes and the workflow-message denial turn those incidents into visible, recoverable states instead of guesswork.
