# 11. Economy

**Principle.** Usage is a budget. Mechanical work belongs in caster, not in model turns; reasoning goes to short steps on the cheapest model that does it well. Spend is planned per window, measured per slice and role, and the pace follows the measurement rather than optimism.

## Rule

- **The engine pays no model cost for mechanical work.** It reads `next`, runs merges, worktrees, record writes, cleanup and push itself, and starts Claude only for plan, brief, build, review, decide and fix steps.
- **Read the budget before starting an agent step.** The verdict is `go`, `slow` or `hold`. `slow` skips new steps on opus roles; `hold` starts no agent step. Mechanical steps continue under a budget hold, but an owner hold stops everything new.
- **Route by model.** Building and fixing take the large model, planning, briefs, review and decisions the mid model, notes and digests the small model. The `[roles]` table sets them, with per-role turn and run-time limits.
- **Keep the owner's interactive session small.** Read the status card and `next`, and send long logs, diffs and transcripts to `caster:digest`.
- **Do not guess a calibration.** Until enough intervals are measured, the budget rests on the quota readings and the pace alone, and says so.
- **Validate the process before spending on it.** A new routing runs one comparison slice first, measured against the current way.

## How caster enforces it

- `caster budget` combines quota readings for the 5-hour window and the week, the pace and a cost model learned from the ledger.
- `cost_eq` weighs input, cache writes, cache reads and output per model family with `[cost_weights]` in the user config. The defaults are list-price ratios at release time and should be checked against current pricing.
- `caster budget --calibrate` regresses quota deltas against `cost_eq` over the same intervals and reports `n` and `r2`. Below `n = 5` or `r2 = 0.5` it reports `uncalibrated` instead of a guess.
- The engine reads the verdict each tick. `[engine] max_agents` caps running Claude steps, `lane.max_parallel` caps lanes, and `next` never proposes overlapping or excess launches.
- Every agent run's token counts and estimated cost are summed on its step and `step.ended` ledger line. `caster measure cost <TARGET> --by role` and `--by category` show where spend went.
- R-CTX-01 keeps interactive context reads within the configured guard; the status card and MCP listing stay under their checked token budgets.

## What it costs when skipped

The origin project ([case study](case-study.md)) measured its coordinating session at about two thirds of all Claude spend: the lanes that did the work were the smaller share. The engine removes the standing session and records cost at the step that actually spent it.
