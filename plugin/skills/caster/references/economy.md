# Budget, quota and cost

## The verdict

MCP `budget` (or `caster budget --json`) returns `go`, `slow` or `hold`, with a one-line reason such as
"projected 79 % at reset with one big lane". It combines:

- the quota readings: the 5-hour window and the weekly reading;
- the pace: the burn rate per hour and the projection at the next reset;
- a cost model learned from the ledger, once calibrated.

| Verdict | Do |
|---|---|
| `go` | launch as `next` ranks |
| `slow` | finish and merge first; prefer small slices and executor routes; a lane launch asks first |
| `hold` | launch nothing; merge and push what is finished; report to the owner |

## Calibration

A fresh install is **uncalibrated**: the verdict rests on the quota readings and pace alone.
`caster budget --calibrate` regresses quota deltas against the cost of the same intervals, and reports `n`
and `r2`. Below 5 samples or an `r2` of 0.5 it says `uncalibrated` and does not guess.

## Cost

- `caster measure cost <slice or run>... --by role` sums the cost of the transcripts, deduplicated by
  message, in input-token equivalents (`cost_weights` in the user config).
- `caster measure timeline <run>` shows where the time went; `caster measure context <run>` shows how the
  context grew; `caster measure forks <transcript>` finds forked agents.

## Keeping the main session cheap

- Read the StatusCard and `next`, not files.
- Hand every log, diff or long document to `caster:digest`.
- Batch merges and push once.
- Route narrow slices with a known cause to an executor when the verdict is not `go`.
