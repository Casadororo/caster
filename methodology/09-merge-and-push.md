# 09. Merge and push

**Principle.** Integration is serial and gated. The engine brings one reviewed slice into one integration branch, the merge re-runs the gate and the acceptance under the trusted config, and one checked command publishes the result.

## Rule

- **One integration branch** (`main` by default), merged in its own worktree or the main checkout.
- **One merge at a time.** A second slice waits until the first is finished or aborted. The engine never stages over a merge already staged, whether its own, the owner's or one left behind.
- **Only reviewed, decided, fresh work merges**: a review exists, every finding is decided, and the lane branch has not moved since the commit the review covers.
- **Protected paths stay protected.** A lane commit that touches config, hooks, workflows, agent instructions, briefs, plan, STATUS, DECISIONS or reviews is refused unless the owner allows that slice and those paths.
- **A clean merge is mechanical.** The engine runs `merge stage` and `merge finish`; `next` exposes the merge action as `caster merge stage <ID>`.
- **FIX items and conflicts become a fix step.** The fixer merges the integration branch into the lane worktree, verifies and applies the allowed items, commits through `caster lane commit` and reports. No agent edits the main checkout.
- **A fix carries no unreviewed content.** Beyond the integration branch's own content, only FIX files, tests beside them and paths left conflicted by the merge may differ. An out-of-scope fix goes back to review rather than merging.
- **The merge re-runs acceptance and gate** on the merged tree, with the brief and the verify command read from the integration branch.
- **Generated files are regenerated twice**; the second run must leave no diff.
- **Merges are batched**: the ranking of `next` puts every ready merge before new work.
- **`caster push` is the only route to the remote**: the private origin, the integration branch, a fast-forward, a gate pass for HEAD's tree, never forced, never from an agent step.

## How caster enforces it

- `caster merge plan <ID>…` previews the merge; `caster merge stage <ID>` refuses a dirty tree or another staged slice, a stale review, undecided findings or unallowed protected paths, then stages the reviewed lane content and runs `[merge] regen` twice.
- A lane without a merge commit is cherry-picked. After a fix merged the integration branch into the lane, the engine stages a squash of the fixed head so the conflict resolution is kept. The review covers the recorded fixed head without a second review.
- `caster merge finish <ID> --summary "<text>"` re-runs acceptance under the merge policy (R-ACC-01), runs the gate with `verify` from the integration HEAD before the merge (R-GATE-01), appends STATUS, renders the review, commits through the hook and records `merged`. `caster merge abort <ID>` backs out; the engine aborts only a stage it made itself.
- An action that fails twice in a row is left to the owner, with the last error in `engine status`; starting the engine again retries it. A clean merge is followed by mechanical cleanup of the engine's own lane worktree, branch and scratch dir.
- History on protected branches is never rewritten, and no replace ref stands in for reviewed content (R-GIT-03).
- `caster push` refuses with `PUSH_REMOTE` or `NOT_PRIVATE` unless every condition holds. `[git] require_private` says how privacy is known:
  - `"verify"` (default): checked through the forge CLI, cached for 24 hours per remote URL;
  - `"attest"`: an owner act `caster attest-private --remote R` for that exact URL;
  - `false`: no check, for public projects.
- Push uses one explicit refspec with `push.default=nothing`, no tags, no submodules and never force. R-GIT-01 denies raw pushes to every hook-observed role; `.caster/hooks/pre-push` catches humans who push by hand.

## What it costs when skipped

Two merges at once can each pass their gate and still break the integration branch together. A merge that trusts the lane's gate record trusts the lane. A push from the wrong branch, to the wrong remote or with force publishes what nobody reviewed. Mechanical merges keep those checks in caster, while lane-only fix steps keep agent writes away from the integration checkout.
