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
4. refuses `CHARTER_SCOPE` when the lane changed a specialist's canon or exam, or an instrument, outside a charter slice the owner opened for it (no allowance lifts this);
5. refuses `EXAM_INVALID` when the lane changed a specialist's exam into one that does not parse or lint clean (no allowance lifts this);
6. refuses `PROTECTED_PATH_TOUCHED` when the lane changed a protected path without the owner's allowance;
7. cherry-picks an ordinary lane, or squashes a lane that holds the integration merge made by its fix step;
8. runs `[merge] regen` twice and fails with `REGEN_DIRTY` if the second run changes anything.

The engine never stages over an existing merge. It aborts only a stage it made itself after a conflict or failed finish.

### Protected paths

`[guard] protected_paths` covers process config, hooks, Claude Code settings, workflows, agent instructions, briefs, plan, STATUS, DECISIONS and reviews. The list comes from the integration branch. Only the owner can allow the exact refused paths, in Needs you or on a terminal:

```sh
caster allow-protected T7 --path ".github/workflows/**"
```

Then the engine can stage again.

### Charter scope

A specialist's canon and exam (`specialists/<id>/canon/**` and `proof/**`, for any directory under `specialists/`, and a file or link in place of `specialists/` or of a directory directly under it) and the `[proof] instrument_paths` are its judge, so they change only in that specialist's charter slice `<TRACK>0-S<n>`, which only the owner opens:

```sh
caster charter open <specialist> "<goal>"
```

Stage refuses `CHARTER_SCOPE` for any other slice that changes them: an ordinary slice, a trial `T<n>` or control `C<n>`, another specialist's charter slice, and a charter-shaped ID without the `charter.opened` record and the owner act it names. Within its own charter slice a specialist changes its canon (but `notes.md`, which the engine writes) and its exam, and only the Head's charter slices change the instruments (but caster's own process paths an instrument glob covers). The check reads the config at the integration branch's head, runs before the protected-path check, and no `allow-protected` act lifts it; the charter slice then still needs the owner's allowance for those protected paths (R-SPEC-01). Finish checks it again on everything the merge commit would carry.

### Exam lint

A charter slice that changes its specialist's exam, `specialists/<id>/proof/exam.toml`, merges only an exam that can be used. Stage parses the exam at the lane head (strictly: an unknown key is an error) and lints it against the config at the integration branch's head, never the lane's own `caster.toml`, and refuses `EXAM_INVALID` naming each finding: an item with a `severity`, an instrument or a tool chain file outside `[proof] instrument_paths` or with an extension the runner does not start, an input inside the measured specialist's `owns` or neither protected nor handed to it by another specialist's `produces`, a threshold with no direction, a quiet item a class requires, a class of `caster.toml` the exam has no `[classes.<name>]` for (R-PROOF-02). An item with no threshold or no scenes yet is legal; it fails closed when it runs. The exam must be a regular file spelled exactly so: a name Windows or a case-insensitive file system reads as the exam (another case, a trailing dot, a `\` for a `/`, a short name such as `EXAM~1.TOM`), or a link, a submodule or a directory replacing it, is refused too. The check runs after the charter scope and before the protected-path check, so the owner is never asked to allow an exam that cannot merge, and no `allow-protected` act lifts it; the refusal is recorded at the lane head. `merge plan` shows it as a blocker, and finish lints the exam again in what the merge commit would carry. An exam the slice deletes is not linted.

### Commit-bound allowance

For a specialist's directory and the instrument paths the allowance is bound to the commit refused. The `PROTECTED_PATH_TOUCHED` refusal records the lane head it judged and prints its first 8 hex digits:

```sh
caster allow-protected T0-S1 --sha 3f2a91c0 --path "specialists/<id>/canon/**"
```

Only an act naming the commit of the slice's latest protected refusal, and naming the paths, lifts a specialist's canon or exam or an instrument, and only while the lane is still at that commit: a lane that moves after the refusal (a fix included) is refused again at its new head, and an act without paths, without `--sha`, or naming another commit covers none of them. `allow-protected` refuses a `--sha` that does not begin the commit of the slice's open protected refusal, a blank one, and one without `--path`. When `merge.regen` or a conflict resolution writes one of these paths at finish, finish records the refusal at the staged commit so the owner can allow it. Every other protected path keeps the allowance above: an act without `--sha` covers it, and an act without paths covers all of them. `--loosen <item>.<field>=<value>` (repeatable, with `--sha`) records an exam change the owner accepts as a loosening; nothing reads it yet.

In your own Claude Code session, type the same act with the sha8 right after the ID: `allow-protected T0-S1 3f2a91c0 --path specialists/<id>/canon/**` (each `--path` and `--loosen` value one word, no quotes). It is checked as the terminal checks it and records the full commit, or nothing, with the reason in the reply. Digits that begin two refused commits are refused on both surfaces; give more of them. The short `allow-protected T0-S1` still records and covers the other protected paths; its reply says when the refusal also names paths it cannot cover.

## Fix steps

When FIX items remain or staging conflicts, the engine starts `caster:fixer` in the lane worktree instead of asking an agent to edit the integration checkout. The fixer:

1. merges the integration branch into the lane;
2. verifies each finding before applying it;
3. changes only FIX files, tests beside them and conflicted paths, within the lane's own reviewed scope;
4. commits with `caster lane commit` and returns the lane report.

A FIX item on a protected path fails the fix step, whatever the fixer did, but in a charter slice the owner opened: there a FIX item may name what its charter step may write (its specialist's canon but `notes.md`, its exam, and for the Head the instruments), and the merge's charter scope and the allowance bound to the fixed commit still decide. The engine records the fixed head only when those content checks pass. A fix with unreviewed extra content goes back to review; a fix that changed nothing fails and is eventually left to the owner. The recorded fixed head is covered by the original review, so its conflict resolution can merge without another review.

## Finish

```sh
caster merge finish T1 --summary "config file parsed"
```

Finish:

1. requires a clean `caster review check T1`, and refuses `CHARTER_SCOPE`, `EXAM_INVALID` and `PROTECTED_PATH_TOUCHED` again on everything the commit would carry;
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
