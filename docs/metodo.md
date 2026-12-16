# The development method, measured in tokens and active time (2026-12-15)

The owner asked why a feature of caster takes weeks, how the way caster is built with Claude Code compares with a
sibling project that shipped in hours, and what to cut. On 2026-12-15 the owner corrected the question: caster runs on
a secondary Claude account, so long stops are the owner's choice and are not a cost. What must be optimized, while
caster runs, is **tokens per delivered change** first and **active time per change** second. This page measures both
on the last window of 0.3, ranks the causes by tokens and lists the cuts in that order. It is a plan: no cut is
applied; the cheap ones are drafted and wait for the owner's yes.

Excluded on purpose: 83.7 hours waiting for a restart after a usage limit, 69.3 hours of the owner's hold, 19.0 hours
inside a usage limit and 9.3 hours with nothing running (181 of 219 calendar hours). They are the owner choosing not
to spend tokens, so they appear in no table and no cause below, and no cut here exists to shorten them.

## In short

- **92 commits landed on foundation in the window (2026-12-04 20:00Z to 12-13 23:18Z); they cost about 5.67 billion
  cache-read, 119 million cache-write and 22 million output tokens, about 4,130 USD at list prices: 61.7 million
  cache-read, 1.3 million cache-write and 0.24 million output tokens, about 45 USD, per landed commit.** Uncached
  input is negligible (under 0.1 million).
- **Where it goes:** lane implementation agents 56%, acceptance diagnosis agents 15%, integration agents 12%, the
  orchestrating session 10%, reviews and opinions 6%, the acceptance's own `claude -p` steps 1.5%.
- **Why it is large:** every call re-reads its whole context. Cache reads are 69% of subagent spend; a lane agent's
  median context is 116,000 tokens, the orchestrator's 281,000, and the owner's account puts about 34,000 tokens
  of connector names and plugin skills in front of every call (about 8% of spend).
- **Active time:** something was running for 38.0 of those hours (a union), 0.41 hours per landed commit; subagents
  worked 81 agent-hours (0.88 per commit), of which 36 were waits on cargo or gates.
- **The rules files are not the lever:** CLAUDE.md plus AGENTS.md are about 2,900 tokens of every call's context;
  the drafted slimming saves about 700 per call, 0.3% of cache reads. The savings come from behaviour the drafts now
  state (hand off earlier, wait in one call, short briefs), not from size.

Confidence: high for token totals (transcript usage fields, windowed by call time); medium for the split by spender
(an agent's description is read by a pattern: lane, diagnosis or acceptance, integration, review) and for USD (list
prices assumed, below); medium for rework, since failed gates are not logged.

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


## Tokens per delivered change

Prices assumed (USD per million tokens, list, not the invoice): Opus input 5, cache write 6.25, cache read 0.5,
output 25; Sonnet 3, 3.75, 0.3, 15. The window's agents were 103 Opus and 185 Sonnet.

By who spent them (window; subagents by start time, the orchestrator by call time):

| Spender | Agents | Calls | Cache write M | Cache read M | Output M | List USD | Share | USD per commit |
|:-|-:|-:|-:|-:|-:|-:|-:|-:|
| Lane implementation agents | 44 | 13,316 | 60.0 | 3,200 | 12.97 | 2,298 | 56% | 25.0 |
| Acceptance diagnosis and fix agents | 15 | 3,873 | 15.5 | 874 | 3.37 | 618 | 15% | 6.7 |
| Integration and test-margin agents | 7 | 2,823 | 17.6 | 669 | 1.62 | 481 | 12% | 5.2 |
| The orchestrating session | 1 | 2,224 | 9.1 | 616 | 1.84 | 411 | 10% | 4.5 |
| Review and opinion agents | 81 | 1,841 | 16.5 | 315 | 2.43 | 259 | 6% | 2.8 |
| Acceptance `claude -p` steps (8 runs, 47 to 93 steps each) | | | | | | 63 | 1.5% | 0.7 |
| **Sum** | | **24,077** | **118.7** | **5,674** | **22.2** | **4,130** | | **44.9** |

The last row is the harness's own `cost_usd` (eight run reports, 5.1 to 11.0 USD each, about 8 per pass); the
acceptance projects' transcripts (127 temp folders) were not read.

By feature (own lane and review agents, then the integration agents that carried it; integration agents are shared
between features, so that column does not add up):

| Feature | Commits | Own agents, list USD | per commit | Integration agents carrying it, USD |
|:-|-:|-:|-:|-:|
| PROOF | 8 | 422 | 53 | 68 |
| SP15 | 5 | 375 | 75 | 289 |
| SP18 | 7 | 498 | 71 | 221 |
| SP19 | 8 | 497 | 62 | 392 |
| ACC (eight passes) | 8 runs | 357 | 45 per pass | 234 |

## Active time per change

Only time when something ran counts: an agent working, an agent waiting on a build or a gate, a failed gate or an
integration redone (rework). Time queued with nothing running, and everything excluded above, is not counted.

| Feature | Agent working h | Build or gate h | Rework h | Active feature-hours | Agent-hours (lanes, reviews) |
|:-|-:|-:|-:|-:|-:|
| PROOF | 2.6 | 6.4 | 1.7 | 10.7 | 4.4 working, 2.3 waiting |
| SP15 | 2.8 | 14.2 | 1.4 | 18.4 | 4.4, 1.5 |
| SP18 | 3.6 | 16.1 | 0.2 | 19.9 | 5.5, 10.8 |
| SP19 | 2.1 | 13.8 | 1.9 | 17.8 | 5.1, 2.3 |
| ACC | 1.4 | 8.1 | 0.0 | 9.5 | 3.8, 3.1 |
| **Sum** | 12.5 | 58.6 | 5.2 | **76.3** | |

Per landed commit: 2.4 active feature-hours for the 28 feature commits (a feature-hour counts once per feature
running through it), 0.41 machine-hours in the union. Build or gate waiting is 77% of the active time. SP18's 10.8
waiting agent-hours are mostly one slice (SP18.e): ten hours, five commit gates failing on timing tests under load
before one passed with two test threads. Across the window's subagents, 36 of 81 working hours were cargo or gate
waits: 24.5 hours of polling (842 `sleep`/`until` commands, 175 Monitor calls) and 11.8 hours of foreground cargo
(454 test runs, median 30 s).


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

## The five causes, by tokens

Ranked by list USD of the window (4,130 in all), then by active hours. Causes 1 to 4 are spenders; cause 5 crosses
them. Within each, the multiplier is the same: the context re-read on every call.

1. **Lane implementation agents: 2,298 USD (56%), 3.2 billion cache-read tokens, 45.8 active agent-hours.** 44 agents
   made 13,316 calls (303 each) at a median context of 116,000 tokens; 62 of the window's 147 agents had a median
   above the 150,000 at which the process says to hand off. Inside it: 1,081 wait calls (about 256 million
   cache-read tokens, 4.5%), 454 foreground test runs, and a brief of about 1,800 tokens read by each. Source:
   transcript usage fields, `local/agent-brief.md`. **Method**, with caster's size behind the contexts.
2. **Acceptance diagnosis and fix loops: 618 USD (15%), 874 million cache-read tokens, 10.8 active agent-hours.** 15
   agents over eight passes: about 77 USD a pass in agent tokens against about 8 USD for the pass's own `claude -p`
   steps (cost_usd of the run reports). Each pass stopped on a real defect, so the loop is the acceptance doing its
   job; the cost is that each diagnosis is a fresh wide read of a large engine. Source: transcripts, run reports.
   **Both.**
3. **Integration and rework agents: 481 USD (12%), 669 million cache-read tokens, 19.9 active agent-hours, the most
   of any rework.** Batches 8 to 10, their interaction fixes and the test-margin lane re-gated slices already
   gated (batch 9 put each of its 18 picks through a commit gate again). Plus 5.2 rework feature-hours of failed gates
   (12 full-gate failures in 0.3: five timing tests under load, three the environment, four checks outside the commit
   gate's scope). Source: transcripts, handoff log, gate log. **Method.**
4. **The orchestrating session: 411 USD (10%), 616 million cache-read tokens in 2,224 calls.** A median of 281,000
   tokens re-read per call, 85% of calls above 150,000, eight compactions in one session of 4,267 calls over 20 days,
   46 active hours. Source: transcript usage fields. **Method.**
5. **The owner's account context in every call: about 34,000 tokens, 0.82 billion cache-read tokens across the
   window's 24,077 calls (14% of cache reads, about 330 USD, 8%).** Connector tool names (about 26,000 tokens) and
   plugin skills (about 8,000). It is inside causes 1 to 4. Source: fixed-context measure above. **Account.**

Not causes: reviews and opinions (81 agents, 259 USD, 6%, 3.2 USD each: cheap) and the acceptance's `claude -p` steps
(63 USD, 1.5%). By active hours, building and gate waits dominate (cause 1's 36 waiting agent-hours; 44.1 hours of
commit gates and 12.1 of full gates in the window): the engine's commit gate takes a median of 1,173 s under three or
four lanes against 392 s alone, so a lane that waits also re-reads its context while it polls.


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
   lanes, and keeps one very long context (cause 4). The owner decides product; pushing after a full
   gate has been the agent's since 11-29. **Method.**

## Cuts

### Drafted, waiting for the owner's yes

Written but not committed: they sit as uncommitted edits in the measuring worktree (`.claude/worktrees/method`), so a
yes needs no rework, only their own commit. They are aligned with the owner's correction: token cost first while
running, and no auto-resume (nothing restarts work after a limit unless the owner asks).

- **CLAUDE.md and AGENTS.md slimmed** to what holds in every session: 132 lines and 11,572 characters become about
  105 lines and 8,900 (-23%); the lanes, the integration worktree and real runs move to `docs/process/lanes.md` and
  `docs/process/real-runs.md`, read on demand. **Saving: about 700 tokens per call, 17 million of 5,674 million
  cache-read tokens (0.3%, about 7 USD of 4,130) over the window; about 70,000 cache-read tokens in a 100-call
  session.** The two pages cost about 1,400 tokens only when read.
- **A Cost section stated for this account:** stopped time is free; tokens first, then active time; hand off at about
  100,000 tokens, not 150,000 and not after a compaction; one-call waits for builds; a subagent only for a lane, a
  safety-surface review or a broad search, with the diff and the intent as its brief; no cron or loop restarts work
  after a limit. Its saving is the cuts 1, 5 and 6 below, not its length.
- **An explicit autonomy rule** ("Who decides"): what the agent decides and records in the commit body, and what is
  the owner's (product and scope, who sees what, dependencies, frozen files, a weaker safety rule, a release, a push
  to `main`). It does not save tokens directly; it removes the asks the owner would otherwise answer.
- **Real runs spend where it counts:** diagnose from the run report and the failing step's evidence, fix a pass's
  defects together (cut 3).

An independent Sonnet review of the draft found no safety rule lost; its findings are folded in. Unchanged in every
draft, because the owner has not approved a change: the full gate, the review rule, the commit gate's scope, the
frozen files and the dependency rule.

### Proposed, for the owner to choose

Ordered by measured token cost (window totals; savings are estimates, not measured). Effort is in sessions of one
change each.

| # | Cut | Measured token or active-time cost today | What replaces it | Risk | Effort |
|:-|:-|:-|:-|:-|:-|
| 1 | Lane agents hand off earlier and read narrowly | 2,298 USD (56%); median context 116,000; 62 of 147 agents above 150,000 | Hand off at about 100,000 tokens with a handoff note; the brief names the files to read; cache reads fall roughly in proportion to context, up to about 10% of all spend | More handoffs; context a note does not hold is lost | 0 (the draft) |
| 2 | Turn off for this project the connectors and plugins it never uses | About 34,000 tokens on 24,077 calls: 0.82 billion cache-read tokens, about 330 USD (8%) | A project setting that disables them; keep the ones caster uses | Settings are the owner's; a tool goes missing | 1 |
| 3 | Acceptance diagnosis from the run report, one Sonnet agent first, defects of a pass fixed together | 618 USD (15%); about 77 USD a pass against 8 for the run itself; 10.8 agent-hours | The harness report already holds the failing step's evidence: hand that over, escalate to Opus only if the first diagnosis fails; the split by model is not measured | A shallow diagnosis; one more round | 1 |
| 4 | Land each slice when ready; for a batch, rebase and run only the full gate, no per-pick commit gate | 481 USD (12%); 19.9 agent-hours of integration; 18.3 of them in batches 8 to 10 | The integration worktree rebases a finished slice onto the tip, runs one full gate and pushes; a rebase runs no hook, so the full gate is the check; bisect only on a failure | More full gates (about 18 minutes of active time each) when several slices finish together | 0 (the lanes page) |
| 5 | A short-lived orchestrator | 411 USD (10%); median 281,000 tokens re-read on 2,224 calls; eight compactions | A new session per batch or per day with the handoff log as memory; no cron tick re-reading it every 30 to 60 minutes | Context the handoff log does not hold is lost | 0 (habit) |
| 6 | One-call waits | 1,081 wait calls, about 256 million cache-read tokens (4.5%, about 100 USD); 24.5 agent-hours of polling | One blocking command with a timeout, or one Monitor on the gate, not a loop of short checks | A wait that outlasts the tool timeout | 0 (the draft) |
| 7 | At most two build lanes; no acceptance run during a full gate; `RUST_TEST_THREADS` per lane set to cores divided by lanes | Engine commit gate 392 s alone against 1,173 s with three or four lanes; 44.1 h of commit gates and 12.1 h of full gates; timing failures that re-run work | Two lanes; measure again | Less parallel work when a lane is busy thinking | 0 (the lanes page) |
| 8 | Load-sensitive tests out of the commit gate | Five margin-only commits; five of 12 full-gate failures in 0.3; one failure today on an idle machine; SP18.e's ten hours | Event waits instead of deadlines (as TK.c did); the rest `#[ignore]`d and run in the full gate with `--include-ignored` on one thread | A timing regression found at the full gate | 1-2 |
| 9 | The commit gate covers the goldens a change can break | Four of 12 full-gate failures in 0.3 were outside its scope | `--map` adds the caster-cli and caster-mcp golden tests and `xtask check` when a contract, flag or text changes | One or two minutes more on such commits; the gate's scope is the owner's | 1 |
| 10 | The SessionStart hook picks the lane's target dir | Every lane command carries `CARGO_TARGET_DIR`; one full-gate failure from a stale binary | The hook reads a lane name kept in the worktree and exports `target/lane-<x>` | Disk, if a lane name is missing | 1 |

Dropped from the earlier version of this page because their only gain was stopped time: a Windows scheduled task or
a fixed session cron that restarts work after a usage limit, and a hold file for it. The owner chooses when caster
runs; nothing restarts it unless they ask.

The Electron migration (the owner's other briefing) addresses the cycle of the app's screens, which this page does
not measure; external build tools (sccache, mold) are not proposed: compiling is not where the time goes.

## Where this change departs from the briefing

- The briefing asks for one pull request with the diagnosis and the cheap cuts applied; caster's process is one
  gated commit, and the owner asked for plans only, so the commit holds this page alone, not pushed; the cuts are
  drafts.
- `gh pr list` and CI durations do not exist here; the gate log and the reflog stand in for them.
- The briefing suggests a CLAUDE.md of about 70 lines; the drafted AGENTS.md has about 105, because the rest are
  checkable rules the owner keeps (tests, contracts, generated files, cargo, frozen files, safety, real runs).
- The repository has no `.claude/rules/` and no project skills; its only hook is the SessionStart hook above.

## What was not verified

- The model split of the diagnosis agents (Opus against Sonnet) and so what cut 3 would save.
- The savings in cuts 1, 2, 3, 5 and 6 are estimates from the measured base, not measurements.
- The acceptance projects' own transcripts (127 temp folders) were not read; the harness's `cost_usd` stands in.
- USD uses list prices and the 5-minute cache-write rate; it is not the invoice, and the account's plan is not
  per-token. Token counts are the usage fields of the transcripts.
- The spender split reads each agent's description by a pattern (a few agents may sit in the wrong class; a stricter
  review pattern moved 1 agent and 32 million cache-read tokens).
- Failed gates are not logged: their count comes from the handoff log and from gate invocations against recorded
  passes, an upper bound.
- A wait between two tool calls longer than 15 minutes counts as idle, so a few long waits may be missing from the
  build column.
- A cold build of the whole workspace and the desktop app's (Tauri) cycle were not measured.

## Measuring again

The figures came from scratch scripts in the measuring worktree's `build/` (not committed: they hold the agents'
labels, which come from the transcripts): `measure.py` (per-agent time and usage), `features.py` (features),
`tokens.py` and `tokfeat.py` (tokens by spender and feature). They read the transcripts as a stream and print only
counts, durations and tokens. Measuring again after the cuts means rerunning them on a new window; turning them into
an `xtask` command is a one-session change if the owner wants it.
