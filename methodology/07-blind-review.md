# 07. Blind review

**Principle.** A reviewer checks claims against code, and never sees opinions. The lane says what it did; the reviewer verifies it at the exact commit, with evidence, without knowing what anyone else thinks of the work.

## Rule

- **Every lane commit is reviewed** before it merges, by `caster:reviewer` on the mid-size model.
- **The prompt is a packet of claims**: the slice ID, the commit, the brief's goal and acceptance, the lane's report, and the lenses to apply. It carries no opinion of the orchestrator, no earlier review and no decision.
- **The reviewer reads the code at the commit**, read-only, and may run the configured test commands. It does not write, and it does not read other reviews or decisions.
- **Each lens gets a score** on the project's scale. The default lenses are correctness, tests, architecture, blast radius, security, and docs and scope, scored out of 10.
- **Each finding is evidence, not taste**: severity (`MUST`, `SHOULD` or `NICE`), lens, `file:line`, a summary, the evidence, a concrete failure scenario and a proposed fix. At most `max_findings` (12).
- **The verdict** is `merge`, `merge_with_fixes`, `rework` or `diagnose`.
- **Reviewers can be wrong.** A finding is a claim to verify, not an order ([08](08-decisions.md)).
- **A review covers one commit.** If the lane branch moves after the review's commit, the review is stale and the slice is reviewed again.

## How caster enforces it

- `caster review packet <ID> --sha SHA` builds the packet from claims only and records its hash. It needs the integration branch and the brief committed on it (`BRIEF_UNCOMMITTED` otherwise); the slice's own lenses (`[[slice]] lenses` in the plan) replace the project's; a commit the integration branch already contains is reviewed as a whole tree; a brief committed after the reviewed commit is stated in the packet and warned (`W_BRIEF_AFTER`). The Agent launch hook compares the SHA-256 of the reviewer's prompt with the recorded packet hashes; any other prompt is denied, with the packet text in the reason when it fits (R-REV-03).
- The reviewer's Bash calls pass an allowlist: git read verbs, read-only utilities, read-only caster ops and the configured `test_commands`, with redirections only into `build/<ID>/` (R-REV-01). `sed -i`, `cp`, `tee`, `rm` and `python -c` fail by default.
- Reads of the reviews dir, DECISIONS and the ops dir are denied to reviewers and digests, through the Read, Grep and Glob tools and through Bash arguments (R-REV-02).
- The reviewer returns `caster.review/1` JSON in a fenced block. SubagentStop extracts and validates it, writes the record and appends `review.recorded`; an invalid record is blocked once with the schema error. `caster review record <ID> --stdin` records one by hand.
- `caster review show <ID> --digest` gives the orchestrator a short digest; `caster review check <ID>` reports undecided findings.
- A moved lane branch flags the slice `stale_review`; `caster next` proposes a re-review instead of a merge, and `caster merge stage` refuses with `REVIEW_STALE`.
- With `review.commit_rendered = true`, the merge commits the rendered review to `docs/process/reviews/` in a fixed layout: a title with the commit and model, a scores line with the verdict, a confirmed line, and one line per finding with its decision.

## What it costs when skipped

A reviewer who sees the orchestrator's opinion tends to confirm it, and a reviewer who can edit tends to fix what it should report. Either way the review stops being independent evidence, and the merge rests on the lane's own word. The origin project ([case study](case-study.md)) ran blind reviews before its serialized merges; the packet hash and the read denials make blindness a check rather than a convention.
