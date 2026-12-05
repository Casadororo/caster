# Reviews and decisions

Every lane commit is reviewed blind before it merges, every finding gets a decision, and every owner question carries a default where one makes sense. The rules are in [Blind review](../methodology/07-blind-review.md) and [Decisions](../methodology/08-decisions.md).

## The review packet

The engine builds a review with:

```sh
caster review packet T1 --sha 9c1e2d4
```

The packet holds claims only: slice ID, commit, brief goal and acceptance, lane report, lenses and the finding limit. It contains no earlier review, decision or other agent's opinion. The engine pins that commit on the review step and gives the packet to `caster:reviewer` unchanged. An interactive Agent launch likewise checks the prompt's hash against a recorded packet (R-REV-03).

Before building a packet:

- the integration branch must exist; otherwise the op refuses with `NOT_FOUND` and doctor warns `WT002`;
- the brief must be committed on that branch; otherwise `BRIEF_UNCOMMITTED` refuses the packet.

A slice may name its own lenses in its plan entry. If the integration branch already contains the commit, the packet points at the whole tree. If the brief was committed after the code, the packet says so and warns `W_BRIEF_AFTER`.

## What the reviewer does

The reviewer reads the pinned commit in the lane worktree, uses only read-only commands and configured test commands (R-REV-01), and cannot read reviews, DECISIONS or the ops dir (R-REV-02). It writes nothing outside allowed scratch redirections.

Its structured `caster.review/1` output holds a score per lens, a verdict (`merge`, `merge_with_fixes`, `rework` or `diagnose`), confirmed claims and findings. Each finding has severity (`MUST`, `SHOULD` or `NICE`), lens, `file:line`, evidence, a failure scenario and a proposed fix.

The engine requires the returned slice and sha to match the step, sets the reviewer model itself, drops attempted decisions or fix records, and applies valid output through `review record`. Malformed or mismatched output goes back once. To inspect a review:

```sh
caster review show T1 --digest
```

## Decide every finding

A read-only `caster:decider` step receives every open finding and the brief. It returns exactly one decision and reason per finding: `fix`, `no-change` or `later`. A MUST finding must be `fix`. The engine validates the set and records each through `review decide`.

The terminal equivalents for interactive work are:

```sh
caster review decide T1 1 fix --reason "the empty-file case is reachable from main"
caster review decide T1 2 no-change --reason "the brief puts Windows paths out of scope"
caster review decide T1 3 later --reason "needs the error type of T3"
caster review check T1
caster review check --all
```

`review check` exits 10 while any finding is undecided. FIX items become a fix step in the lane worktree, where the fixer verifies each claim before changing code. A wrong claim is rejected with evidence. `later` items stay in the queue or known gaps.

## Proof findings

When a slice has a proof receipt for the reviewed commit (a specialist's exam items ran on it), `review record` adds one MUST finding per item that did not pass, after the reviewer's own: the item, how it ended, its evidence under `@ops/evidence/` and the engine's note, with `source: proof` (`Source: proof` in the rendered review). The reviewer cannot drop them, and a reviewer's finding that carries a `source` is refused (`REVIEW_INVALID`). They are decided and fixed like any finding; the fix's commit is proved again before the next review, and a review taken before a failed receipt of its commit is `stale_review` until a new one carries the findings. After two such rounds (failed receipts at two lane heads since the slice last passed) the slice is flagged `blocked`: `next` offers no review, decision or merge of it, only its proof and an owner action, and the engine raises one question for the owner under the slice's specialist. A passing receipt lifts the flag.

## Stale reviews and fixed heads

A review covers one commit. If the lane moves after it, the slice is `stale_review`, `next` proposes another review and `merge stage` refuses `REVIEW_STALE`.

After a valid fix step, the review records the fixed head. The engine checks that no unreviewed content came along, so merge and review coverage follow that head without requiring a redundant review. A new review record drops the old fix marker.

## Rendered reviews

With `[review] commit_rendered = true` (the default), merge commits `docs/process/reviews/<key>.md` with the commit and model, lens scores, verdict, confirmed claims, and each finding's decision, evidence, failure and fix. STATUS keeps the score total and decision counts.

## Questions for the owner

An engine step asks through MCP `ask_add` with a title, context, options, a default and the slices it blocks:

```sh
caster ask add --title "Retry policy" \
  --question "Retry failed uploads, or fail fast?" \
  --context "uploads fail about once a day on the test server" \
  --option a="retry three times" --option b="fail fast" \
  --default a --blocks T4 --group "Blocks the milestone"
caster ask list --open
```

Only the owner answers, in the app, on a terminal with `caster ask answer 3 b`, or as `Q3: b` in the owner's own interactive session. Each answer is an owner act with provenance; agents cannot run `ask answer` (R-OWN-01).

A step that can proceed uses the default. Otherwise it ends with `Status: waiting on Q3`; the step waits, its blocked slices do not launch, and unrelated work continues. Answering every waited-on question makes the engine resume the step with the answers. **Send answers…** or `caster ask release` resumes now, applying defaults to unanswered questions.

## DECISIONS and notes

`docs/process/DECISIONS.md` is the append-only record of owner decisions:

```sh
caster decision add --from-question 3
caster decision list
```

Free-text `decision add` is itself an owner act. Doctor `DEC001` checks the file's append-only history. Notes that need no decision go to the dated queue with `caster queue note`. Every answer, decision and note passes the secret lint (R-SECRET-01).
