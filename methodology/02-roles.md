# 02. Roles

**Principle.** Each step has one job, the cheapest model that does it well, and exactly the permissions that job needs. A role is defined as much by what it may not do as by what it does.

## Rule

| Role | Runs as | Default model | May | May not |
|---|---|---|---|---|
| owner | a human: own prompts, a terminal, the desktop app | n/a | everything; the only source of hold, go, sign-off and answers | n/a |
| engine | one caster process per project | n/a | read `next`; run mechanical steps; start, follow and resume agent steps; merge and push through checked ops | make owner acts; run a shell command a model wrote |
| planner | `caster:planner`, an engine plan step | sonnet | read the main checkout; return the milestone's slices as structured output | write files or git; read reviews, decisions or ops files |
| brief-writer | `caster:brief-writer`, an engine brief step | sonnet | read the main checkout; return one brief | write files or git; decide findings |
| lane | `caster:lane`, an engine build step in its worktree | opus, high effort | edit inside its worktree, commit through the gate | push, edit STATUS, DECISIONS or protected paths, run background commands, leave its worktree |
| reviewer | `caster:reviewer`, an engine review step | sonnet | read the lane's code, run allowlisted read-only commands and configured tests | write outside its scratch dir, write to git, read other reviews or decisions |
| decider | `caster:decider`, an engine decide step | sonnet | read the lane's worktree; return one decision per open finding | write files or git; review the code; make owner acts |
| fixer | `caster:fixer`, an engine fix step in the lane worktree | opus, medium effort | merge the integration branch into the lane; verify and apply allowed FIX items | push, edit protected paths, change unreviewed content outside the fix scope |
| scribe | `caster:scribe` in the owner's session | haiku | queue notes, STATUS wording, owner summaries | edit code |
| digest | `caster:digest` in the owner's session | haiku | read one log, doc or diff and return 10 lines or fewer with `file:line` | write anything |

- Plan, brief, review and decide agents never write. The engine validates their structured output and applies it through an operation.
- Only build and fix steps write, and only inside their lane worktree.
- Merges are mechanical. FIX items and conflicts become a fix step in the lane, never an agent writing the main checkout.
- Models and limits are set per role in `[roles]` of `caster.toml`; the table shows the defaults.

## How caster enforces it

Before every agent run, the engine writes a fresh one-time step token. Claude Code's SessionStart hook consumes it and registers the session's role, step, slice and worktree. Role resolution then applies, first match wins:

1. an environment marked as an engine step: its registered role, or the read-only `digest` role when registration is absent or invalid;
2. `CASTER_SANDBOX`: `digest`;
3. `agent_type` of the form `caster:<name>`: that role;
4. any other subagent: `subagent`, which gets the lane restrictions except worktree confinement;
5. otherwise: `interactive`, which gets the universal rules plus the raw-push denial.

A step token never grants another step, role, slice or worktree. An agent cannot read the token directory or invoke caster's hook entry itself. The policy then applies per role: R-LANE-01 forbids background commands, R-PATH-02 confines writes, R-REV-01 and R-REV-02 make reasoning-only roles read-only and blind, R-OWN-01 keeps every agent off owner commands, and R-CLAUDE-01 stops agents from starting or resuming sessions. `methodology/rules.toml` publishes the full role-by-rule matrix in `applies_to`.

## What it costs when skipped

In the origin project ([case study](case-study.md)) the coordinating session consumed about two thirds of all Claude spend while it still merged and wrote briefs on its own. Moving reasoning into short, typed steps and mechanical work into the engine removes that standing session while keeping the model split that worked: the large model builds, the mid model plans, reviews and decides, and the small model does busy work.
