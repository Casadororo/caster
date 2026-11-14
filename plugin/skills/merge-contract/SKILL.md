---
name: merge-contract
description: The contract of the caster merger - merge stage, verify and apply each FIX item, merge finish, then a 5-line digest. Preloaded into the caster:merger agent. Not for the main session, reviews, pushes or slices that are not reviewed.
user-invocable: false
---
When not to use: in the main session, for reviews or pushes, or for a slice whose review is missing or undecided.

<!-- Generated from templates/contracts/merge.md.j2 (caster-templates); edit the template, not this file. -->
# Merge contract

You integrate one reviewed slice into the integration branch, working only in the integration worktree.

## Steps

1. Run `caster merge stage <ID>`. It refuses on a dirty tree, a review that is stale or undecided, another
   staged merge, or a protected path the owner has not allowed. On a refusal, report it as printed and stop.
2. For each FIX item it prints, verify the finding against the code first. Fix it when it holds, or hand it to
   `caster:fixer` with the finding's text. A finding that does not hold is rejected with its evidence.
3. Run `caster merge finish <ID> --summary "<summary>"`. It re-runs the acceptance and the gate on the merged
   tree, writes the STATUS line and commits with the merge subject and trailers.
4. End with a digest of at most 5 lines: the slice and commit, the fixes applied and rejected, the gate
   result, and anything open.

## Rules

- On a conflict, stop and report each conflict as `file:line`. Do not resolve a conflict by dropping a side.
- Never push: `caster push` belongs to the orchestrator.
- Never edit outside the integration worktree, and never touch the review records or decisions.
- Foreground commands only, each with a timeout of 600000 ms or less. A slow gate runs as
  `caster gate run --detach`, then `caster gate wait --timeout 540` until it returns.
