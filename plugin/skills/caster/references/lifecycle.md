# A slice from plan to sign-off

A slice is about 3 to 4 hours of agent work, with one goal and a numeric acceptance. Its ID keys the brief,
the branch, the commits, the review, the ledger and the STATUS line. Only known IDs exist: an ID in the plan,
a brief file name, a `Caster-Slice` or `Caster-Plan` trailer, or a ledger event.

## Stages

The stage is derived from evidence; the highest stage with evidence wins.

| Stage | Evidence |
|---|---|
| `planned` | the ID is in the plan file, or a `Caster-Plan` trailer names it |
| `briefed` | its brief is committed on the integration branch |
| `building` | a lane started and has not reported, or an executor run is running |
| `built` | the lane reported, or a lane commit has a gate record |
| `reviewed` | a review record exists for a lane commit of the slice |
| `merged` | a merge commit with `Caster-Stage: merge` and `Caster-Slice: <ID>` |
| `pushed` | that merge commit is on the remote's integration branch |
| `signed_off` | the owner signed off a gate that covers the slice |

`caster slice explain <ID>` prints the evidence chain.

## Flags

- `held`: a hold is active and the slice has not started.
- `rejected`: the lane reported `Accepted: no`; `diagnose` when a diagnosis slice is planned.
- `stalled`: building, with a transcript idle longer than `lane.stall_min`.
- `cut`: a usage cut was recorded and the lane has not reported since (see recovery.md).
- `undecided`: the review has findings without a decision.
- `stale_review`: the lane moved after the review's sha; review again before merging.
- `gate_missing`: a lane commit without a gate record.
- `run_dead`: an executor run's lock holder is gone and no summary was written.

## The path

1. **Plan**: `caster slice new <ID> --title "<title>" [--depends <ID>...] --commit` (the plan commit, through
   the gate hook; no raw `git commit`).
2. **Brief**: `caster:brief-writer` writes `<briefs>/<ID>.md` and lints it; the orchestrator commits it with
   `caster brief commit <ID> -m "<summary>"`. Only the committed brief counts.
3. **Launch**: `caster lane plan <ID>` prints the lane prompt and the base; pass it unchanged to
   `caster:lane`. The launch check refuses a missing or uncommitted brief, a hold and a `hold` budget verdict.
4. **Build**: the lane follows its contract and ends with a report of at most 10 `Key: value` lines.
5. **Review**: `caster review packet <ID>` records the packet; launch `caster:reviewer` with exactly that
   text. The review lands as a record; `caster review show <ID> --digest` summarises it.
6. **Decide**: one decision per finding: `fix`, `no-change` or `later`, each with a reason.
7. **Merge**: `caster:merger` runs `merge stage`, applies the FIX items and runs `merge finish`, which
   re-runs the acceptance and the gate, writes STATUS and commits.
8. **Push**: `caster push`, once per batch of merges.
9. **Sign-off**: the owner signs off a gate (`signoff <gate>`) that covers the merged slices.
