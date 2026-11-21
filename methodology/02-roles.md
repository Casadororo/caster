# 02. Roles

**Principle.** Each agent has one job, the cheapest model that does it well, and exactly the permissions that job needs. A role is defined as much by what it may not do as by what it does.

## Rule

| Role | Runs as | Default model | May | May not |
|---|---|---|---|---|
| owner | a human: own prompts, a terminal, the desktop app | n/a | everything; the only source of hold, go, sign-off and answers | n/a |
| orchestrator | the main session, a Claude Code background job | opus, high effort | decide, have briefs written, launch, record decisions, ask, push through `caster push`, run `caster run` in the background | read diffs, docs or logs in bulk; write code; make owner acts; push with raw git |
| lane | `caster:lane` in a worktree | opus, high effort | edit inside its worktree, commit through the gate | push, edit STATUS, DECISIONS or protected paths, run background commands, leave its worktree |
| reviewer | `caster:reviewer` | sonnet | read the code, run allowlisted read-only commands and the configured test commands | write outside its scratch dir, write to git, read other reviews or decisions |
| fixer | `caster:fixer` | opus, medium effort | verify each finding against the code, then fix it | push, edit protected paths |
| brief-writer | `caster:brief-writer` | sonnet | write under the briefs dir | any other write |
| merger | `caster:merger` | sonnet, escalating to opus on conflict | `merge stage` and `merge finish`, edits inside the integration worktree | push, write outside the integration worktree |
| scribe | `caster:scribe` | haiku | queue notes, STATUS wording, owner summaries | edit code |
| digest | `caster:digest` | haiku | read one log, doc or diff and return 10 lines or fewer with `file:line` | write anything |
| executor | a secondary CLI in its own clone | per adapter | edit and commit in its clone | push, leave its clone, reach the primary |

- The orchestrator never reads in bulk: it asks `caster:digest`, which returns ten lines.
- Merges and briefs go to subagents (`caster:merger`, `caster:brief-writer`), not to the orchestrator.
- Models are set per role in `[roles]` of `caster.toml`; the table shows the defaults.

## How caster enforces it

Hooks resolve the role of every tool call, first match wins:

1. an executor marker in the environment: `executor` (seen by the guard only);
2. `agent_type` of the form `caster:<name>`: that role;
3. any other subagent: `subagent`, which gets the lane restrictions except worktree confinement;
4. a session registered as orchestrator through the up token or an owner-typed `/caster:orchestrate`: `orchestrator`;
5. otherwise: `interactive`, which gets the universal rules plus the raw-push denial.

The policy then applies per role: R-GIT-04 keeps subagents on their branch, R-LANE-01 forbids background commands, R-PATH-02 and R-PATH-03 confine writes, R-REV-01 and R-REV-02 make reviewers read-only and blind, R-OWN-01 keeps every agent off owner commands, and R-CLAUDE-01 stops agents from starting or resuming sessions. `methodology/rules.toml` publishes the full role-by-rule matrix in `applies_to`. `caster up` starts the orchestrator with a one-time token (R-OWN-02), and the MCP tools are gated per role.

## What it costs when skipped

In the origin project ([case study](case-study.md)) the orchestrator itself consumed about two thirds of all Claude spend while it still merged and wrote briefs on its own. The origin's response was to move merges and briefs to subagents; caster adds the digest agent so that reading moves out too. The model split that worked (the large model builds, the mid model reviews, the small model does busy work) is the default `[roles]` table above.
