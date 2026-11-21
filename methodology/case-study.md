# Case study: the origin project

caster was extracted from a real project that one owner ran with a team of AI agents over several weeks. This page records what that project measured and every failure that changed the method, each with the fix it led to. It is anonymised: it names no project, person, machine, private path or private content, and slice and milestone IDs are remapped (build slices appear as `T…`, study slices as `S…`, milestones as `M1`, `M2`).

## The setup

- **One owner**, typing into the orchestrator's session and watching a terminal dashboard. The owner answered questions in a language other than English.
- **One orchestrator**: a Claude Code background session that briefed, launched, reviewed, merged and pushed.
- **Up to four Claude lanes at once**, each a subagent in its own git worktree.
- **A secondary executor** (Kimi Code) running narrow briefs unattended in a separate clone, started by a small runner script. Claude stayed the senior team: it reviewed and merged the executor's work.
- **Blind reviews** of every lane commit, then **serialized merges** into one integration branch.
- **A dashboard** for the owner, written for this one project. It became caster's terminal dashboard; its 77 tests moved into caster under their original names.
- **The method lived in prose**: a methodology document in the repository, a guard that matched command text, and rules repeated to the orchestrator in conversation and in its persistent notes.

## What was measured

| Measure | Value | Where it led |
|---|---|---|
| Orchestrator's share of all Claude spend | about two thirds | merges and briefs moved to subagents; the digest agent, the status card and R-CTX-01 ([11](11-economy.md)) |
| Parallel Claude lanes | up to 4 | the default `max_parallel = 4` ([05](05-lanes.md)) |
| Largest orchestrator transcript | over 300 MB | transcripts are tail-read: the last 16 MiB at first, then only appended bytes ([15](15-machine-hygiene.md)) |
| Subagents under one orchestrator session | over 200 | lane state comes from recorded evidence, not from scanning every transcript ([03](03-slices-and-ids.md)) |
| Pace mark | 17 % per 5-hour window | the pace tick under the terminal dashboard's 5-hour gauge ([11](11-economy.md)) |
| Executor quota | output plus uncached input per 5-hour window; cache reads free | per-model weights and per-provider calibration ([11](11-economy.md)) |
| Benchmark scenarios | 7, looped on a quiet machine | the benchmark checklist ([15](15-machine-hygiene.md)) |
| Dashboard refresh | local sources every 2 s, quotas every 5 minutes | the quota refresh default, `[quota] refresh_secs = 300` |
| Dashboard tests carried into caster | 77 | tracked by name until every one exists exactly once |

**What was not measured.** Per-slice cost, gate durations and review scores were never recorded systematically, so this study cannot say which slices were expensive or why, how long gates took, or whether reviews got better. The two-thirds figure is a share of spend over the period, not a per-slice number. caster records all three by default ([16](16-measurement.md)).

## Failures and fixes

Each entry gives what happened, the rule it became, and the mechanism that now carries the rule.

**1. The orchestrator was the most expensive member of the team.** It wrote briefs and ran merges in its own context, and its share of spend reached about two thirds. *Rule:* the orchestrator decides and delegates; merges and briefs go to subagents, reading goes to a digest. *Mechanism:* `caster:merger`, `caster:brief-writer` and `caster:digest`; `caster status --card` under 1,500 characters; `caster next` with ready payloads; the R-CTX-01 context guard ([02](02-roles.md), [11](11-economy.md)).

**2. A message to a workflow agent forked it.** The orchestrator sent a SendMessage to an agent that a Claude Code Workflow had started. Instead of resuming it, the message started a second live copy that wrote into the same worktree as the first. *Rule:* never message a workflow agent; resume workflows by run ID. *Mechanism:* the SendMessage guard allows only recorded Agent lanes and known sessions (R-WF-01); `caster recover` emits `resumeFromRunId` or a relaunch; `caster measure forks` finds past incidents ([12](12-resilience.md)).

**3. A workflow that committed was refused.** Claude Code's permission classifier denied a workflow whose agent committed and pushed. *Rule:* workflows never commit, push or message; commits happen between workflow parts, under the orchestrator. *Mechanism:* `caster workflow render` emits scripts without those steps (R-WF-02) ([12](12-resilience.md)).

**4. Usage limits cut lanes mid-slice.** Lanes running inside workflows restarted from zero after the cut; lanes running as Agent subagents could be resumed with what they knew. *Rule:* a single slice always runs as an Agent lane; workflows are for chains only; a cut is recorded and recovered from evidence. *Mechanism:* the StopFailure hook records `cut`; `caster recover` returns one action per lane; a relaunched lane continues from the surviving worktree ([05](05-lanes.md), [12](12-resilience.md)).

**5. A pause was read as expiring.** After the owner paused the work, the orchestrator treated a new day as permission to start again, and the owner had to correct it: nothing new starts until the owner says go, even on a new day, and stopped work is kept to be resumed later. *Rule:* a hold lasts until go. *Mechanism:* holds and goes are owner acts in the ledger with provenance (R-OWN-02); the launch hook and `caster run` refuse new work with `HOLD_ACTIVE`; every session start states the hold as a fact ([10](10-owner.md)).

**6. Stopped subagents never said they were done.** A subagent that the orchestrator stopped never marked itself finished, so the dashboard had to infer its end from the orchestrator's task notifications. *Rule:* every lane ends with a parseable report. *Mechanism:* the report format, parsed at SubagentStop and blocked once when malformed (R-LANE-03); a lane with no report and an idle transcript after a cut is treated as cut ([05](05-lanes.md)).

**7. The guard could not read commands.** The origin's guard stripped quotes and matched text. It could not see a command nested in `sh -c`, and it could not tell a flag inside a commit message from a real flag. *Rule:* rules apply to parsed commands. *Mechanism:* caster-policy's lexer splits segments, unwraps shells and wrappers, treats message arguments as data, and normalises git's option abbreviations and bundled flags; every rule has a table of at least three deny and three allow cases ([14](14-safety.md)).

**8. Commits silently skipped the verify.** The repository's `core.hooksPath` was found rewritten to the main checkout's absolute path, and from then on commits did not run the verify hook, with no error. The stopgap was a manual rule: check the hooks path before every commit and run the verify by hand. *Rule:* the commit is the verify, and the merge re-runs it. *Mechanism:* `caster lane commit` names the hooks dir explicitly; the PostToolUse hook flags a commit whose tree has no gate pass; R-GIT-02 denies hooks-path overrides; `caster merge finish` re-runs the gate with the integration branch's config (R-GATE-01) ([06](06-gates.md)).

**9. Plugin agents failed to load.** In one Claude Code release, plugin subagent types did not load at all. *Rule:* the lane contract must survive without the plugin agents. *Mechanism:* `caster lane plan --inline` emits a prompt for a general-purpose agent carrying the whole contract; doctor `AGT002` checks that the agent types load ([05](05-lanes.md)).

**10. The executor had to stay blind to the primary.** The owner's rule was asymmetric: the primary may read the executor's data, and the executor must never reach the primary or even learn that it exists. A text-matching guard and an inherited home directory could not hold that line. *Rule:* isolation is structural. *Mechanism:* a separate sparse clone, an isolated home, an allowlisted PATH, a scrubbed environment, a guard with neutral messages, and a leak lint on every file the executor can see (R-EXEC-01) ([13](13-executors.md)).

**11. The executor's quota went stale between runs.** Its token refreshed only while its CLI ran, so between runs the dashboard could show only the last cached reading. *Rule:* a cached reading is shown as cached, and no tool refreshes another vendor's token. *Mechanism:* the quota cache keeps numbers only, and the executor's quota is read only through its adapter's pinned hosts (R-CRED-01) ([13](13-executors.md)).

**12. A new provider was validated before it got work.** When the second provider arrived, the owner held real work on both sides: Claude ran a single comparison lane, and the executor got no real work either, until the economy process was validated. *Rule:* a new route runs one comparison slice before it carries real work. *Mechanism:* the A/B step of the executor and economy chapters; `caster measure cost --compare` ([11](11-economy.md), [13](13-executors.md)).

**13. The milestone moved.** The first milestone had to be told apart from a later, more polished deliverable, an intermediate target was proposed, and the release target was finally redefined as "M1 plus the work in flight plus one content deliverable, and no extra scope". *Rule:* gates and what they cover are declared, not remembered. *Mechanism:* `[[owner_gates]]` with ID globs in `caster.toml`, and sign-off as an owner act ([10](10-owner.md)).

**14. Benchmarks measured the desktop.** Numbers taken while lanes built, or while a background desktop application rendered on the GPU, were noise. *Rule:* stop the lanes, pause heavy background applications through their command line, and loop all 7 scenarios. *Mechanism:* the benchmark checklist ([15](15-machine-hygiene.md)).

**15. Spending before a reset needed an owner rule.** The owner set it: a balance given to spend before the reset is spent entirely, with no safety margin, and a cut close to the reset is acceptable. *Rule:* pace decisions use the projection at reset, not a fixed margin. *Mechanism:* `caster budget` reports the projection at reset with its verdict ([11](11-economy.md)).

**16. The dashboard served one project on one machine.** Its config mixed machine paths with the project's own conventions and names. *Rule:* project facts and machine facts live in separate files. *Mechanism:* `caster.toml` and the user config, `CONFIG_SCOPE` on a misplaced key (R-SCOPE-01), and `caster config migrate` for the old file ([15](15-machine-hygiene.md), [17](17-adoption.md)).

**17. The owner did not want Claude Code modified.** Interface modifications to Claude Code were rejected; the dashboard stayed a separate terminal program over a status contract. *Rule:* tools never initiate contact and never inject into a session. *Mechanism:* the terminal dashboard pastes text after a y/n and never presses Enter; MCP is pull-only; hooks answer only their own events (R-SEND-01) ([01](01-principles.md)).

**18. Stage tracking needed no bookkeeping, but had a blind spot.** Stages came from commit subjects, lane branches and review files, and planned slices from study commits naming a range such as `S3-S11`. This worked and is kept. Its blind spot was that an ID pattern also matches ordinary tokens in commit text. *Rule:* only known IDs exist. *Mechanism:* trailers written by caster, and the known-ID set of plan, briefs, trailers and ledger ([03](03-slices-and-ids.md)).

## What carried over unchanged

- One orchestrator, lanes in worktrees, blind review, one integration branch and serialized merges.
- The model split: the large model builds, the mid model reviews, the small model does busy work.
- Owner questions in one file, each with a default, grouped by what they block, in the owner's language.
- Stages derived from evidence rather than kept by hand.
- Credentials sent only to their vendor's endpoint, never shown, logged or stored; quota caches with numbers only.

## What changed in extraction

Everything specific to the origin was removed: its names, its paths, its slice IDs and its domain. A hashed denylist keeps origin terms out of the repository without the list itself naming them, and the only origin-derived settings live in one scrubbed legacy fixture that passes the same scan.
