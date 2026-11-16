# Your first slice

This guide takes one slice, `T1`, from plan to push. Run it once end to end, with the orchestrator or by hand, before running lanes in parallel. It assumes an [adopted](../start/adopt.md) project with a working gate. Each step names who normally does it.

## 1. Plan the slice (orchestrator)

A project that ran the README quickstart already has `T1` planned and its brief skeleton written; it starts at step 2 with `caster brief lint T1` (or plans its next slice under another ID). Otherwise:

```sh
caster slice new T1 --title "Parse the config file" --commit
caster slice show T1
```

A slice is 3 to 4 hours of agent work with one goal and a numeric acceptance. Anything bigger is split; anything with an unknown cause starts as a spike (`--mode spike` below).

## 2. Write and commit the brief (brief-writer)

The orchestrator launches `caster:brief-writer`, or you type `/caster:brief T1`. The brief writer:

```sh
caster brief new T1 --mode full     # skeleton at docs/process/briefs/T1.md
caster brief lint T1                # repeat until clean
caster brief commit T1 -m "Parse the config file"
```

A brief has fixed sections (Goal, Inputs, Behaviours, Code map, Acceptance, Out of scope, Coordination, Stop rule, Effort), 400 words of prose or fewer, and an acceptance block:

````markdown
```acceptance
run: cargo test -p parser
entry: tests/cli.rs::parses_through_main
bar: p95_ms <= 50
```
````

`run:` lines are executed at merge, so lint rule BR009 refuses any that use the network, `git push`, `git config` or a credential path. `brief commit` commits the brief on the integration branch with the subject `Brief T1: Parse the config file` and the `Caster-Slice` and `Caster-Stage` trailers. Only the committed brief counts.

## 3. Launch the lane (orchestrator)

```sh
caster lane plan T1
```

prints the exact launch: the agent type `caster:lane` and a prompt such as

```
Slice T1. Brief docs/process/briefs/T1.md (sha 3f2a91c0). Base 4be1c07. Picks: none.
```

The orchestrator launches an Agent subagent with that type and prompt, in its own worktree. The launch hook checks that the brief is committed and lints clean, that no hold is active and that the budget allows it, then records the launch.

## 4. Build (lane)

The lane follows its contract:

1. `caster lane setup --id T1`, then `git status && git log -3`, then read only the brief;
2. build;
3. test through the entry point the brief names;
4. `caster lane commit T1 -m "Parse the config file"`, which runs the gate first (or reuses a pass for the staged tree), then commits with the main checkout's hooks, which find the pass;
5. end with the report.

Every command runs in the foreground. `lane commit` runs or waits on the gate for at most 540 s per call: a verify with steps continues from its first unfinished step when the same `lane commit` runs again, and a gate longer than `detach_after_min` runs detached, so the error names `caster gate wait --timeout 540` and then the `lane commit` to repeat. A failed gate names its step, keeps its log under `<git common dir>/caster/gate/` and prints the log's tail; nothing is committed. A fast pass (the docs-only gate) never answers `caster gate run --full`, nor a `lane commit` of a change outside `gate.fast_paths`. The report is the lane's last message, ten lines or fewer:

```
Slice: T1
Commit: 9c1e2d4
Accepted: yes
Changed: src/parser.rs, tests/cli.rs (+212 -18)
Numbers: p95 41 ms (bar 50); 34 tests
Deviations: none
Open: none
Gate: passed full 3m12s
```

The SubagentStop hook records it. `caster lane show T1` prints it back.

## 5. Review (orchestrator, reviewer)

```sh
caster review packet T1 --sha 9c1e2d4
```

builds the review packet from claims only (the brief's goal and acceptance, the report, the lenses) and records its hash. The orchestrator launches `caster:reviewer` with exactly that packet as the prompt; any other prompt is denied (R-REV-03). The reviewer reads the code at the commit, may run the configured test commands, and returns a `caster.review/1` record that the SubagentStop hook stores.

```sh
caster review show T1 --digest
```

## 6. Decide (orchestrator)

Every finding gets a decision with a reason:

```sh
caster review decide T1 1 fix --reason "the empty-file case is real"
caster review decide T1 2 later --reason "needs the new error type from T3"
caster review check T1              # exits 10 while a finding is undecided
```

See [Reviews and decisions](reviews-and-decisions.md).

## 7. Merge (merger)

The orchestrator launches `caster:merger`, which works in the integration worktree:

```sh
caster merge plan T1
caster merge stage T1               # cherry-picks the lane commits, prints the FIX list
# apply each FIX item after checking its claim, or hand it to caster:fixer
caster merge finish T1 --summary "config file parsed"
```

`merge finish` re-runs the acceptance `run:` lines and the gate on the merged tree, with the brief and the verify command read from the integration branch, appends the STATUS line, commits the rendered review and the merge, and records the slice as merged. See [Merges](merges.md).

## 8. Push (orchestrator)

```sh
caster push --plan
caster push
```

`push` is the only route to the remote: the private origin, the integration branch, a fast-forward with a gate pass for HEAD's tree, never forced.

## 9. Look back

```sh
caster slice explain T1
caster status --card
```

`slice explain` prints the evidence behind each stage: the brief commit, the lane report, the gate record, the review, the merge commit and the push. STATUS has one line for the slice:

```
- 2026-11-01 T1 merged (claude 9c1e2d4): config file parsed. Review 47/60; 1 fixed, 1 later.
```
