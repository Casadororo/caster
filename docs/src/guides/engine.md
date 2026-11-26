# The engine

The engine is one caster process per project. It runs the loop that `caster next` defines: mechanical steps run in caster itself, and only work that needs reasoning starts a short `claude -p` session. The process outlives the app's window. The rules behind it are in [Roles](../methodology/02-roles.md), [The owner](../methodology/10-owner.md) and [Resilience](../methodology/12-resilience.md).

## Start, status and stop

Only the owner starts or stops the engine. In the app, use **Start…**, **Stop…** or **Resume engine…** on Overview's Engine panel. Each has a native confirmation. From your own terminal:

```sh
caster engine start
caster engine status
caster engine stop
```

`start` launches `caster-engine run` detached and hands it a single-use start token. A live engine or a fresh unfinished start refuses another with `RUN_ACTIVE`. An engine that cannot take its lock within 20 seconds is stopped and the start fails.

`status` shows the state word and reason, the running steps newest first, waiting questions and a usage-limit reset when one applies. `stopped`, `running`, `held`, `waiting` and `limited` are normal states. `interrupted` means state says the engine was running but no live engine holds its lock; start it again to recover.

`stop` writes a stop request and waits for the lock to be released. Running agent trees are cancelled and their steps stay resumable. Worktrees, branches and step records remain on disk.

## The tick and the step records

The engine polls every two seconds. Each tick reads the hold, budget verdict and questions, computes `next`, reconciles running steps, starts what may start and writes its state. Everything lives under the project's ops dir:

- `engine.lock`: the live process and its start;
- `state.json`: state, reason, last tick and any limit hold;
- `steps/<step>.json`: one step's kind, slice, attempt, state, agent, questions, result, cost and error;
- `steps/<step>.jsonl`: an agent step's stream.

The app reads the same records. Overview shows running steps and Next up; Agents lists running, waiting and finished steps with their streams; Needs you lists owner questions.

## Mechanical steps

No model runs for these:

- creating a lane worktree and running `lane setup`;
- writing, linting and committing a returned brief;
- adding checked slices from a plan;
- recording a review, decisions or a lane report;
- staging and finishing a clean merge, then cleaning the engine's own lane;
- pushing through `caster push`.

The engine never runs a shell command a model wrote. Structured agent output is validated and applied through caster's operations.

## Agent steps

| Step | Plugin role | Where | What it returns |
|---|---|---|---|
| plan | `caster:planner` | main checkout, read-only | the first milestone's slices |
| brief | `caster:brief-writer` | main checkout, read-only | one brief's text |
| build | `caster:lane` | its lane worktree | code committed through the gate, then the lane report |
| review | `caster:reviewer` | the lane worktree, read-only | `caster.review/1` |
| decide | `caster:decider` | the lane worktree, read-only | one decision per open finding |
| fix | `caster:fixer` | the lane worktree | allowed fixes committed through the gate, then the lane report |

A malformed or refused output goes back to the same session once. A stall resumes once; a second stall or the role's timeout fails the step. An action that fails twice in a row is left to the owner, with its last error in `engine status`; starting the engine again retries it.

## Holds and the budget

An owner hold starts nothing new, mechanical or agent, until go. A budget `hold` starts no agent step but lets mechanical work continue; `slow` skips new opus-role steps. Running steps finish their current turn unless the owner stops the engine.

Hold, go and the other owner acts are available in the app, as terminal commands and as exact typed forms in the owner's own interactive session. No engine step can perform one.

## Questions

An agent asks through MCP `ask_add`, with a default and the slices the question blocks. If it can proceed with the default, it does. Otherwise its final line is `Status: waiting on Q<n>` and the step becomes `waiting_owner`; blocked slices do not launch, while unrelated work continues.

Answer in Needs you or with `caster ask answer`. Once every question a step waits on is answered, the engine resumes its session with those answers. **Send answers…** (`caster ask release`) resumes waiting steps immediately; an unanswered question takes its default, or the agent is asked to choose when there is none. Nothing needs to be pasted into another session.

## Usage limits

A confirmed Claude usage-limit error makes the cut step `limited` and holds new agent work until the reset. Mechanical work continues. After the reset, the engine resumes the cut session with a fresh step token.

A step resumes after at most five cuts. Five unbacked limit hits since a successful agent step leave the engine limited with no automatic reset. Starting the engine again is the owner's way to clear a persisted limit hold.

## Recovery after a cut or crash

Start an interrupted engine again. For each recorded agent step it:

1. follows the JSONL stream if the pid and process start time still match;
2. applies a final result already written;
3. resumes a lost agent once, or fails it after a second loss.

A step cancelled by Stop resumes without spending that one recovery. An interrupted mechanical step fails, and `next` derives what remains. See [Recovering from a cut](recovering-from-a-cut.md) for interactive lanes and workflows outside the engine.
