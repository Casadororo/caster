# Merges

Integration is serial and gated: the engine brings one reviewed slice into one integration branch, re-runs acceptance and the gate under trusted config, and publishes through `caster push`. The rules are in [Merge and push](../methodology/09-merge-and-push.md) and [Gates](../methodology/06-gates.md).

## Who merges, and where

The engine merges mechanically in `[git] integration_worktree`, or the main checkout when that is empty. No agent writes there. `caster next` lists ready work as a merge action whose command is `caster merge stage <ID>`, and the engine handles all ready merges before launching new work.

## Preview and stage

```sh
caster merge plan T1 T2
caster merge stage T1
```

The plan shows readiness, blockers, commits and protected paths. Stage:

1. refuses a dirty tree or another staged merge;
2. refuses `REVIEW_STALE` when the lane moved past the reviewed or recorded fixed commit;
3. refuses `REVIEW_UNDECIDED` while a finding lacks a decision;
4. refuses `PROTECTED_PATH_TOUCHED` when the lane changed a protected path without the owner's allowance;
5. cherry-picks an ordinary lane, or squashes a lane that holds the integration merge made by its fix step;
6. runs `[merge] regen` twice and fails with `REGEN_DIRTY` if the second run changes anything.

The engine never stages over an existing merge. It aborts only a stage it made itself after a conflict or failed finish.

### Protected paths

`[guard] protected_paths` covers process config, hooks, Claude Code settings, workflows, agent instructions, briefs, plan, STATUS, DECISIONS and reviews. The list comes from the integration branch. Only the owner can allow the exact refused paths, in Needs you or on a terminal:

```sh
caster allow-protected T7 --path ".github/workflows/**"
```

Then the engine can stage again.

## Fix steps

When FIX items remain or staging conflicts, the engine starts `caster:fixer` in the lane worktree instead of asking an agent to edit the integration checkout. The fixer:

1. merges the integration branch into the lane;
2. verifies each finding before applying it;
3. changes only FIX files, tests beside them and conflicted paths, within the lane's own reviewed scope;
4. commits with `caster lane commit` and returns the lane report.

The engine records the fixed head only when those content checks pass. A fix with unreviewed extra content goes back to review; a fix that changed nothing fails and is eventually left to the owner. The recorded fixed head is covered by the original review, so its conflict resolution can merge without another review.

## Finish

```sh
caster merge finish T1 --summary "config file parsed"
```

Finish:

1. requires a clean `caster review check T1`;
2. re-runs the committed brief's acceptance lines after BR009 and the merge policy check (R-ACC-01);
3. runs the gate with `verify` from integration HEAD before the merge (R-GATE-01);
4. appends STATUS, renders the review and commits through the pre-commit hook with merge trailers;
5. records the slice as merged.

To back out a merge staged by hand:

```sh
caster merge abort T1
```

The engine cleans its own merged lane worktree, branch and slice scratch dir mechanically. It leaves every unrelated checkout alone. `caster lane clean --merged --plan` previews cleanup for interactive lanes.

## Failures and holds

A merge or other action that fails twice in a row is left to the owner; `caster engine status` names the last error, and starting the engine again retries it. An owner hold starts no new step. A budget hold still permits mechanical merges and pushes.

## Push

```sh
caster push --plan
caster push
```

Push is the only route to the remote (R-GIT-01). It requires:

- the configured remote and, when set, matching `remote_url`;
- privacy by `[git] require_private`: forge verification, the owner's attestation for the exact URL, or an explicitly public project;
- the integration branch and a fast-forward;
- a gate pass for HEAD's tree;
- a non-agent caller.

It uses one explicit refspec, no tags, no submodules and never force. The generated pre-push hook checks the remote, ref and fast-forward for humans who push by hand.
