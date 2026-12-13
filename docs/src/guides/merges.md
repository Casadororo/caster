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
5. refuses `FOREIGN_HANDOFF` when the lane changed a file another specialist's `produces` lists, from outside that specialist's tracks (no allowance lifts this);
6. refuses `EXAM_INVALID` when the lane changed a specialist's exam into one that does not parse or lint clean, or when an exam at the integration branch's head that cannot be used guards the lane's work (no allowance lifts this);
7. refuses `PROTECTED_PATH_TOUCHED` when the lane changed a protected path without the owner's allowance;
8. refuses `RATCHET` when the lane's change weakens an exam, its rubric, known-bads, mutant specs or goldens, unless the owner's allowance for that commit names each loosening (only exam and rubric changes loosen), and when it changes them without a passing kill table for its lane head on the integration branch's head;
9. refuses `PROOF_MISSING` or `PROOF_STALE` when the exam items the work touches have no passing proof receipt for the lane head (no allowance lifts either), and `REBASELINE_PENDING` while the items its plan entry rebaselines wait for the owner's accept of the lane head;
10. cherry-picks an ordinary lane, or squashes a lane that holds the integration merge made by its fix step;
11. runs `[merge] regen` twice and fails with `REGEN_DIRTY` if the second run changes anything.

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

### Hand-offs

A specialist's `produces` lists the files it writes for other specialists: a spec, a data table, a cue sheet. A consumer reads its targets from them at the integration branch's head (an exam item's `threshold_from`), so it never edits one: stage refuses `FOREIGN_HANDOFF` for a slice that changes a file another specialist's `produces` lists when the slice is off that specialist's tracks (its `slices` globs and its charter track), whoever else it is: another specialist's slice, the Head's, or a slice of no specialist. A new file the glob covers counts, and a path is read as the charter scope reads it (case ignored, a trailing dot or space, a stream suffix or a `\` for a `/` read as Windows reads them, and a part that may be an 8.3 short name such as `GUIDE~1` read as any name in its directory). A slice of one of the file's producers changes it. The refusal names each file and its producer; the lane drops the change and names what it needs under `Open:` in its report, and the change belongs in a slice of the producer's track, which the owner's request to the producer starts (`caster request <specialist> "<text>"`). The check reads the config at the integration branch's head and runs right after the charter scope; no `allow-protected` act lifts it, `merge plan` shows it as a blocker, and finish checks it again on everything the merge commit would carry. It is a mechanical refusal with no rule of its own, like a merge conflict.

### Exam lint

A charter slice that changes its specialist's exam, `specialists/<id>/proof/exam.toml`, merges only an exam that can be used. Stage parses the exam at the lane head (strictly: an unknown key is an error) and lints it against the config at the integration branch's head, never the lane's own `caster.toml`, and refuses `EXAM_INVALID` naming each finding: an item with a `severity`, an instrument or a tool chain file outside `[proof] instrument_paths` or with an extension the runner does not start, an input inside the measured specialist's `owns` or neither protected nor handed to it by another specialist's `produces`, a threshold with no direction, a quiet item a class requires, a class of `caster.toml` the exam has no `[classes.<name>]` for (R-PROOF-02). An item with no threshold or no scenes yet is legal; it fails closed when it runs. The exam must be a regular file spelled exactly so: a name Windows or a case-insensitive file system reads as the exam (another case, a trailing dot, a `\` for a `/`, a short name such as `EXAM~1.TOM`), or a link, a submodule or a directory replacing it, is refused too. The check runs after the charter scope and before the protected-path check, so the owner is never asked to allow an exam that cannot merge, and no `allow-protected` act lifts it; the refusal is recorded at the lane head. `merge plan` shows it as a blocker, and finish lints the exam again in what the merge commit would carry. An exam the slice deletes is not linted.

An exam already on the integration branch can stop being usable without a merge: an owner's commit can leave one that does not parse, or a change to `caster.toml` there can make it fail the same lint (an `owns` that now covers an item's input, `[proof] instrument_paths` that no longer covers its instrument). Such an exam refuses, with `EXAM_INVALID` too, every slice whose work it guards, and nothing else: a slice that touches its specialist's class paths or an item's `affected_by` (when the exam does not parse, the specialist's `owns` and the Head's), whose plan entry is one of the specialist's classes, or whose brief asks for one of its items. The refusal names the exam, each problem and what it guards, comes right after the changed-exam check, is recorded at the lane head, and is shown by `merge plan` and checked again at finish. No `allow-protected` act lifts it and no commit of the refused slice fixes it: the exam is fixed on the integration branch, by the owner's commit of it or of `caster.toml`, or, for an exam that parses, by its specialist's charter slice carrying a fixed one (the ratchet leaves the change of an exam that does not parse to the owner). An exam whose specialist is no longer in `caster.toml` (EX014) guards every change, as the proof's selection reads it: delete it, or declare the specialist again. Meanwhile the engine runs none of that exam's items, `caster next` ranks no proof, review or merge of the slices it holds, and shows one owner card per such exam naming them.

### Commit-bound allowance

For a specialist's directory and the instrument paths the allowance is bound to the commit refused. The `PROTECTED_PATH_TOUCHED` refusal records the lane head it judged and prints its first 8 hex digits:

```sh
caster allow-protected T0-S1 --sha 3f2a91c0 --path "specialists/<id>/canon/**"
```

Only an act naming the commit of the slice's latest protected refusal, and naming the paths, lifts a specialist's canon or exam or an instrument, and only while the lane is still at that commit: a lane that moves after the refusal (a fix included) is refused again at its new head, and an act without paths, without `--sha`, or naming another commit covers none of them. `allow-protected` refuses a `--sha` that does not begin the commit of the slice's open protected refusal, a blank one, and one without `--path`. When `merge.regen` or a conflict resolution writes one of these paths at finish, finish records the refusal at the staged commit so the owner can allow it. Every other protected path keeps the allowance above: an act without `--sha` covers it, and an act without paths covers all of them. `--loosen <item>.<field>=<value>` (repeatable, with `--sha`) records an exam change the owner accepts as a loosening, which the ratchet reads (below).

In your own Claude Code session, type the same act with the sha8 right after the ID: `allow-protected T0-S1 3f2a91c0 --path specialists/<id>/canon/**` (each `--path` and `--loosen` value one word, no quotes). It is checked as the terminal checks it and records the full commit, or nothing, with the reason in the reply. Digits that begin two refused commits are refused on both surfaces; give more of them. The short `allow-protected T0-S1` still records and covers the other protected paths; its reply says when the refusal also names paths it cannot cover.

### Ratchet

An exam change never weakens the exam (R-PROOF-01). After the protected-path check, stage compares the exam the lane carries with the one at the integration branch's head, both parsed, with defaults applied and lists compared as sets, never as text, and refuses `RATCHET` naming each weakening:

- an item removed or renamed;
- an item's `kind`, `tier`, `instrument`, `uses`, `inputs`, `args`, `from`, `threshold_from` or lease changed (an item `[nightly]` lists is `quiet`, so moving one to the night is a lease change);
- `scenes` or `affected_by` losing an entry (`affected_by` read with its default, the specialist's `owns` and the Head's; globs compared exactly, case ignored, so two globs rewritten as one wider glob are refused too);
- a threshold's metric removed or renamed, its direction changed, its value moved against its direction or dropped, a band widened;
- a class removed, or its `required` or `fail_to_pass` losing an item; `[regression]` losing an item or a value of `args`, or its `budget_min` moving other than up (a budget given where none was is a change too);
- a field of the exam this caster does not know, changed;
- a new noise floor citing no `proof.ran` receipt that counts (backed by its done proof step, as for `PROOF_MISSING` below), or one whose measured variation is zero: two runs of the citing item with the same arguments must give different values. The proof step does not repeat a run yet, so until it does every new noise-floor citation is refused.

An item the integration head leaves empty (no threshold, no arguments, or `{scene}` and no scenes) passes nothing, so a preparation slice may fill its empty fields (but not its lease); it may not change one that is already set. Only the owner loosens, for the refused commit, naming each change and the value the exam now holds:

```sh
caster allow-protected T0-S1 --sha 3f2a91c0 --path specialists/<id>/proof/exam.toml --loosen <id>.capture.threshold=0.08
```

A value is written as the exam field reads: a number, or `<min>..<max>` for a band (`threshold`); words joined by one space (`args`); entries joined by `,` (`uses`, `scenes`, `affected_by` in any order, `inputs` in order); `<path>#<key>` (`threshold_from`); `none` for an empty field. The refusal prints the exact command when a loosening can lift every weakening. A loosening counts only on the allowance bound to the commit judged, so one given for an older commit lifts nothing after the lane moves. A removal, a class or `[regression]` shrink, a threshold's metric or direction, a field caster does not know and a noise floor are never loosened: the slice drops that change, or the owner commits it on the integration branch. Stage compares the exam at the lane head, so a stage can refuse a lane whose exam forked before the integration branch's own exam changed (merge the integration branch into the lane); finish compares again what the merge commit carries.

The same check guards what an exam is measured against, in the same `specialists/<id>/proof/` directory, each path spelled exactly (another case, a trailing dot or an 8.3 short name such as `KNOWN-~1` is refused, and so is a new file that a case-insensitive file system reads as another one):

- `rubric.toml`: items may be added. An item changed or removed needs the owner's loosening for the commit, `--loosen <id>.<field>=<value>` with `question`, `severity` or `golden` and the new value, or `<id>.question=none` for a removal. Every item a slice adds or changes must be one binary question in printable ASCII of at most 200 characters, opening with an auxiliary or a modal (is, are, does, can, should, ...), ending with its only `?`, one sentence asking one thing with no quote, `!`, `;`, `: `, `. ` or second clause (`, is`, `and does`), and never saying pass, fail, answer, ignore, yes, reviewer or verdict; a golden it names must be in the commit. An id is `<specialist>.<name>`, once. These lint rules are never loosened. They are a floor, read by no language model: the owner still reads each question on the Allow card. An item the integration branch already holds as it is is not judged again.
- `known-bad/**` and `mutants.toml`: a known-bad file is never removed or changed, and a mutant spec never removed or changed (its item, operator, parameters or golden); new ones may be added.
- `golden/**`: a golden is never replaced or removed by a slice (only the owner's accept does, with the change that causes it: see the end of [Proof](#proof)). A new golden is never empty nor the content of one of the specialist's known-bads, and needs its provenance, read from ledger records only, never a commit's author, committer or trailers: its content equals a file of the evidence of a `passed` proof receipt the engine recorded for an item of the same specialist (the run's `manifest.json` naming the same slice, step, commit, item and arguments), or an integration commit that no `merged` and no `engine.committed` line names brought the same file, outside `known-bad/`, as it is or as the Git LFS pointer of its content: the owner's own commit. Anything that commits as the owner in the main checkout counts as the owner too, until caster's steps run under a separate account. A Git LFS file compares by the content it names, never by the pointer.

A change to any of these files also needs the kill table (lock 5): the engine's proof job runs every armed judge item of the candidate exam that reads another item's artifacts against each golden of that item, which it must pass, and against each of its known-bads and each mutant its specs make from a golden, which it must fail. A mutant is made by the integration head's operator `tools/proof/mutate/<op>.<ext>`, run as `--in <golden> --out <file> --<name> <value>`, each value drawn at random inside the spec's range for that run and recorded. Instruments and operators are the integration branch's, unless the slice changes them (below). The engine records the table as `ratchet.ran`, for the lane head and the integration branch's head, and runs it again when that head moves; stage refuses `RATCHET` until a table its proof step backs for both holds every row, naming the rows that do not (a failing table decides, whatever passing one follows it for the same pair). No loosening lifts it: fix the case or the exam in the slice, or the owner commits the change on the integration branch.

Not every row that holds proves the judge can tell bad from good. An item is killed only by a known-bad the owner or the engine committed, unchanged (one the slice brings or changes is run, and must fail, but kills nothing), or by a mutant of a golden the integration branch already holds, with its directory as it is, that its judge fails by a near miss: beyond the threshold by at most the threshold's own distance (up to twice a lower-is-tighter threshold, down to half a higher-is-tighter one, within one band width outside a band). The table lists every other item as `unkilled`, and each receipt lists the unkilled items of its runs: they may fail work, but their passes will never count toward a proven label.

A slice that changes an instrument (any path under `[proof] instrument_paths`, the mutant operators included) gets no proof and no kill table at all until the owner's Allow for that exact commit: stage refuses it `PROTECTED_PATH_TOUCHED`, the owner reads the code diff and allows it, and only then does the engine run the slice's proof and the kill table of every specialist's exam with the allowed instruments (checking the Allow again when the job starts). A new lane commit needs a new Allow. Stage then wants that table to pass, as for exam data.

### Proof

A slice merges only with a passing receipt for its would-be merge result (R-SPEC-03). Stage selects the exam items again from the integration branch's head, never from the receipt: the required items of every class whose paths the work touches and of the plan entry's class, every item whose `affected_by` the work touches (undeclared: the specialist's `owns` and the Head's), and the brief's `proof:` lines. When that selects nothing (no exam, or nothing touched), no receipt is needed. Otherwise it needs a `proof.ran` receipt the engine recorded for the lane head, which counts only with its done proof step record holding the line's digest (a line appended to the ledger by anything else counts for nothing), and refuses `PROOF_MISSING` (exit 5) naming what is lacking:

- no receipt counts for the lane head; only the engine runs a proof step (`caster engine start`);
- a selected run that did not run, or that ended `fail`, `timeout`, `crash`, `missing` or `not_armed`, or any other run of the receipt that did not pass;
- a receipt labelled `failed`, or `claimed` when an exam covers the touched paths (a class's paths or an item's `affected_by`): the engine labels a receipt `claimed` when only the plan entry's class or the brief selected its runs, and that one passes;
- a brief `proof:` line no exam at the integration head accepts: the brief is fixed on the integration branch;
- a slice flagged `blocked` (its proof failed at two lane heads since it last passed): whatever receipt stands, until a `passed` one lifts the block.

A receipt measured on an older integration head still counts while nothing the integration branch changed since touches what its runs depend on as their exam declares it: their `affected_by`, their exam, instrument, `uses`, `inputs` and `threshold_from` file, and `caster.toml`. A run that reads a file its exam does not declare is not re-proved when that file moves: declare it. Otherwise, or when the integration branch no longer holds that head, or the selection now runs something the receipt did not, stage refuses `PROOF_STALE` (exit 5), naming the path that moved. Only a proof job runs again, on the same lane head with the same review; `caster next` ranks it before the review and the merge. No allowance lifts either refusal; both are recorded at the lane head, `merge plan` lists them, and finish judges the same pair again. A conflict resolution or `[merge] regen` output written after the stage is not measured by the proof; the gate and the review cover it.

A plan entry may rebaseline items (`rebaseline = ["alpha.tone"]`, `slice new --rebaseline`): the change is meant to move their reference. The proof job runs them in report mode, their results counting toward nothing, and keeps their evidence as candidate goldens. Once every run that counts passes, each such item needs a run in the receipt that stands (else `PROOF_MISSING`: there is nothing to accept, and the owner drops the item from the plan entry), and then the owner's accept: stage refuses `REBASELINE_PENDING` (owner, exit 6), recorded at the lane head and printing its sha8. The owner looks at the candidates (`caster proof show <ID>`) and runs `caster baseline accept <ID> <sha8>` in a terminal, or types `accept <ID> <sha8>` (`aceito` in pt-BR) in their own session. The digits resolve against the slice's open `REBASELINE_PENDING` refusal, as an Allow's do against its protected refusal: digits that begin another refused commit too bind neither, and the act records the full commit. An accept counts for that commit and for the receipt the refusal it answers was made for: a new lane commit, or a proof job that runs again for the same commit (its candidates are new), needs a new refusal and a new accept, and an accept given after that proof job to the older refusal counts for nothing. Before the accept is asked, each item's candidate must still read (its run's evidence and `manifest.json`, else `PROOF_MISSING`) and the kill table the same proof job ran against the candidates must hold: every judge that reads the item passes the candidate, and every mutant its specs make from it fails, and no candidate file holds the content of one of the specialist's known-bads (else `RATCHET`, also when that proof job recorded no table; recorded at the lane head; a new lane commit runs both again). With the accept, `merge stage` writes each item's candidate into `specialists/<id>/proof/golden/<item>/` in the merge, after the picks and before `[merge] regen`: the directory becomes exactly the candidate's files, each checked against its manifest as it is written; a golden that git would stage as other bytes (a `.gitattributes` filter, `core.autocrlf`, Git LFS) is refused `POLICY_DENIED`, and `caster merge abort` takes the stage back. When the specialist has no `proof/env.toml` at the integration head, the stage also writes one recording the fingerprint of the receipt whose candidates these are (a fingerprint with a failed command records none), so the specialist's goldens are tracked from then on: a later run under that environment is judged, and one under another environment ends `env_changed` until the owner accepts the engine's re-measure. A record the integration head holds is kept as it is. Finish counts those paths, and the record, as the accept's while they hold the bytes the stage wrote; changed after the stage (a resolution, `regen`), they are the slice's own, and a slice that may not change the specialist's files is refused `CHARTER_SCOPE`. A typed or app accept waits while a proof job runs; the terminal's does not. `caster next` offers the merge once so the refusal is recorded, then shows the owner's card with the accept to run, and offers the merge again after it. No agent runs `caster baseline accept` (R-OWN-01); `caster accept`, the acceptance check, is another command.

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

1. requires a clean `caster review check T1`, and refuses `CHARTER_SCOPE`, `FOREIGN_HANDOFF`, `EXAM_INVALID`, `PROTECTED_PATH_TOUCHED` and `RATCHET` again on everything the commit would carry, and `PROOF_MISSING`, `PROOF_STALE` and `REBASELINE_PENDING` again for the staged lane head;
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
