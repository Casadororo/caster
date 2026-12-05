# 07. Blind review

**Principle.** A reviewer checks claims against code, and never sees opinions. The lane says what it did; the reviewer verifies it at the exact commit, with evidence, without knowing what anyone else thinks of the work.

## Rule

- **Every lane commit is reviewed** before it merges, by `caster:reviewer` on the mid-size model.
- **The prompt is a packet of claims**: the slice ID, the commit, the brief's goal and acceptance, the lane's report, and the lenses to apply. It carries no other agent's opinion, no earlier review and no decision.
- **The reviewer reads the code at the commit**, read-only in the lane worktree, and may run the configured test commands. It does not write, and it does not read other reviews or decisions.
- **Each lens gets a score** on the project's scale. The default lenses are correctness, tests, architecture, blast radius, security, and docs and scope, scored out of 10.
- **Each finding is evidence, not taste**: severity (`MUST`, `SHOULD` or `NICE`), lens, `file:line`, a summary, the evidence, a concrete failure scenario and a proposed fix. At most `max_findings` (12).
- **The verdict** is `merge`, `merge_with_fixes`, `rework` or `diagnose`.
- **Reviewers can be wrong.** A finding is a claim to verify, not an order ([08](08-decisions.md)).
- **A review covers one commit.** If the lane branch moves after the review's commit, the review is stale and the slice is reviewed again.

## How caster enforces it

- `caster review packet <ID> --sha SHA` builds the packet from claims only and records its hash. It needs the integration branch and the brief committed on it (`BRIEF_UNCOMMITTED` otherwise); the slice's own lenses replace the project's; a brief committed after the reviewed commit is stated and warned (`W_BRIEF_AFTER`).
- The engine pins the packet's commit on the review step. The returned record must name that commit and slice; a mismatch goes back once. The engine, not the reviewer, sets the reviewer model and records valid `caster.review/1` output through `review record`.
- An interactive Agent launch compares the SHA-256 of the reviewer's prompt with the recorded packet hashes; any other prompt is denied (R-REV-03). SubagentStop validates and stores its returned record.
- The reviewer's Bash calls pass an allowlist: git read verbs, read-only utilities, read-only caster ops (except the specialists' reads, `specialist list`, `specialist show`, `proof show` and `evidence file`) and the configured `test_commands`, with redirections only into `build/<ID>/` (R-REV-01).
- Reads of the reviews dir, DECISIONS and the ops dir are denied to reviewers and digests (R-REV-02). The engine drops any decisions or fix record a reviewer tries to return.
- `caster review show <ID> --digest` gives a short digest; `caster review check <ID>` reports undecided findings.
- A moved lane branch flags the slice `stale_review`; `caster next` proposes a re-review instead of a merge, and `caster merge stage` refuses with `REVIEW_STALE`.
- With `review.commit_rendered = true`, the merge commits the rendered review to `docs/process/reviews/` in a fixed layout, with one line per finding and its decision.

## What it costs when skipped

A reviewer who sees another agent's opinion tends to confirm it, and a reviewer who can edit tends to fix what it should report. Either way the review stops being independent evidence, and the merge rests on the lane's own word. The origin project ([case study](case-study.md)) ran blind reviews before its serialized merges; the pinned packet, commit and read denials make blindness a check rather than a convention.
