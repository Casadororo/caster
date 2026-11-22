# Your first slice

This guide follows one slice, `T1`, from plan to push through the engine. Run it once end to end before raising concurrency. It assumes an [adopted](../start/adopt.md) project with a working gate and a committed adoption.

## 1. Start the engine

In the app's Overview, confirm **Start…**, or run this owner act in your terminal:

```sh
caster engine start
```

If the plan is empty, a read-only `caster:planner` step returns the first milestone's slices. The engine checks their IDs, titles and dependencies, then adds each with `caster slice new <ID> --commit`. To plan T1 yourself instead:

```sh
caster slice new T1 --title "Parse the config file" --commit
```

## 2. Write and commit the brief

A brief step gives `caster:brief-writer` the plan entry and any skeleton from `caster brief new T1`. The agent returns the brief; the engine writes it, lints it and commits it on the integration branch. Only the committed brief counts.

A brief has fixed sections, 400 words of prose or fewer, and an executable acceptance block:

````markdown
```acceptance
run: cargo test -p parser
entry: tests/cli.rs::parses_through_main
bar: p95_ms <= 50
```
````

Lint rule BR009 refuses `run:` lines that use the network, `git push`, `git config` or a credential path. To inspect the result:

```sh
caster brief show T1
caster brief lint T1
```

## 3. Build in a lane

The engine creates `lane/T1` in its worktree area, runs `caster lane setup --id T1`, then starts `caster:lane` with the unchanged prompt from `caster lane plan T1`.

The lane reads the brief, builds, tests through its entry point and commits with `caster lane commit T1 -m "Parse the config file"`. That commit runs the project gate. The lane ends with a report of ten lines or fewer:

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

The engine records that report. The app's Agents screen shows the step's stream while it runs.

## 4. Review blind

A review step gives `caster:reviewer` exactly the recorded claims packet from `caster review packet T1 --sha 9c1e2d4`. The reviewer reads the pinned commit in the lane worktree, runs only allowed read or test commands, and returns `caster.review/1` as structured output.

The engine checks the slice and commit, drops any attempted decisions, and records the review. Read its short form with:

```sh
caster review show T1 --digest
```

## 5. Decide every finding

A read-only `caster:decider` step returns `fix`, `no-change` or `later`, with a reason, for every open finding. A MUST finding must be fixed. The engine records each decision with `caster review decide`.

```sh
caster review check T1
```

exits 10 while anything is undecided. See [Reviews and decisions](reviews-and-decisions.md).

## 6. Fix if needed, then merge

FIX items or a merge conflict start a `caster:fixer` step in the lane worktree. The fixer merges the integration branch into the lane, verifies each claim, applies only allowed changes and commits through the gate. The engine records the fixed head only when no unreviewed content comes along.

Otherwise the merge is mechanical: the engine runs `caster merge stage T1`, then `caster merge finish T1 --summary "config file parsed"`. Finish re-runs acceptance and the gate under the integration branch's config, writes STATUS, renders the review, commits and records the merge. See [Merges](merges.md).

## 7. Push and sign off

The engine pushes through the checked route:

```sh
caster push --plan
caster push
```

Push requires the configured private origin, the integration branch, a fast-forward and a gate pass for HEAD's tree, never force. If no private origin was set during adoption, finish that step in the app first.

The owner signs off any declared owner gate in Needs you, in a terminal with `caster signoff <GATE>`, or in the owner's own interactive session.

## 8. Look back

```sh
caster slice explain T1
caster engine status
caster status --card
```

`slice explain` prints the evidence behind each stage: plan, brief, lane report, gate, review, decisions, merge and push. STATUS keeps the merge summary and review numbers.
