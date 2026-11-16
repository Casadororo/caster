# The orchestrator as a background job

The orchestrator is one Claude Code session that decides what runs next and delegates it. It runs as a background job, so it survives closed terminals, and the owner looks in on it from the cockpit or any terminal. This guide starts it, explains its loop, and lists what it may not do. The rules behind it are in [Roles](../methodology/02-roles.md), [The owner](../methodology/10-owner.md) and [Economy](../methodology/11-economy.md).

## Start it

Only the owner starts the orchestrator. From a terminal in the project:

```sh
caster up
```

`up` is an owner act. It writes a one-time token to the ops dir (valid for 10 minutes), starts a Claude Code background session with the prompt `/caster:orchestrate <token>`, and prints the job's short ID. The session becomes the orchestrator only by presenting that token, which is consumed on first use; a session that merely types the same words later gets nothing.

The alternative is to type `/caster:orchestrate` yourself in an interactive Claude Code session. The prompt hook registers the session only when the prompt is the owner's own: not in a session started by an agent, not in a print or SDK session, and not when the prompt carries the marker of a relayed message.

Check what is running with:

```sh
caster session list
caster status --card
```

## The loop

The `/caster:orchestrate` skill gives the orchestrator one loop:

1. Read the status card (`caster status --card --json`, or the MCP `status` tool). It is 1,500 characters or fewer.
2. Ask for the next actions (`caster next`, or the MCP `next` tool). Each action carries a ready `do` payload: the exact Agent launch, command or decision to make.
3. Do the top action with its payload.
4. Repeat.

`next` ranks deterministically: a push owed, merges ready, findings to decide, reviews to run, cut lanes to resume, stalled lanes or runs to check, launches, briefs to write, and owner questions (shown, never acted on). It never proposes a launch during a hold, above `max_parallel`, or when the slice's `touches` overlap a running lane's. Nor does it propose a brief or a launch for a slice whose plan `depends` has not merged: those slices are listed under `waiting` in `caster.next/1`, each with what it waits on (and the same list is in `caster.status/1`, which the cockpit reads).

Habits the skill enforces:

- **Merge before launching.** Every ready slice is merged before new work starts.
- **Push with `caster push`**, never with git.
- **Report to the owner in five lines**, in the owner's language.
- **Ask with a default.** A question goes to the owner through `ask_add` with options and a default, and the orchestrator keeps working on the default until the answer arrives.
- **Nothing new starts on hold.** A hold lasts until the owner says go, even across days.

## Keep its context small

The orchestrator is the session every other one waits on, and every line it reads is paid again on each later turn. So:

- it reads the card and `next`, never diffs, logs or long files;
- reading goes to `caster:digest`, which returns ten lines or fewer with `file:line`;
- briefs go to `caster:brief-writer`, merges to `caster:merger`.

The context guard (R-CTX-01) denies the orchestrator full diffs, patches and long reads and points at the digest agent instead. `[orchestrator] context_guard` sets it to `deny` (the default), `warn` (a permission prompt instead of a denial) or `off`, and `max_read_lines` (200) sets what counts as long.

## What it may not do

| It may not | Because | What stops it |
|---|---|---|
| make an owner act | only the owner decides | R-OWN-01, R-OWN-02 |
| push with raw git | one checked route to the remote | R-GIT-01 |
| start, attach to or resume Claude sessions | sessions it starts escape the team's hooks and budget | R-CLAUDE-01 |
| message a workflow agent | it forks a second live copy | R-WF-01 |
| launch a reviewer with its own prompt | the review would no longer be blind | R-REV-03 |

The orchestrator may run `caster run` for an executor with the Bash tool's background option; that is its own background task, and Claude Code's completion notice tells it when the run ends. caster itself never sends the orchestrator anything (R-SEND-01).

## Look in on it

- `caster cockpit` shows the orchestrator's session, what needs you, the work and the budget ([The cockpit](cockpit.md)).
- `caster owner state` lists the hold, open questions and gates waiting for sign-off.
- `caster next` from any terminal shows what the orchestrator should be doing.

## Stop or pause it

Type `hold` (or `pause`, with an optional reason) into its session, run `caster hold --reason "…"` in a terminal, or press `H` in the cockpit. Running lanes finish; nothing new starts until `go`. If its session ends on a usage limit, see [Recovering from a cut](recovering-from-a-cut.md).
