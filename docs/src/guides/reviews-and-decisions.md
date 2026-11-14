# Reviews and decisions

Every lane commit is reviewed blind before it merges, every finding gets a decision, and every question for the owner carries a default. The rules are in [Blind review](../methodology/07-blind-review.md) and [Decisions](../methodology/08-decisions.md).

## Run a review

```sh
caster review packet T1 --sha 9c1e2d4
```

The packet holds claims only: the slice ID, the commit, the brief's goal and acceptance, the lane's report and the lenses to apply. It holds no opinion of the orchestrator, no earlier review and no decision. `review packet` records the packet's hash, and the Agent launch hook lets `caster:reviewer` start only with a prompt whose hash matches a recorded packet (R-REV-03).

While it works, the reviewer:

- reads the code at that commit, through an allowlist of read-only commands plus the project's `[review] test_commands` (R-REV-01);
- cannot read the reviews dir, DECISIONS or the ops dir (R-REV-02);
- writes nothing, except redirections into `build/<ID>/`.

It returns a `caster.review/1` record in a fenced `json` block: a score per lens, a verdict (`merge`, `merge_with_fixes`, `rework` or `diagnose`), a line of what it confirmed, and up to `max_findings` findings. Each finding has a severity (`MUST`, `SHOULD`, `NICE`), a lens, `file:line`, the evidence, a concrete failure scenario and a proposed fix. The SubagentStop hook validates the record and stores it; an invalid record is sent back once with the schema error. To record one by hand:

```sh
caster review record T1 --file review.json
```

## Read it without reading it all

```sh
caster review show T1 --digest
```

prints the verdict, the scores and one line per finding. The full record stays in the ops dir.

## Decide every finding

A finding is a claim to verify, not an order. The orchestrator gives each one a decision and a reason:

```sh
caster review decide T1 1 fix --reason "the empty-file case is reachable from main"
caster review decide T1 2 no-change --reason "the brief puts Windows paths out of scope"
caster review decide T1 3 later --reason "needs the error type of T3"
caster review check T1
caster review check --all
```

`review check` exits 10 while any finding is undecided, and `merge finish` refuses with `REVIEW_UNDECIDED`. `fix` items are applied at merge by the merger or by `caster:fixer`, each after checking its claim against the code; a claim that turns out wrong is reported with its evidence instead of being applied. `later` items go to the queue or to the changelog's known gaps.

## Stale reviews

A review covers one commit. If the lane branch moves after the review's `sha`, the slice is flagged `stale_review`: `caster next` proposes a new review instead of a merge, and `caster merge stage` refuses with `REVIEW_STALE`.

## Rendered reviews

With `[review] commit_rendered = true` (the default), the merge commits the review to `docs/process/reviews/<key>.md`:

```
# T1 blind review (9c1e2d4, worktree-agent-a3f9), sonnet
Scores: 47/60. Verdict: merge_with_fixes
Confirmed: parser handles the three documented forms; 34 tests pass.
1. MUST src/parser.rs:42 — empty file panics -> FIX: the empty-file case is reachable from main
```

and the STATUS line keeps the total and the decision counts.

## Questions for the owner

When a decision belongs to the owner, the orchestrator asks, with a default, and keeps working on the default:

```sh
caster ask add --title "Retry policy" \
  --question "Retry failed uploads, or fail fast?" \
  --context "uploads fail about once a day on the test server" \
  --option a="retry three times" --option b="fail fast" \
  --default a --blocks T4 --group "Blocks the milestone"
caster ask list --open
caster ask board --html build/questions.html
```

Questions live in the ops dir, grouped by what they block, with markers in the owner's language (`[project] owner_language`).

Only the owner answers. The owner types `Q3: b` into the orchestrator's session, or runs `caster ask answer 3 b` in a terminal, or answers from the cockpit (`a`). Each is an owner act recorded with its provenance; agents cannot run `ask answer` (R-OWN-01).

## DECISIONS

`docs/process/DECISIONS.md` is the project's append-only record of owner decisions:

```sh
caster decision add --from-question 3     # turns the answered question into an entry
caster decision list
```

`decision add "<text>"` with free text is itself an owner act. An entry is never edited; a change of mind is a new entry, and doctor `DEC001` checks the file's history for anything but appends. Lanes cannot edit DECISIONS or STATUS (R-LANE-02).

Notes that need no decision go to the dated queue:

```sh
caster queue note "T2's brief should mention the legacy format"
caster queue show
```

Every answer, decision and note passes the secret lint before it is written (R-SECRET-01).
