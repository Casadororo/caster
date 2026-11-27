# caster's development process

**Now:** one change per Claude Code session, each in a worktree under `.claude/worktrees/`, rebased and pushed to
`foundation` as a fast-forward. caster is not used to develop caster: plain git hooks (`scripts/git-hooks`,
`scripts/gate.sh`), no `caster.toml`, engine or specialists. The process is [AGENTS.md](../../AGENTS.md), which every
session reads.

**History in this folder:** `plan.toml` and `briefs/` are the plan and the 42 briefs of waves D, E, Q, R and U of
the process that built caster 0.1 and 0.2, whose rules are [docs/design/build-plan.md](../design/build-plan.md).
They bind no new work, and no new brief is written.

## Why the process changed (owner, 2026-11-26)

The wave and slice process took too long and cost too much. Measured over the build of 0.1 and 0.2 (2026-11-01
to 11-26) from the gate log, the history of `foundation`, the build dirs and the session transcripts. Token figures
are attributed to caster by heuristics (about ±10%) and miss the slices another executor built; disk figures are
what was left on 11-26, not the peak.

| What | Measured |
|---|---|
| Tokens | About 4.2 billion, 97.7% of them cache reads. Long Opus sessions re-read 200k to 260k tokens of context on every call, and Opus did 95.5% of the work. |
| Roles around each slice | Review, fix and brief sessions used about 1 billion tokens, about a quarter of the agents' tokens. |
| Commits | 77 process commits (merges, back-merges, review fixes, screenshots) for 61 feature commits, including 8 back-merges between parallel lanes. |
| Gate | 86 full gates, median 7 minutes, 9.3 hours in all. 47% of that time re-gated merge commits whose content had already passed. |
| Per-slice reviews | 18 reviews, all "accept", with 83 findings of which one was a MUST. The single lens review of the release found the real blockers. |
| Rework | About 35,000 lines built and removed within two weeks (secondary executors, guard, cockpit). |
| Reading | A median of 5,300 words per slice, from 82,000 words of design documents revised more than 30 times while builders read them. |
| Disk | About 167 GB of build dirs, 132 GB of it merge target dirs, and a cold build for every slice. |
| Quota | 1.7 billion tokens in three days hit the weekly limit and stopped work for two and a half days. |

## What replaced what

| Before | Now | Because |
|---|---|---|
| Waves of slices by parallel builders in one checkout, with owner paths, frozen signatures and change requests | One change per session in its own worktree; at most two sessions at once | Coordination cost more than it saved |
| A brief per slice, a build plan and one long orchestrator session | The session's prompt and the commit body; a one-page note under `docs/design/`, approved before code, only for a change bigger than one session | Reading and cache-read cost; code built and then removed |
| A blind review, decisions and fixes for every slice | One independent review when a change touches a safety surface; the lens review before a release | Per-slice reviews found polish; the release review found the blockers |
| Merge commits, back-merges and a gate for every merge | Rebase and fast-forward, one gated commit per change | Nearly half of the gate time; back-merge reviews |
| A target dir per slice | One warm target dir shared by every worktree | Disk and cold builds |
| Lanes in a folder next to the repository | Worktrees under `.claude/worktrees/` | Nothing outside the repository |
| caster gating its own commits (`caster.toml`, `.caster/hooks`, dogfood tests) | Plain git hooks running the same checks | caster's development uses nothing of caster |
| The full gate on every commit, about 10 minutes (owner, 2026-11-27) | A commit gate on the packages a commit touches; the full gate once per batch, which the pre-push hook requires for the pushed tip | A commit's gate falls from about 10 minutes to seconds (12 s measured on a small caster-core change) |

What stays: the pre-commit gate, the pre-push hook, the tests and their rules, the safety rules, genericity and the
CHANGELOG. The engine is for the projects caster drives. E6, its real-path acceptance, was dropped; the 0.3
acceptance replaces it: once 0.3 is built, all of it runs end to end on a new project made for the test.
