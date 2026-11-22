# Budget and calibration

Usage is a budget. caster reads Claude's quota, projects the pace to the next reset, learns what work costs from the ledger, and turns that into a verdict the engine obeys. The rules are in [Economy](../methodology/11-economy.md) and [Measurement](../methodology/16-measurement.md).

## Quota readings

```sh
caster quota
caster quota --provider claude --history 24h
```

`quota` shows the 5-hour and weekly windows: used percent, time to reset and history. The reader goes only to the vendor's pinned https host, follows no redirects and caches numbers only: no token is logged, printed or cached (R-CRED-01). `[quota] refresh_secs` in the user config (300 by default) sets the refresh interval.

## The verdict

```sh
caster budget
```

combines quota readings, burn rate and projection at reset, and a cost model learned from the ledger. It returns `go`, `slow` or `hold` with a one-line reason.

| Verdict | Engine behaviour |
|---|---|
| `go` | start steps as `next` ranks them |
| `slow` | start no new step on an opus role; sonnet and haiku continue |
| `hold` | start no agent step; mechanical merges, records and pushes continue |

An owner hold is stronger: no new step starts, mechanical or agent, until go. `[engine] max_agents` caps concurrent Claude steps and `lane.max_parallel` caps lanes.

## The cost model

Every engine agent run reports token counts and estimated cost. The step sums all its starts, resumes and recoveries, and `step.ended` records the total. For interactive agents, SubagentStop records a `cost` row.

`cost_eq` weighs input, cache writes, cache reads and output per model family with `[cost_weights]`:

```toml
[cost_weights.default]   # relative to one input token
input = 1.0
cache_write = 1.25
cache_read = 0.1
output = 5.0

[cost_weights.opus]
output = 5.0
```

Defaults are list-price ratios at release time; check current pricing. Calibration is per provider because providers count differently.

## Calibrate

```sh
caster budget --calibrate
```

regresses quota deltas against `cost_eq` over the same intervals and reports sample count `n` and fit `r2`. Below `n = 5` or `r2 = 0.5`, it reports `uncalibrated` and guesses nothing. A fresh install starts uncalibrated. Recalibrate after a plan or pricing change, or when projections stop matching readings.

## Where the spend went

```sh
caster measure cost T1 T2 --by role
caster measure cost T1 --by category
caster measure cost T1 T2 --compare
caster measure timeline T1 --top 10
caster measure context <RUN>
```

These commands show cost by role or category, compare routes and diagnose where time and context went. Use one comparison slice before adopting a new route.

## Spend less

- **Let caster do mechanical work.** The standing coordinating session is gone; plan, brief, build, review, decide and fix are the only steps that need Claude.
- **Keep the owner's session small.** Read the card and `next`; send long material to `caster:digest` (R-CTX-01).
- **Route by model.** Build and fix use the large model; plan, brief, review and decide use the mid model; notes and digests use the small one.
- **Apply the economy profile.** `caster setup --economy` sets the auto-compact window and disables unused connectors at project scope.
