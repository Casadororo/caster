# A slice from plan to sign-off

A slice is about 3 to 4 hours of agent work, with one goal and a numeric acceptance. Its ID keys the brief, the branch, the commits, the review, the ledger and the STATUS line. Only known IDs exist: an ID in the plan, a brief file name, a `Caster-Slice` or `Caster-Plan` trailer, or a ledger event.

## Stages

The stage is derived from evidence; the highest stage with evidence wins.

| Stage | Evidence |
|---|---|
| `planned` | the ID is in the plan file, or a `Caster-Plan` trailer names it |
| `briefed` | its brief is committed on the integration branch |
| `building` | a lane started and has not reported |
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
- `blocked`: the slice's proof failed at two lane heads since it last passed; the engine no longer reviews, decides or fixes it, only proves each new lane head, until a passing receipt or the owner's act.

## The path

1. **Plan**: the planner returns the first milestone's slices; a mechanical step applies each with `caster slice new <ID> --title "<title>" [--depends <ID>...] --commit`.
2. **Brief**: `caster:brief-writer` returns `<briefs>/<ID>.md`; the engine writes and lints it, then commits it with `caster brief commit <ID> -m "<summary>"`. Only the committed brief counts.
3. **Launch**: the engine creates the lane worktree and runs `lane setup`. Its build step gives `caster:lane` the unchanged prompt from `caster lane plan <ID>`.
4. **Build**: the lane follows its contract and ends with a report of at most 10 `Key: value` lines, which the engine records.
5. **Review**: `caster:reviewer` receives exactly the recorded packet and returns `caster.review/1`; the engine records it.
6. **Decide**: `caster:decider` returns one `fix`, `no-change` or `later` decision with a reason for every open finding; the engine records them.
7. **Fix**: when FIX items or a conflict remain, `caster:fixer` merges the integration branch into the lane and resolves only the allowed work there.
8. **Merge**: the engine runs `merge stage` and `merge finish`, which re-run acceptance and the gate, write STATUS and commit.
9. **Push**: the engine runs `caster push`, once per batch of merges.
10. **Sign-off**: the owner signs off a gate (`signoff <gate>`) in the app, a terminal or the owner's own session.
