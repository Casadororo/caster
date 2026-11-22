# 16. Measurement

**Principle.** A process change is a hypothesis until a number says otherwise. Every lesson in this methodology started as a finding, became a number, and only then became a rule.

## Rule

- **Write findings as finding, number, lesson** in the project's pipeline log (`docs/process/pipeline_log.md`): what was seen, what it measured, and what changes because of it.
- **Measure spend per slice, step and role**, not per day. A slice that costs twice its peers is a brief problem or a sizing problem, and the number says which one to look at first.
- **Measure agent steps separately from mechanical steps.** The engine records each run's cost, input, output and cache reads; mechanical steps show that the loop itself needs no model.
- **Measure a change against the current way** before adopting it: one comparison slice, same brief, both routes.
- **Record what was not measured.** A number nobody took is reported as missing, never estimated after the fact.
- **Keep numbers in the lane report.** `Numbers:` carries the acceptance bars and test counts, so a review checks claims and the STATUS line keeps them.

## How caster enforces it

- The ledger records lane starts and reports, gate evidence, reviews and decisions, merges, pushes, owner acts, engine starts and stops, and step starts and ends. It is append-only; at 64 MiB it is renamed to a monthly file, and readers include rotated files.
- A step record sums the cost of every start, resume and recovery. `step.ended` carries that cost, so a step's total survives more than one run.
- `caster measure cost <TARGET>… --by role` (or `--by category`) sums spend without counting a message twice; `--compare` sets two targets side by side.
- `caster measure timeline <TARGET> --top N`, `measure context <RUN>…` and `measure forks <TRANSCRIPT>` diagnose time, context growth and forked agents.
- `caster budget --calibrate` reports `n` and `r2`, and refuses to call a fit calibrated below `n = 5` or `r2 = 0.5` ([11](11-economy.md)).
- `gate.log` keeps each gate's duration, which drives the decision to detach long gates ([06](06-gates.md)).
- Review records keep a score per lens; the STATUS line keeps the total and decision counts.
- caster holds its own budgets on every commit: the status card under 1,500 characters, the skill listing at 1,500 tokens or fewer and the default MCP listing under 1,800 tokens. The optimised PreToolUse hook's p95 target is 50 ms, measured by `cargo xtask ci --nightly`. There is no hosted CI.

## What it costs when skipped

The origin project ([case study](case-study.md)) became cheaper only after it measured the coordinating session's share of Claude spend, about two thirds. It did not systematically record per-slice cost, gate durations and review scores, so its history cannot say which slices were expensive or why. caster records all three, and the engine adds per-step cost by default.
