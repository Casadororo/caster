# The agent-run 0.3 acceptance

Status: design note, 2026-12-04, for the owner's yes. It replaces how `docs/design/specialists.md` §11 runs the 0.3
acceptance (the owner at their terminal, through the app), not what the acceptance must show. An agent runs it end
to end on a new project the harness makes; the owner does no step.

## 1. The harness

`cargo xtask acceptance` (`xtask/src/acceptance/`) is a test harness, plainly named, never shipped.

- `plan`: prints the stages, the caps and the cut items each stage waits for; starts nothing.
- `run --go [--stages 0-5] [--hours 3] [--max-steps 60] [--budget-usd 30] [--resume <stamp>]`; `--scripted <file>`
  runs the stages against an engine built with `fake-agents`, at no quota, before a real run; its user config reads
  no quota (`[quota] claude = false`), so the account's window, which other sessions burn, cannot hold its engine.
- `run --go --resume <stamp> --rebin` (A7) copies the invoking build's binaries and plugin into the run again, so a
  fix reaches a resumed run; refused while its engine or another invocation runs, or for a `fake-agents` engine on a
  real run. The record and the report keep every build's hashes and name the build each stage ran on.
- `stop <stamp>` holds the project and stops its engine; `report <stamp>` writes the report again from the ledger.
- `script [--out <file>]` writes the agents script of a scripted pass of stages 0 to 5: every agent step the
  scenario causes, played by the `fake-agents` engine (questions asked and structured outputs applied as a `claude
  -p` run's are). Its Head writes working instruments and its exam slices arm the fronts' exams, so the proof jobs,
  which the engine runs for real in a scripted pass too, measure the scripted work. It proves the stages, the card
  table and the checks, not what a model does with its prompt.

The record (`run.toml`, `progress.log`, `report.toml`) goes to `build/acceptance/<stamp>/` of the worktree that runs
it. The project goes to `<temp>/caster-acceptance/<stamp>/`: Claude Code loads every `CLAUDE.md` above a session's
directory, so a project under the worktree would hand this repository's process to every step; the harness refuses a
project dir with a `CLAUDE.md`, `AGENTS.md` or `caster.toml` above it. It copies `xtask`, `caster` and
`caster-engine` into `<run>/bin/` and re-executes from that copy, so `engine start`, which looks beside the running
executable first, launches the copied engine whatever a parallel lane rebuilds; the report records their hashes.

The project is generated: a stdlib-only Python tool that reads a CSV and writes a text summary and an SVG chart, with
unit tests as its gate. Its origin is a bare repository in the run dir, attested private. `setup --plugin none` runs
with a user config in the run (`CASTER_CONFIG`, `[ops] root` inside it); the plugin is materialised against the copied
`caster` into `<run>/plugin/` (`caster_adopt::plugin::materialise`) and the engine's steps load it with
`--plugin-dir` (A3). Nothing is written to the owner's Claude Code settings or caster's machine dir; the steps load
the project's and the local settings only, never the owner's user-level ones (`--setting-sources project,local`,
engine §4.1), as in any real project.

The agent starts `run` with its shell tool's background mode (never `claude --bg`) after looking at its usage, and
reads `progress.log`. The harness polls `next` and `engine status` every 10 s and answers the cards. A wait fails its
stage when a slice's steps of one kind failed twice in a row, which the engine then leaves to the owner; it counts as
the engine does, only the steps of the engine's current run (from the start its lock records), so a `--resume`, which
starts the engine again (stopping one an earlier invocation left running), retries them (A8). The app is not
driven: its acts call the same ops with the app's provenance, which caster-app's tests cover; the report lists its
screens as not checked.

## 2. Playing the owner without weakening the refusal

Each owner act runs in-process: `caster::registry().run_json` on a context from `caster::context_in(project,
EnvFacts::from_vars(vars, true, true))`, the path every owner-act test takes (`crates/caster/tests/engine_ops.rs`,
`crates/caster-adopt/tests/hire_act.rs`). `vars` is an allowlist by name (`PATH` with `<run>/bin/` first,
`SYSTEMROOT`, `COMSPEC`, `PATHEXT`, `TEMP`, `TMP`, `HOME`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `CASTER_CONFIG`,
`USERNAME=caster-acceptance`), never its own environment with markers taken out. The engine inherits it, and steps
use the owner's subscription (`[engine] claude_auth`). Every act reads `{tty: {user: "caster-acceptance"}}`.

1. **No caster code changes.** The owner capability (`caster-op/src/env.rs`), the hooks and the policy are untouched;
   the CLI and the MCP server refuse agents as before. The harness never runs `caster` or its MCP server with a
   cleaned environment, which the hooks forbid and which would work on any project.
2. **Not from inside a project.** It refuses to start when a variable of `caster_op::marker_vars()` other than
   `CLAUDECODE` is set (no engine step, lane or plugin session runs it; SEC.c2 refuses dropping those) or when its
   directory sits in a caster project.
3. **Only its own project.** The path must match `run.toml` of the worktree it runs from, the project's `.git` holds
   the run's nonce, the dir did not exist before the run, and its only remote is the run's bare repository.
4. **Never shipped**: xtask is in no release (`dist` builds `caster` and `caster-engine`), plugin or installer, and
   `caster` re-exports nothing new.
5. **A canary.** At start and at the end, the copied `caster`, run from the harness's environment, must refuse `hold`
   with `OWNER_ONLY`, and the capabilities computed from that environment as `caster::context` does, terminals
   assumed, must deny `owner_act` and name a marker or the agent ancestor. Else the run fails; from a terminal with
   no marker it always fails, since the harness is for agent runs.

These guard against accidents and against agents in a project; they are no barrier to caster's own developer, who can
edit the refusal's code anyway.

The owner's judgment is a table, card to act: a question gets `ask answer` with its default; a quote gets `go`; a
protected refusal gets `allow-protected <ID> <sha8>` only when the refused diff stays inside paths the harness derives
from its own seed (the front's `specialists/<id>/` and the instrument paths of the config it wrote), never from agent
output; `--loosen` only where the scenario asks; the card of the proof jobs that wait for the machine by day
(`status --full`'s `machine`, specialists §8) gets `machine`, once for the jobs it shows (a job queued later is another
card): it approves nothing, and a display proof here is the agents' own tool, spawned with no window. An unknown card
stops the run as `needs-human`, a failure to fix.
A review's `cant_tell` card (specialists §7.8: an open question whose `ask.added` `review record` wrote, listed by no
step) asks the owner's own reading of the evidence, which the table never fakes; nothing waits on it, so the run
leaves it to the owner, names it in the progress log and in the no-card check's evidence, and goes on.

## 3. Caps

- **The project's `caster.toml`**: `[engine] max_agents = 2`; every role on `sonnet`, `max_turns` 60 for the lane,
  40 for the fixer, 20 for the rest, `timeout_min` 25 for the lane, 10 for the rest; `[lane] stall_min = 5`.
- **Each invocation**: `--hours` of wall clock, `--max-steps` agent runs (resumes and retries count), `--budget-usd`
  from the step records' `total_cost_usd` (a proxy under a subscription). At 80% it opens no new request; at a cap it
  holds the project and stops the engine. Overshoot is at most the two running steps, each within its turn cap.
- **A watchdog.** `run` spawns the copied xtask detached as a watchdog that enforces the deadline and the budget and,
  when the harness's heartbeat stops for 5 minutes, holds the project and stops the engine. A dead agent session
  leaves no engine running.
- **Quota**: a usage-limit cut (`state.json`'s limit, a `cut` line) stops the run at once; `--resume` continues.
- **The economy beside other sessions** (A9): caster holds an engine's steps when the account's usage window is projected full, and other sessions of the same account (the lanes that build caster) fill it, so a real run started beside them can sit held for hours. `run --no-quota-hold` writes `[quota] claude = false` into the run's user config, as a scripted run has, and records `quota_off` in `run.toml` and the report; with `--resume` it applies from then on. The economy's own behaviour is then not what the run shows, and a usage-limit cut still stops it.
- **Probes** (stage 0): one Agent call each, `--max-turns 8`, 180 s. Nothing is pushed; no credential file is read.

## 4. The report

`build/acceptance/<stamp>/report.toml`: the run (commit, binary hashes, stop reason `done`, `failed`, `deadline`,
`budget`, `usage-limit` or `needs-human`, steps, turns, cost, time); per stage its status (`passed`, `failed`, or
`skipped` with the items it waits for) and checks with evidence (ledger timestamps, step IDs, refusal codes, sha8);
every owner act with its card; the facts in `xtask real`'s shape for engine §14 and specialists §13; the canary. Text
passes caster's secret redactor, with no environment value but `CLAUDE_CODE_ENTRYPOINT` and no prompt or transcript.
A following change records the facts in `fixtures/claude-code-facts/` and `docs/design/engine.md` §14.

## 5. Stages, now and after MVP-2

| Stage | What it shows | Runs |
|---|---|---|
| 0 Facts | V2, V11, F-AT, an `--agent` from `--plugin-dir` (A4) | now |
| 1 Adopt | `init`, the gate, `setup`, `adopt commit`, the Head, `attest-private`, `engine start`, the canary | now |
| 2 The Head | `request head`, intake, quote, `go`, then plan, brief, build, review, decide and merge by real steps; engine §14, F-MODEL, F-MCPENV (when a step asks) | now |
| 3 Hiring | a basic front, a visual front (headless SVG capture) and a review-only front (owns nothing); `specialist hire`; preparation with every owner act (answers, Allow bound to sha8, `charter open`); the nonce echo (S4); research under `dontAsk` (F-WEB); `hold`, `go`, `cancel`; a held front starts nothing | now (SP18.a) |
| 4 Requests by name | one per front and one to two names, each routed and merged; no display name in a step's prompt | now |
| 5 Proof | armed exams, proof jobs, receipts, a failing item as a MUST finding and its fix, the reviewer's evidence copy, `proof show` withheld; the harness's own lanes carry a bad exam, a dropped item and an unproven class change, refused `EXAM_INVALID`, `RATCHET`, `PROOF_MISSING`; one `--loosen` | now (SP10.b-d, SP11.b, SP12.b-c, SP13.a-b, SP13.d, SP14.a, SP15.a, SP15.d, SP16.a) |
| 6 Correction, certification | cut B | if cut B stays in 0.3 |

`smoke` (A1) runs before them when asked (`--stages smoke`): it adopts a one-file project, answers one card from the
table, starts the engine held and stops it, with no agent step, so it proves the harness at no quota under `--scripted`.
Stages 0 to 4 run on what is pushed (MVP-1, SP10.a, SP11.a, SP12.a) plus SP18.a, once A1 to A4 and A6 land. Not probed:
F-BASH, F-PNG, F-IMG, F-WIN, F-LOCK (no display, no heavy build); U1, F-ENTRY, F-DMI (the owner types them).

Stage 5 (A5) runs on the exams stage 3's exam slices armed; the basic front (`summary`) carries it. The owner commits a
slip to main that the gate lets in and the front's lints item does not (an import nothing reads), then sends the front
a request by name: its slice's proof job fails that item, the review carries the engine's MUST finding, the decision
sends it to a fix, the fix's proof passes and it merges. The checks read `proof show` (the owner's read), the step
records, the ledger, the evidence's manifests, each review step's evidence listing, and the project's own PreToolUse
hook, run as for a `caster:reviewer` subagent, which must deny `proof show` and `evidence file` and pass `slice show`.
Then `charter open` asks the front to raise its lints threshold, and the table's Allow for that slice carries the
scenario's one loosening, `summary.lints.threshold=2`. The harness's own lanes are branches it commits itself (git's
plumbing, no worktree, no hook), judged by `merge plan`, which runs every check `merge stage` runs and names each
refusal's code, and deleted after, under a hold on all work: a bad exam (a severity on an item) and a dropped item
under the charter slice stage 5 opened and merged, so the charter scope admits them and the refusal is the exam's own,
and a change to the front's class under a slice ID no plan holds, which no receipt covers. A real run depends on the
models' exams: an exam whose lints miss an unread import, or whose items the preparation left unarmed, fails the stage
with that evidence.

The acceptance does not exercise SP13.c, SP14.b, SP14.c, SP15.b, SP15.c, SP15.e, SP16.b, SP17.a, SP17.b,
SP18.b-SP18.f and SP19.a-SP19.f (20 of 38): fail-to-pass, hand-offs between fronts, rubrics and their verdicts, kill
tables, golden rules and their lifecycle, machine leases and the night, and their app screens. Its visual front runs
deterministic items only; its goldens rest on the Allow alone. 0.3 passes it without those items, so they move to 0.4
unless the owner wants a windowed visual front in 0.3; then SP16.b, SP18.b, SP18.e, SP19.a and SP19.b come back with a
stage that shows them. SP20.a stays, rescoped to what ships.

## 6. Changes

| ID | Size | Change | Files |
|---|---|---|---|
| A1 | M, review | xtask: the harness: record, project, guards, owner context, canary, caps, watchdog, report, `stop`, `--resume`, `--scripted`, and its own `smoke` stage | `xtask/Cargo.toml` (internal edges to `caster`, `caster-op`, `caster-adopt`, `caster-templates`, and `caster-io` for the ancestor walk, the detached watchdog and the ledger: full gate), `xtask/src/acceptance/` (new: `mod.rs`, `record.rs`, `owner.rs`, `report.rs`, `smoke.rs`), `xtask/src/capabilities.rs` (CAP001: xtask takes the caster lib), `xtask/src/main.rs`, `xtask/tests/acceptance.rs` |
| A2 | M | xtask: stages 0 to 4: the seed project, drafts, the card table, the checks | `xtask/src/acceptance/scenario.rs`, `xtask/src/acceptance/seed/**` (new); `mod scenario;` and its stages in `built_stages` (`mod.rs`) |
| A3 | S, review | engine: steps pass `--plugin-dir` from the user config's `[claude] plugin_dir` (machine scope: no lane sets it) | `crates/caster-contracts/src/config.rs`, `crates/caster-claude/src/headless.rs`, `crates/caster-engine/src/claude.rs`, `schemas/v1/`, `docs/design/engine.md` §4 |
| A4 | M | xtask real: its project moves to the temp dir; a probe agent without the Skill tool names a skill holding a nonce in `skills:` by bare name, and a control agent names a missing one, each launched by one exact Agent call; V2 from the nonce in the subagent's own output (SubagentStop), V11 and F-AT from SubagentStart; one `--agent` session from `--plugin-dir`; records the facts | `xtask/src/real.rs`, `fixtures/claude-code-facts/` (new file), `docs/design/engine.md` §14 |
| A5 | M | xtask: stage 5 on the fronts' armed exams: the owner's slip and a request whose proof fails, is fixed and merges; receipts, evidence, the reviewer's copy, `proof show` withheld; one `--loosen`; the harness's own lanes; the scripted pass's working instruments and armed exams | `xtask/src/acceptance/scenario.rs`, `xtask/src/acceptance/instruments/` (new), `mod.rs` (`built_stages`, default stages 0-5); the `fake-agents` engine's decide and fix pin the review's commit (`crates/caster-engine/src/scripted.rs`) |
| A6 | S | process: AGENTS.md's real-run bullet and "nothing goes outside the repository" allow the acceptance's temp project and name the harness as the only owner stand-in; specialists §11 points here | `AGENTS.md`, `docs/design/specialists.md` |

Order: A3 and A4, then A1, A2 and A6; a cheap pass of stages 0 to 2, then 3 and 4; A5 when its items have merged.
