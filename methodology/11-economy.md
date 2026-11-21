# 11. Economy

**Principle.** Usage is a budget, and the most expensive session is the one that decides, not the ones that build. Spend is planned per window, measured per slice and role, and the pace of the team follows the measurement rather than optimism.

## Rule

- **Read the budget before launching.** The verdict is `go`, `slow` or `hold`, with a one-line reason such as "projected 79 % at reset with one big lane". `slow` means ask before adding work; `hold` means launch nothing.
- **The orchestrator's context is the first cost to cut.** It reads the status card and `next`, delegates every read to `caster:digest`, and delegates merges and briefs to subagents.
- **Route by model.** Building takes the large model, review and merging the mid model, notes and digests the small model. The `[roles]` table sets them.
- **Route by provider.** When the Claude verdict is not `go`, narrow slices with a known cause go to a secondary executor first ([13](13-executors.md)).
- **Do not guess a calibration.** Until enough intervals are measured, the budget rests on the quota readings and the pace alone, and says so.
- **Validate the process before spending on it.** A new routing or a new provider runs one comparison slice first, measured against the current way.

## How caster enforces it

- `caster budget` combines three inputs:
  - quota readings for the 5-hour window and the week, from each provider (`caster quota`);
  - the pace: the burn rate per hour and the projection at reset;
  - a cost model learned from the ledger, where every subagent's usage is recorded as a `cost` row at SubagentStop.
- `cost_eq` weighs input, cache writes, cache reads and output per model family with `[cost_weights]` in the user config. The defaults are list-price ratios at release time and should be checked against current pricing.
- `caster budget --calibrate` regresses quota deltas against `cost_eq` over the same intervals and reports `n` and `r2`. Below `n = 5` or `r2 = 0.5` it reports `uncalibrated` instead of a guess; a fresh install is uncalibrated (`window_share_of_week = 0`).
- The Agent launch hook reads the verdict from the cached snapshot: `hold` denies the launch and `slow` asks.
- `caster next` never proposes a launch when `max_parallel` is reached, and ranks executor-routed launches first when the Claude verdict is not `go`.
- `caster measure cost <TARGET> --by role` and `--by category` show where spend went; `--compare` puts two runs side by side.
- R-CTX-01 denies the orchestrator full diffs, patches and long reads, pointing at the digest agent instead; the status card stays under 1,500 characters and the MCP tool listing under its token budget, both checked on every commit by caster's own gate.
- `caster setup --economy` applies an optional economy profile, such as the auto-compact window.

## What it costs when skipped

The origin project ([case study](case-study.md)) measured the orchestrator at about two thirds of all Claude spend: the lanes that did the work were the smaller share. Its method set a pace mark of 17 % per 5-hour window, drawn as a tick under the terminal dashboard's gauge. Its secondary executor counted output plus uncached input against its 5-hour quota, with cache reads free, so one cost model cannot serve two providers; that is why weights are per model and calibration is per provider. And before routing real work to the new provider, the owner limited Claude to a single comparison lane and allowed no real work on the executor either, until the economy process was validated.
