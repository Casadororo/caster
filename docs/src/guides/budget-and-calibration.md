# Budget and calibration

Usage is a budget. caster reads each provider's quota, projects the pace to the next reset, learns what work costs from the ledger, and turns that into a verdict the launch checks obey. The rules are in [Economy](../methodology/11-economy.md) and [Measurement](../methodology/16-measurement.md).

## Quota readings

```sh
caster quota
caster quota --provider claude --history 24h
```

`quota` shows the 5-hour window and the weekly reading for each provider: used percent and time to reset, plus the history of past readings. Readers go only to each provider's pinned https host, follow no redirects, and keep numbers only: no token is ever logged, printed or cached (R-CRED-01). An executor's quota is read through its adapter; when its vendor's token refreshes only while its CLI runs, the last cached reading is what there is.

`[quota] refresh_secs` in the user config (300 by default) sets how often readings are refreshed.

## The verdict

```sh
caster budget
```

combines three inputs:

- the quota readings for the window and the week;
- the pace: the burn rate per hour and the projection at reset;
- a cost model learned from the ledger, where the SubagentStop hook records every subagent's usage as a `cost` row.

It returns `go`, `slow` or `hold` with a one-line reason, such as "projected 79 % at reset with one big lane".

| Verdict | Agent launch hook | `caster next` | Meaning for the orchestrator |
|---|---|---|---|
| `go` | allows | proposes launches | carry on |
| `slow` | asks | ranks executor-routed launches first | ask before adding work |
| `hold` | denies | proposes no launch | launch nothing; finish and merge what runs |

The launch hook reads the verdict from the cached snapshot and recomputes it when the snapshot is older than `[orchestrator] snapshot_max_age_min` (10 minutes).

## The cost model

Each `cost` row holds the token counts of one subagent: input, cache writes, cache reads and output, with its model and role. `cost_eq` weighs them per model family with `[cost_weights]` in the user config:

```toml
[cost_weights.default]   # relative to one input token
input = 1.0
cache_write = 1.25
cache_read = 0.1
output = 5.0

[cost_weights.opus]      # a model family can override any weight
output = 5.0
```

The defaults are list-price ratios at release time; check them against current pricing. Providers count differently (one executor's quota counted output plus uncached input, with cache reads free), which is why weights are per model and calibration is per provider.

## Calibrate

```sh
caster budget --calibrate
```

regresses the quota deltas against `cost_eq` over the same intervals and reports the number of intervals `n` and the fit `r2`. Below `n = 5` or `r2 = 0.5` it reports `uncalibrated` and guesses nothing; the verdict then rests on the quota readings and the pace alone. A fresh install is uncalibrated (`[budget.claude] window_share_of_week = 0`) until it has measured, and the calibration records the date it was measured.

Recalibrate after a change of plan or pricing, or when the projections stop matching the readings.

## Where the spend went

```sh
caster measure cost T1 T2 --by role
caster measure cost T1 --by category
caster measure cost T1 T2 --compare
caster measure timeline T1 --top 10
caster measure context <RUN>
```

`measure cost` sums spend from transcripts and the ledger, without counting a message twice, by role or by category; `--compare` puts two targets side by side, which is how a new route is checked against the current one before it carries real work. `measure timeline` shows where a run's time went, and `measure context` how a session's context grew.

## Spend less

- **Keep the orchestrator small.** It is the most expensive session: the card and `next` instead of diffs and logs, `caster:digest` for reading, and subagents for briefs and merges (R-CTX-01).
- **Route by model.** The `[roles]` table puts building on the large model, review and merging on the mid model, notes and digests on the small one.
- **Route by provider.** When the verdict is not `go`, narrow slices with a known cause go to an executor first ([Adding an executor](adding-an-executor.md)).
- **Apply the economy profile.** `caster setup --economy` sets the auto-compact window and disables unused connectors at project scope.
