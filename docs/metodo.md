# The development method, measured (2026-12-15)

The owner asked why a feature of caster takes weeks, how the way caster is built with Claude Code compares with a
sibling project that shipped in hours, and what to cut. This page measures the last five features of 0.3, compares
them with that project's recipe and lists the cuts with their measured cost. It is a plan: on 2026-12-15 the owner
asked for plans only, so no cut is applied; the cheap ones are drafted and wait for the owner's yes.

## In short

- **The machine worked 17% of the time.** From 2026-12-04 20:00Z to 12-13 23:18Z (219 calendar hours), some agent
  or the orchestrator session was working for 38 hours. For 84 hours nothing ran because, after a usage limit reset,
  nobody restarted the work; 69 hours were the owner's hold; 19 hours were inside a usage limit.
- **When agents worked, they mostly waited for cargo.** In the 35 hours with a subagent active, at least one waited
  on a build or a gate for 23 hours. With three or four lanes at once, a commit gate on `caster-engine` took a
  median of 1,173 s, three times the 392 s of one change at a time.
- **The rules are not the cost.** The part of every session's start the repository controls (CLAUDE.md and
  AGENTS.md) was about 2,900 tokens of about 39,000; the rest is the owner's account (connector tool names, plugin
  skills). The drafted slimming (about 2,200 tokens) would make the rules clearer, not the work faster.
- **The agent already does not stop to ask.** No AskUserQuestion and no turn ending on a question in 1,002 turn
  ends since 11-26 (527 of the orchestrator, 475 of subagents); what waits for the owner is the restart after a limit
  and the hold.

Confidence: high for the calendar and gate figures (git, the gate log, transcript timestamps); medium for rework,
since failed gates are not logged.

## What was measured, and how caster differs from the briefing

The briefing assumes GitHub pull requests and hosted CI. caster has neither, so its terms map like this:

| Briefing | caster |
|:-|:-|
| A pull request | One commit on a branch in a git worktree, through the commit gate (the pre-commit hook) |
| CI | The commit gate on the packages a commit touches; the full gate (`sh scripts/gate.sh`) once per batch |
| Merge | A fast-forward push to `foundation` after a full gate pass, often several commits at once (a batch) |
| CI duration and failures | `<git common dir>/gate.log` holds passes only (`pass <tree> <mode> <seconds> <time>`); failures are counted from the handoff log |
| A feature | A group of 0.3 slices (`SP<n>.<x>` in commit subjects) or the acceptance passes |

The five features measured are the last ones whose start and landing can be delimited:

- **PROOF**: the proof step and its merge refusals, SP13.a–d and SP14.a–c.
- **SP15**: per-item rubric review and the evidence viewer, SP15.a–e.
- **SP18**: machine leases, nightly runs and the `machine` act, SP18.a–f.
- **SP19**: rebaseline and the environment re-measure, SP19.a–f.
- **ACC**: the real acceptance passes 8 to 15 with their diagnoses and fixes.

Sources: `git log` and the reflog of `origin/foundation` (push times); the gate log; the running handoff log of the
specialists work (owner acts, limits, gate failures); the Claude Code transcripts of this project (one orchestrator
session from 11-26 to 12-16 and 288 subagents), read by scripts that stream them and print numbers only. Nothing
from a transcript is quoted here. An agent's time counts as work when its records are less than 15 minutes apart or a
tool was running; a build or gate wait is a cargo, gate, `sleep`/`until` polling or Monitor call.

caster's size is part of every number: 238,000 lines of Rust in 20 crates with 2,047 tests (the engine alone 244),
against the sibling project's 5,158 lines. 0.3 added 116,000 lines in 141 commits; the window above landed 92.

## Where the time goes

### Per feature (calendar hours)

Each minute from a feature's first agent to the push that landed its last commit is counted once, under the first of:
the owner (waiting for a restart, or the owner's hold), a usage limit, a failed gate run (rework), a build or gate
wait (an agent of the feature waiting on cargo or a gate, a full gate of the push that landed it, an acceptance run),
an agent of the feature working, an integration or test-margin agent working for it (rework), and else queued (the
slice done, waiting for its batch).

| Feature | Commits, lines | Calendar | Agent working | Build or gate | Waiting for the owner | Rework | Usage limit | Queued for a batch |
|:-|-:|-:|-:|-:|-:|-:|-:|-:|
| PROOF (12-05 00:43 → 12-06 07:43) | 8, 10,143 | 31.0 | 2.6 | 6.4 | 0 | 1.7 | 0.3 | 20.0 |
| SP15 (12-05 06:39 → 12-09 21:56) | 5, 8,318 | 111.3 | 2.8 | 14.2 | 65.7 | 1.4 | 16.1 | 11.2 |
| SP18 (12-04 17:01 → 12-09 21:56) | 7, 8,034 | 124.9 | 3.6 | 16.1 | 65.7 | 0.2 | 16.1 | 23.1 |
| SP19 (12-05 12:32 → 12-13 18:23) | 8, 11,897 | 197.9 | 2.1 | 13.8 | 153.0 | 1.9 | 18.8 | 8.2 |
| ACC (12-06 07:45 → 12-13 23:18) | 8 runs | 183.6 | 1.4 | 8.1 | 153.0 | 0.0 | 18.7 | 2.3 |
| **Sum** | | **648.7** | **12.5 (2%)** | **58.6 (9%)** | **437.4 (67%)** | **5.2 (1%)** | **70.0 (11%)** | **64.8 (10%)** |

"Waiting for the owner" is 83.7 hours of waiting for a restart after a limit (65.7 for SP15 and SP18) plus, for SP19
and ACC, the owner's hold of 69.3 hours. ACC's build column holds its eight runs (3.7 hours). Agent working is low
because a minute when one agent works and another builds counts as building.

### Per feature (agent-hours)

| Feature | Lane and review agents | Working | Waiting on cargo or a gate | Rework share (integration, interaction and margin agents) |
|:-|-:|-:|-:|-:|
| PROOF | 19 | 4.4 | 2.3 | 1.0 |
| SP15 | 11 | 4.4 | 1.5 | 4.4 |
| SP18 | 15 | 5.5 | 10.8 | 3.5 |
| SP19 | 15 | 5.1 | 2.3 | 5.5 |
| ACC | 19 | 3.8 | 3.1 | 4.0 |

SP18's 10.8 hours are mostly one slice (SP18.e): its lane ran ten hours, five of its commit gates failing on timing
tests under load before one passed with two test threads (handoff log, 12-06 08:40Z). Across all subagents of the
window, 36 of 81 working hours were cargo or gate waits: 24.5 hours of polling (842 `sleep`/`until` commands, 175
Monitor calls) and 11.8 hours of foreground cargo (454 test runs, median 30 s).

### The whole window (2026-12-04 20:00Z to 12-13 23:18Z)

| State | Hours | Share | Source |
|:-|-:|-:|:-|
| An agent or the orchestrator working | 38.0 | 17% | transcript timestamps |
| Waiting for a person to restart after a usage limit | 83.7 | 38% | the orchestrator's scheduled fires stop at 12-06 16:00Z and 12-10 01:00Z; resets 12-07 03:00Z and 12-10 01:30Z; work resumes at the owner's messages, 12-09 20:39Z and 12-10 19:35Z |
| The owner's hold (quota kept for other work) | 69.3 | 32% | handoff log, 12-10 19:50Z to 12-13 17:10Z |
| Inside a usage limit | 19.0 | 9% | limit notes in the orchestrator transcript; handoff log |
| Otherwise idle | 9.3 | 4% | the rest |

### The development cycle

Measured on 2026-12-15 on this machine (32 hardware threads), in a lane target dir two days behind the tip. The app
(Tauri) cycle is measured by the Electron migration's own plan, not here.

| Step | Seconds |
|:-|-:|
| Build every workspace binary after two days of commits | 32 |
| The same with nothing changed | 0 |
| `cargo check -p caster-core --all-targets`, first run | 10 |
| The same after a one-line change in caster-core | 1 |
| caster-core's tests after that change (compile and run) | 14 |
| `cargo check -p caster-engine --all-targets` after a one-line change | 2 |
| Every binary after that change | 7 |
| caster-engine's test suite | 296, with one failure (`job_cancel_kills_the_worker_and_its_item`, which passes alone in 2.3 s) |
| The commit gate on a one-line caster-core change | 29 |

From the gate log:

| Gate | One change at a time (11-26 to 12-04) | Three or four lanes and the acceptance (12-04 to 12-13) |
|:-|-:|-:|
| Commit gate touching caster-engine | n 14, median 392 s, max 688 s | n 63, median 1,173 s, max 10,898 s, 44.1 hours in all |
| Other commit gates | n 23, median 69 s | n 60, median 101 s |
| Full gate | n 23, median 736 s | n 24, median 1,103 s, max 9,171 s, 12.1 hours in all |

Compiling is fast. The cost is the engine's test suite (five minutes on an idle machine) and what parallel lanes do
to it: three times slower, and timing tests that fail under load.

### The fixed context of a session

What a subagent session receives before its first reply (median over 250 subagents, characters; tokens estimated as
characters / 4). Claude Code's own system prompt and tool definitions are not in the transcript and not counted.

| Part | Today | Drafted slimming (not applied) | Controlled by |
|:-|-:|-:|:-|
| CLAUDE.md | 5 lines, 323 chars (~80 tokens) | 3 lines, 111 chars (~30) | the repository |
| AGENTS.md (imported by CLAUDE.md) | 127 lines, 11,249 chars (~2,800) | 102 lines, 8,805 chars (~2,200) | the repository |
| Two new on-demand pages (lanes, real runs) | inside AGENTS.md | read only when needed: about 3,250 and 2,340 chars | the repository |
| SessionStart hook output | 0 (it writes an env file) | 0 | the repository |
| local/agent-brief.md, read by every lane agent | 90 lines, 7,321 chars (~1,800) | unchanged | the orchestrator |
| MEMORY.md (the orchestrator only) | 9 lines, 1,534 chars (~400) | unchanged | the owner |
| Deferred tool names (claude.ai connectors) | 105,028 chars (~26,000) | unchanged | the owner's account |
| Skill listing (plugins) | 31,421 chars (~8,000) | unchanged | the owner's account |
| The prompt and other attachments | about 8,500 chars (~2,100) | unchanged | the session |

The repository's share would fall from about 2,900 to about 2,200 tokens: over the window's 24,225 calls, about 17
million of 5.7 billion cache-read tokens (0.3%). The owner's account adds about 34,000 tokens to every call of every
session, about 15% of all subagent tokens.

## The five causes, by hours lost

Ranked by the delay they put on the five features (648.7 feature-hours in all; a calendar hour counts once per
feature that waited through it). The owner's hold (138.6 feature-hours, 21%) is the owner's choice of where to spend
quota, not a cost of the method, and is left out of the ranking.

1. **Nobody restarts the work after a usage limit: 298.8 feature-hours (46%), 83.7 calendar hours.** The
   orchestrator's session cron kept firing into the limit, was refused (ten fires from 12-06 11:30Z, five from 12-09
   23:00Z) and then fired no more, so the reset passed unused until the owner wrote. Source: the orchestrator transcript
   (scheduled fires, limit notes, the owner's messages), the handoff log (reset times). **Method.**
2. **Usage limits: 70.0 feature-hours (11%), 19.0 calendar hours.** The weekly limit stopped everything for 16 hours
   on 12-06 and a five-hour limit for 3 hours on 12-09. Behind it: 5.7 billion cache-read tokens in nine days. The
   orchestrator re-read a median of 281,000 tokens on every call (85% of its 2,224 calls above the 150,000 at which
   AGENTS.md says to compact), subagent calls averaged 231,000, polling calls cost about 256 million, and the owner's
   account adds about 34,000 tokens to every call. Source: transcript usage fields. **Mostly method**; caster's size
   makes contexts larger.
3. **Finished slices queue for a batch: 64.8 feature-hours (10%).** A slice that passed its commit gate waited for
   the batch's integration and full gate: SP15.b finished 12-05 17:21Z and landed 12-06 07:43Z, after batch 8's
   integration (seven picks, 2.97 working hours over an 11-hour span, a timing failure in its full gate); batch 9
   put each of its 18 picks through a commit gate again. Integration agents (batches 8, 9 and 10, their interaction
   fixes and the test-margin lane) used 18.3 agent-hours. Source: transcripts, reflog,
   handoff log. **Method.**
4. **Waiting on cargo and gates: 58.6 feature-hours (9%), 23.4 calendar hours, 36 agent-hours.** 126 commit gates
   (median 542 s, 48.5 hours) and 24 full gates (12.1 hours) in the window; the engine's gate is three times slower
   with three or four lanes than alone. Source: gate log, transcripts. **Both**: caster's 2,047 tests and real
   processes are its complexity; lanes contending for one machine, and the same tests run by the agent, the commit
   gate and the full gate, are the method.
5. **Rework: 5.2 feature-hours on the calendar, about 30 agent-hours.** 18.3 agent-hours of integration agents (in
   cause 3), about 9 agent-hours of gate runs that ended without a pass (192 gate invocations against 131 recorded
   passes, at the 542 s median; an upper bound), about 3 hours of the nine failed full gates of the window, of 12
   full-gate failures in 0.3 (five timing tests under load, three
   the environment: a stale binary, a locked binary, a full disk; four checks outside the commit gate's scope: CLI
   help, an MCP golden, two capability checks), and five commits in the window that only widen test margins.
   Source: handoff log, git log, gate log. **Both.**

Not counted as lost: the eight acceptance passes (3.7 hours of runs, about 53 USD for passes 8 to 14) each stopped on
a real defect in caster or in the text its agents read, and their fixes took 6.7 agent-hours. That is caster's
complexity and the acceptance doing its job.

## Against the recipe

1. **Thinking before code.** caster has the design (specialists.md, 181 KB) and two cut files (258 KB) with the
   owner's decisions on top and the gaps per item; agents decide the gaps and record them, asking a Sonnet subagent
   on a trade-off. The difference: decisions the design left open surfaced in the acceptance, one pass at a time
   (seven owner asks in the handoff log from 12-05 on; which act clears a rejected slice, a card for a ratchet
   refusal and the `machine` act were settled only on 12-13, when the owner asked the agent to decide them, and
   stage 3 could not finish without the last one from pass 11 on). **Complexity** mostly: the design is large
   because the product is; the late decisions are the method's.
2. **Short, concrete rules.** AGENTS.md had 127 lines plus a 90-line lane brief, some rules without a why, a rare
   procedure (lanes, the integration worktree, real runs) in every session, and one contradiction: the SessionStart
   hook points every shell at `target/`, while the lanes rule says only the integration worktree builds there, so
   every lane command carries its own `CARGO_TARGET_DIR`. Before a commit, a lane runs the commit gate plus up to
   four more commands (xtask check, xtask tests, caster-cli tests, dependents), against the recipe's three. Cost:
   0.3% of tokens, and full-gate failures when a command is skipped (four). **Method.**
3. **One agent per phase, a long brief, no supervision.** Lanes get a brief and run alone (79 Sonnet reviews and
   opinions cost 2.0 agent-hours, 1.6% of tokens: cheap). But one orchestrator session ran for 20 days: 4,267 calls,
   1.18 billion cache-read tokens, eight compactions, ticked by a cron every 30 to 60 minutes. **Method.**
4. **Small vertical changes, landed at once.** Slices are vertical, and a little larger than the sibling's
   (1,150 to 1,660 lines per commit against about 1,130), but they land in batches of 7 to 18 commits, queued 64.8
   feature-hours and cost 18.3 agent-hours of integration. **Method.**
5. **A cycle the agent checks alone.** Compiling takes seconds; the engine's commit gate takes six and a half minutes
   alone and twenty under lanes, the full gate 11 to 20 minutes against the sibling's 30-second CI, and timing tests
   fail under load. The real end-to-end check exists and is agent-run, like the recipe's evaluation on real data: the
   acceptance harness (eight passes, headless). The desktop app's screens are outside the harness (the Electron
   migration addresses them). **Both.**
6. **Clear roles.** An observer session exists, but it also integrates, gates, runs the acceptance and restarts
   lanes, and its cron is what failed to restart the work (cause 1). The owner decides product; pushing after a full
   gate has been the agent's since 11-29. **Method.**

## Cuts

### Drafted, waiting for the owner's yes

These are written but not committed: they sit as uncommitted edits in the measuring worktree
(`.claude/worktrees/method`), so a yes needs no rework, only their own commit.

- **CLAUDE.md and AGENTS.md slimmed** to what holds in every session and can be checked: 132 lines and 11,572
  characters become 105 lines and 8,916 (−23%). Every rule keeps its substance and, where it lacked one, gets its
  why. The lanes, the integration worktree and real runs move to two pages read on demand,
  `docs/process/lanes.md` and `docs/process/real-runs.md`, each referenced from AGENTS.md by one line.
- **An explicit autonomy rule** ("Who decides" in AGENTS.md): what the agent decides and records in the commit body,
  and what is the owner's (product and scope, who sees what, dependencies, frozen files, a weaker safety rule, a
  release, a push to `main`). It folds in the owner's standing guidance: work without stopping for approvals, push to
  `foundation` after a full gate pass, the acceptance harness as the owner's only stand-in. A failing gate is fixed,
  never by weakening a gate step, a hook or a test.
- **Waiting for builds** in as few calls as possible, not a loop of short checks (cause 2: about 1,000 polling calls,
  each re-reading the agent's whole context).

An independent Sonnet review of the draft found no safety rule lost; its findings (the reason for running the full
gate in the integration worktree, the fix-by-weakening gap, `main` as the owner's, the `caster-app` exception, the
bounds of an agent-decided design gap) are folded into the draft. Not taken: a stale heading cited in a comment of
`scripts/session-env.sh`, older than this work and outside a docs change.

Unchanged in every draft, because the owner has not approved a change: the full gate, the review rule, the commit
gate's scope, the frozen files and the dependency rule.

### Proposed, for the owner to choose

Ordered by the hours they can save. Effort is in sessions of one change each.

| # | Cut | Measured cost today | What replaces it | Risk | Effort |
|:-|:-|:-|:-|:-|:-|
| 1 | Restart after a usage limit without a person | 83.7 calendar hours, 298.8 feature-hours | First find why the session cron stops firing after a run of refused fires (a live fact). If it cannot outlive a limit: a Windows scheduled task that starts one new headless session after the reset, which reads the handoff log and continues; a hold file the owner creates keeps it from starting | Spends quota the owner wanted elsewhere (the 12-10 hold), so the hold file comes first; starting `claude` from a scheduler touches the safety rule on `claude` flags | 1 |
| 2 | Fewer tokens per hour of work | 19.0 calendar hours inside limits; 5.7 billion cache-read tokens in nine days | The observer hands off at 150,000 tokens instead of compacting at 280,000 (its 616 million tokens could halve); turn off for this project the claude.ai connectors and plugins it never uses (about 34,000 tokens on every call, about 15%); fold local/agent-brief.md into AGENTS.md and the lanes page | A tool the owner wants here goes missing; settings are the owner's | 1 |
| 3 | Land each slice when it is ready, or rebase a batch without per-pick gates | 64.8 feature-hours queued; 18.3 agent-hours of integration | The integration worktree rebases a finished slice onto the tip and runs one full gate per slice or pair, pushing at once; for a batch, rebase the chain and run only the full gate (a rebase runs no hook), bisecting only on a failure | More full gates (about 18 minutes each) when several slices finish together | 0 (the lanes page) |
| 4 | Two build lanes, and no acceptance run during a full gate | Engine commit gate median 392 s alone against 1,173 s with three or four lanes; full gate 736 s against 1,103 s; timing failures under load | At most two lanes building at once, or `RUST_TEST_THREADS` per lane set to the cores divided by the lanes; measure again after | Less parallel work when a lane is busy thinking rather than building | 0 (the lanes page) |
| 5 | Load-sensitive tests out of the commit gate | Five margin-only commits in the window; five of 12 full-gate failures in 0.3; one failure today on an idle machine; SP18.e's ten-hour lane | Event waits instead of deadlines (as TK.c did); the rest `#[ignore]`d and run in the full gate with `--include-ignored` on one thread | A timing regression found at the full gate instead of the commit | 1–2 |
| 6 | The commit gate covers the goldens a change can break | Four of 12 full-gate failures in 0.3 were outside its scope | `--map` adds the caster-cli and caster-mcp golden tests and `xtask check` when a contract, flag or printed text changes | One or two minutes more on such commits; the gate's scope is the owner's | 1 |
| 7 | The SessionStart hook picks the lane's target dir | Every lane command carries `CARGO_TARGET_DIR` (the hook and the lanes rule contradict); one full-gate failure from a stale binary | The hook reads a lane name kept in the worktree and exports `target/lane-<x>`; the integration worktree keeps `target/` | Disk, if a lane name is missing and a new dir is made | 1 |
| 8 | A short-lived observer | One 20-day session: 4,267 calls, 1.18 billion cache-read tokens, eight compactions | A new observer session per batch or per day, with the handoff log as its memory | Context the handoff log does not hold is lost | 0 (habit) |

The Electron migration (the owner's other briefing) addresses the cycle of the app's screens, which this page does
not measure; external build tools (sccache, mold) are not proposed: compiling is not where the time goes.

## Where this change departs from the briefing

- The briefing asks for one pull request with the diagnosis and the cheap cuts applied; caster's process is one
  gated commit, and the owner then asked for plans only, so the commit holds this page alone
  (`docs: measure the development method (plan)`), not pushed; the cuts are drafts.
- `gh pr list` and CI durations do not exist here; the gate log and the reflog stand in for them.
- The briefing suggests a CLAUDE.md of about 70 lines; the drafted AGENTS.md has 102, because the rest are checkable
  rules the owner keeps (tests, contracts, generated files, cargo, frozen files, safety, real runs).
- The repository has no `.claude/rules/` and no project skills; its only hook is the SessionStart hook above.

## What was not verified

Measures not taken: a cold build of the whole workspace; the development cycle on a loaded machine (the figures under
lanes come from the gate log); the desktop app's (Tauri) cycle, which the Electron migration's plan measures; the
acceptance projects' own transcripts; and why the session cron stopped firing (a live fact).

- Why the session cron stopped firing after the refused fires: only the fires and their absence were seen.
- Whether the owner meant the work to wait from the 12-07 reset to 12-09: the handoff log and the owner's standing
  word say to resume at the reset; nothing records a pause.
- Failed gates are not logged: their count comes from the handoff log and from gate invocations against recorded
  passes, an upper bound.
- A wait between two tool calls longer than 15 minutes counts as idle, so a few long waits may be missing from the
  build column.
- Tokens are estimated at four characters each; the acceptance projects' own transcripts (127 temp folders) were not
  measured, the harness's dollar figures stand in for them.

## Measuring again

The figures came from four scratch scripts in the measuring worktree's `build/` (not committed: they hold the
agents' labels, which come from the transcripts). They read the transcripts as a stream and print only counts and
durations. Measuring again after the cuts means rerunning them on a new window; turning them into an `xtask` command
is a one-session change if the owner wants it.
