# 09. Merge and push

**Principle.** Integration is serial and gated. One merger at a time brings one reviewed slice into one integration branch, the merge re-runs the gate and the acceptance under the trusted config, and one checked command publishes the result.

## Rule

- **One integration branch** (`main` by default), merged in its own worktree or the main checkout.
- **One merge at a time.** A second slice waits until the first is finished or aborted.
- **Only reviewed, decided, fresh work merges**: a review exists, every finding is decided, and the lane branch has not moved since the review's commit.
- **Protected paths stay protected.** A lane commit that touches config, hooks, workflows, agent instructions, briefs, plan, STATUS, DECISIONS or reviews is refused unless the owner allows that slice and those paths.
- **The merger applies `fix` items**, verifying each claim first, or hands them to `caster:fixer`. On a conflict it stops and reports with `file:line`.
- **The merge re-runs acceptance and gate** on the merged tree, with the brief and the verify command read from the integration branch.
- **Generated files are regenerated twice**; the second run must leave no diff.
- **Merges are batched**: the orchestrator merges every ready slice before it launches new work.
- **`caster push` is the only route to the remote**, for every agent, the orchestrator included: the private origin, the integration branch, a fast-forward, a gate pass for HEAD's tree, never forced, never from a subagent.

## How caster enforces it

- `caster merge plan <ID>…` previews the merge; `caster merge stage <ID>`, in the integration worktree:
  1. refuses on a dirty tree or while another slice is staged (the merge lock);
  2. refuses with `REVIEW_STALE` when the lane moved after the review;
  3. refuses with `PROTECTED_PATH_TOUCHED` (exit 6), naming the paths, when a lane commit touches `[guard] protected_paths` read from the integration branch; only the owner act `caster allow-protected <ID> --path GLOB` on a terminal, or the typed prompt `allow-protected <ID>`, lifts it (R-LANE-04);
  4. cherry-picks the lane commits without committing;
  5. runs `[merge] regen` twice and fails with `REGEN_DIRTY` if the second run changes anything;
  6. prints the FIX list.
- `caster merge finish <ID> --summary "<text>"` requires a clean `review check`, re-runs the acceptance `run:` lines under the merger's policy (R-ACC-01), runs the gate with `verify` from the integration HEAD before the merge (R-GATE-01), appends the STATUS line, renders the review, commits with the merge subject and trailers through the hook, and records `merged`. `caster merge abort <ID>` backs out.
- The merger writes only inside the integration worktree (R-PATH-03), and history on protected branches is never rewritten (R-GIT-03).
- `caster push` refuses with `PUSH_REMOTE` or `NOT_PRIVATE` unless every condition holds. `[git] require_private` says how privacy is known:
  - `"verify"` (default): checked through the forge CLI, cached for 24 hours per remote URL; a changed URL or a missing check refuses;
  - `"attest"`: an owner act `caster attest-private --remote R` for that exact URL;
  - `false`: no check, for public projects.
- It pushes one explicit refspec with `push.default=nothing`, no tags, no submodules and never force, and records `pushed`. R-GIT-01 denies raw `git push`, `gh repo sync` and `gh pr merge` to every hook-observed role; `.caster/hooks/pre-push` catches humans who push by hand.
- `caster push --plan` shows what would be pushed without pushing.

## What it costs when skipped

Two merges at once can each pass their gate and still break the integration branch together. A merge that trusts the lane's gate record trusts the lane. A push from the wrong branch, to the wrong remote or with force publishes what nobody reviewed. The origin project ([case study](case-study.md)) serialized merges into one integration branch from the start, and moved merging from the orchestrator to a subagent once the orchestrator's share of spend, about two thirds, was measured.
