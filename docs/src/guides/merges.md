# Merges

Integration is serial and gated: one merger brings one reviewed slice into one integration branch, the merge re-runs acceptance and the gate under the trusted config, and `caster push` publishes the result. The rules are in [Merge and push](../methodology/09-merge-and-push.md) and [Gates](../methodology/06-gates.md).

## Who merges, and where

The orchestrator launches `caster:merger` (the mid-size model, escalating to the large one on a conflict). The merger works only inside the integration worktree (R-PATH-03): `[git] integration_worktree`, or the main checkout when that is empty. It never pushes.

The orchestrator batches merges: every slice that is reviewed, decided and fresh is merged before new lanes start. `caster next` lists them as `merge` actions.

## Preview

```sh
caster merge plan T1 T2
```

shows, for each slice, whether it is ready, what blocks it, the commits that would be picked, and the protected paths those commits touch.

## Stage

```sh
caster merge stage T1
```

1. Refuses on a dirty tree, or while another slice is staged (one merge at a time). A hold does not block merges: finished work may still land.
2. Refuses with `REVIEW_STALE` when the lane branch moved after the review's commit.
3. Refuses with `PROTECTED_PATH_TOUCHED` (exit 6) when a lane commit touches a protected path, naming the paths.
4. Cherry-picks the lane commits without committing (for an executor, the fetched `refs/caster/<executor>/<ID>`).
5. Runs `[merge] regen` twice, if set; the second run must change nothing, or it fails with `REGEN_DIRTY`.
6. Prints the FIX list.

### Protected paths

`[guard] protected_paths` covers the process itself: `caster.toml`, `.caster/**`, Claude Code settings, workflows, `.gitattributes`, `AGENTS.md`, `CLAUDE.md`, briefs, the plan, STATUS, DECISIONS and reviews. The list is read from the integration branch, never from the lane. When a slice legitimately needs one of them, only the owner can allow it, for that slice and those paths:

```sh
caster allow-protected T7 --path ".github/workflows/**"
```

on a terminal, or by typing `allow-protected T7` into the orchestrator's session. Then stage again.

## Apply the fixes

For each `fix` decision, the merger checks the claim against the code and then fixes it, or hands the item to `caster:fixer`. A claim that turns out wrong is reported with its evidence instead of being applied. On a conflict, the merger stops and reports with `file:line`; nobody resolves a conflict by guessing.

## Finish

```sh
caster merge finish T1 --summary "config file parsed"
```

1. Requires a clean `caster review check T1`.
2. Re-runs the acceptance `run:` lines on the merged tree. The brief is read from the integration branch, and each line passes lint rule BR009 and the merger's policy before it is spawned (R-ACC-01); a denied line fails with `POLICY_DENIED`.
3. Runs the gate with `verify` read from the integration HEAD before this merge, so a staged change to `caster.toml` cannot weaken the gate that judges it (R-GATE-01). This run is the authority; the lane's own gate record is only a convenience. A failed run fails with `GATE_FAILED`, naming the slice, the failing step and the run's kept log, with the log's tail.
4. Appends the STATUS line, renders the review into `docs/process/reviews/`, and commits with the merge subject and trailers through the hook:

   ```
   T1 merged (claude 9c1e2d4): config file parsed

   Caster-Slice: T1
   Caster-Stage: merge
   Caster-Source: 9c1e2d4…
   Caster-Executor: claude
   ```

5. Records the slice as merged.

To back out a staged merge:

```sh
caster merge abort T1
```

## Cleaning up after merges

```sh
caster lane clean --merged --plan
caster lane clean --merged
```

`lane clean --merged` removes the worktrees of merged lanes, then the build caches of merged slices in the main checkout: the `paths.scratch` dirs (`build/T1`, and `build/T1-review` beside it), each holding a cargo target dir of several GB. Only a directory whose name is a slice ID, or a slice ID followed by a character that is not a letter or a digit, counts, and it belongs to the longest such ID (`build/T10` is never `T1`'s). It is removed only when the ledger or a merge commit on the integration branch says that slice merged, no live lane builds it (a lane whose worktree this clean removes is not live), git tracks no file in it and it is not a link. `--plan` lists the caches with their sizes, exactly as the real run would remove them, and removes nothing. `caster doctor` reports the caches' total size (`WT003`) and warns over 64 GB.

## Push

```sh
caster push --plan
caster push
```

`push` is the only route to the remote for every agent, the orchestrator included (R-GIT-01). It refuses with `PUSH_REMOTE` or `NOT_PRIVATE` unless:

- the remote is `[git] remote` and matches `remote_url` when one is set;
- the remote is known to be private, per `[git] require_private`:
  - `"verify"` (default): checked through the forge CLI (`gh` for GitHub) and cached for 24 hours per remote URL;
  - `"attest"`: the owner has run `caster attest-private --remote origin` for that exact URL;
  - `false`: no check, for public projects;
- the branch is the integration branch and the push is a fast-forward;
- a gate pass exists for HEAD's tree;
- the caller is not a subagent.

It pushes one explicit refspec, with no tags, no submodules and never force, and records `pushed`. The generated `.caster/hooks/pre-push` applies the same remote, ref and fast-forward checks to humans who push by hand.

## Generated files

If the project generates files (schemas, docs, lockfiles), set `[merge] regen` to the command that regenerates them. `merge stage` runs it twice and refuses when the second run still changes something, so a merge never lands with stale generated files.
