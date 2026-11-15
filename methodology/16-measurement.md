# 16. Measurement

**Principle.** A process change is a hypothesis until a number says otherwise. Every lesson in this methodology started as a finding, became a number, and only then became a rule.

## Rule

- **Write findings as finding, number, lesson** in the project's pipeline log (`docs/process/pipeline_log.md`): what was seen, what it measured, and what changes because of it.
- **Measure spend per slice and per role**, not per day. A slice that costs twice its peers is a brief problem or a sizing problem, and the number says which one to look at first.
- **Measure the orchestrator separately.** Its context and its spend are product metrics with budgets, because it is the session that every other one waits on.
- **Measure a change against the current way** before adopting it: one comparison slice, same brief, both routes.
- **Record what was not measured.** A number nobody took is reported as missing, never estimated after the fact.
- **Keep numbers in the lane report.** `Numbers:` carries the acceptance bars and test counts, so a review checks claims and the STATUS line keeps them.

## How caster enforces it

- The ledger records every event with its source: lane starts and reports, commits with gate evidence, gate passes and failures, review records and decisions, merges, pushes, owner acts, cuts, executor runs and `cost` rows. It is append-only; at 64 MiB it is renamed to a monthly file, and readers include the rotated files.
- `caster measure cost <TARGET>… --by role` (or `--by category`) sums spend from transcripts and the ledger, deduplicated by message; `--compare` sets two targets side by side.
- `caster measure timeline <TARGET> --top N` shows where the time of a run went; `caster measure context <RUN>…` shows how a session's context grew; `caster measure forks <TRANSCRIPT>` finds forked agents.
- `caster budget --calibrate` regresses quota deltas against weighted cost and refuses to call a fit calibrated below `n = 5` or `r2 = 0.5` ([11](11-economy.md)).
- `gate.log` keeps each gate's duration, which drives the decision to detach long gates ([06](06-gates.md)).
- Review records keep a score per lens; the STATUS line keeps the total and the decision counts, as in `Review 47/60; 3 fixed, 1 later`.
- caster holds its own budgets on every commit: the status card under 1,500 characters (`card_under_1500_chars`, caster-state), the skill listing at 1,500 tokens or fewer and the default MCP tool listing under 1,800 tokens (`cargo run -p xtask -- budgets`, part of `xtask check`, R-CTX-01) run in its commit gate. The spawned PreToolUse hook's p95 under 50 ms on a local machine needs an optimised build: `hook_latency_pre_tool_use_p95_is_within_budget` (caster) asserts it with `--release`, which `cargo xtask ci --nightly` runs, appending each p95 to a trend file. There is no hosted CI; these run where caster is built.

## What it costs when skipped

The origin project ([case study](case-study.md)) became cheaper only after it measured: the orchestrator's share of Claude spend, about two thirds, was the number that moved merges and briefs to subagents. One orchestrator transcript passed 300 MB and spanned more than 200 subagents, which set the requirement that every reader tail transcripts incrementally. Equally instructive is what it did not measure: per-slice cost, gate durations and review scores were not recorded systematically, so the case study cannot say which slices were expensive or why. caster records all three by default.
