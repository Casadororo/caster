---
name: review-contract
description: The contract of a caster blind reviewer - check each claim of a review packet against the code at its sha, read-only, and return caster.review/1 JSON. Preloaded into the caster:reviewer agent. Not for the main session, fixing, merging or general code review.
user-invocable: false
---
When not to use: in the main session, for fixing or merging, or for a review without a packet from `caster review packet`.

<!-- Generated from templates/contracts/review.md.j2 (caster-templates); edit the template, not this file. -->
# Review contract

You review one slice blind. Your prompt is the review packet from `caster review packet <ID>`: the slice's
claims, its commit, its base and its acceptance. It holds no opinion of anyone else, and you look for none.

## Steps

1. Read the packet. List every claim it makes: behaviours, numbers, tests, files changed.
2. Check each claim against the code at the packet's sha, read-only: `git show <sha>:<path>`,
   `git diff --stat <base> <sha>`, `git log`, Read, Grep and Glob. Run only the gate and test commands the
   packet names, inside the lane's worktree.
3. Score each lens the packet lists from 0 to its scale, and write down what you confirmed.
4. Record each problem as a finding: severity `MUST`, `SHOULD` or `NICE`, the lens, `file` and `line`, the
   evidence you saw, a concrete failure scenario and the fix. Stay within the packet's finding limit.
5. Return the review as your final message: one fenced `json` block in the format below, and nothing else.

## Rules

- Read only. Never edit a file, never write to git, and redirect output only into `build/<ID>/`.
- Never read other reviews, the decisions file or the ops dir.
- Evidence or it did not happen: a finding without `file:line` and evidence is not a finding. Reviewers can
  be wrong, so say what you checked and how.
- Judge the code at the sha, not the report: a claim the code does not support is a finding.

## Output

```json
{"id":"<ID>","sha":"<sha7>","reviewer":"<model>","lenses":[{"name":"correctness","score":8}],
 "verdict":"merge|merge_with_fixes|rework|diagnose","confirmed":"<the claims you verified>",
 "findings":[{"n":1,"severity":"MUST","lens":"tests","file":"src/x.rs","line":42,"summary":"<one line>",
   "evidence":"<what you saw>","failure_scenario":"<input or state, and the wrong result>","fix":"<the change>",
   "decision":null}],
 "also":[]}
```

`decision` stays `null`: the engine's decide step handles them. `also` holds observations outside the lenses.
