# The engine: caster is the orchestrator (wave 8, release 0.2)

Status: proposed, 2026-11-20. This document designs wave 8. architecture.md and app.md stay the reference for what they cover; where this document changes them, the slice that builds the change updates them.

## 1. Why

Until 0.1, the orchestrator is a Claude Code session. `caster up` starts `claude --bg "/caster:orchestrate <nonce>"` (`crates/caster-adopt/src/up.rs:50`), and the orchestrate skill loops: MCP `status`, MCP `next`, do the top action's `do` payload, repeat. The owner's first real adoption (hexbore, 2026-11-20) showed what that costs:

- **The loop is mechanical but runs on model tokens.** In the origin project the orchestrator session was about two thirds of the Claude spend.
- **An answer reaches the session by paste or polling.** The owner answers in the app, then pastes a nudge into the session ("Answer and tell") or waits for the session to poll. The owner rejected the paste.
- **A background session cannot edit the main checkout.** Claude Code confines background sessions to worktrees. The orchestrator could not set `gate.verify` or make the adoption commit on a branch with no commits, and asked the owner to edit `caster.toml` by hand.
- **The app watches a conversation.** The owner gains little over Claude Code itself. Owner, 2026-11-20: "caster é o orquestrador, ele gerencia todos os agentes, todas as tasks e steps, e para oq ele precisa que seja raciocínio ele tem um agente para fazer o trabalho".

**Decision.** A caster process, the engine, runs the loop. It does mechanical steps itself and starts an agent only for a step that needs reasoning. Agents are short `claude -p` sessions with a closed prompt. No Claude session orchestrates.

**Decision, same day: Claude only.** Secondary executors (Kimi, Codex, generic) leave caster in 0.2. Owner: "não vi vantagem dele sobre o claude, mesmo custo, mas o claude é melhor". The engine starts only `claude`. Slice E7 removes the executors (§11).

## 2. Shape

- **The crate.** `caster-engine` is a tier-4 crate and binary (`caster-engine.exe`), like the cockpit. It depends on the `caster` lib and runs ops in-process through the registry, so the engine and the CLI share every rule. It needs `caster-state` (`next`, the collector), `caster-flow` and `caster-merge`, all tier 3. Only tier 4 may depend on several of them (architecture §1, the tier table).
- **One engine per project.** It runs as a detached process that outlives the app's window.
  - `caster engine start` and `caster engine stop` are owner acts. Like `caster up` today, they are refused in an agent shell, a sandbox or a confined process.
  - `caster engine run` is the foreground loop that `start` launches.
  - `caster engine status` reads the engine's state.
- **Its files.** It keeps everything under `@ops/engine/`:
  - `engine.lock`: `{pid, started_at, host, version}`, taken with the same create-new-and-check-pid rule as `runs/<exec>/<ID>.lock`;
  - `state.json`: the engine's state word, its reason, the running steps and the time of the last tick;
  - `steps/`: one record per step (§3).
  - The ledger gets `engine.started`, `engine.stopped`, `step.started` and `step.ended`.
- **The tick.** It runs every 2 s, and sooner on a file event: the same watcher rules as the app's `watch.rs`. Each tick:
  1. read the hold, the budget verdict and the questions;
  2. compute `next` (`caster_state::next`);
  3. reconcile the running steps;
  4. start what may start (§6);
  5. write `state.json`.
- **The app** starts it, stops it and shows it (§9). It never runs the loop itself.
- **As built in E1b.**
  - The three ops live in the `caster` lib (`crates/caster/src/engine.rs`), since `caster-engine` depends on that lib and not the reverse. `engine start` (`Effect::Owner`, refused on an unborn integration branch) spawns `caster-engine run --project <ID>` detached, found beside the running executable (`caster`, or `caster-app` when the app starts it; `xtask install` puts both in the same bin dir) and then on `PATH`, with `CASTER_ENGINE=1` and a single-use start token (`@ops/engine/start-token.json`, 2 minutes, its nonce in `CASTER_ENGINE_TOKEN`), so the loop runs only after the owner act. `caster-engine run` is the binary's own command, not a `caster` subcommand.
  - `engine start` claims the start under the ops lock. It is refused (`RUN_ACTIVE`) while a live engine holds the lock or another start's token is still fresh. An engine that does not take its lock within 20 s is killed with its process tree, its token is deleted, and the start fails with `LOCK_TIMEOUT`.
  - The app starts the engine in-process through the registry, so nothing waits on a pipe. A caller that reads `caster engine start` through a pipe on Windows waits for the pipe's end, which comes only when the engine ends: the detached engine inherits the caller's inheritable handles (fact V14, `caster_io::proc::spawn_detached`). From a script, redirect the output to a file.
  - `engine stop` writes `@ops/engine/stop.json` and waits (`--wait S`, default 30 s) for the lock to go: the loop checks the request every 100 ms, cancels its agent steps and releases the lock. There is no file watcher yet: the tick polls every 2 s.
  - The lock is taken create-new under the ops lock. A lock whose pid is dead on this host is taken over with a note on `engine.started`. A lock from another host is never taken over, because its pid cannot be checked here.
  - `engine status` lists the step records, newest first. It says `interrupted` when `state.json` reports a running engine but no live engine holds the lock. The StatusCard carries the same summary as `engine`.
  - The ledger lines name the step's kind `step_kind`, because `kind` is the line's own tag. Their source has `engine: true`.

## 3. Steps

A step is one unit of the engine's work. Its record is `@ops/engine/steps/<step>.json`, where `<step>` is `<date>-<seq>-<kind>-<slice>`. Fields:
- `kind`, `slice`, `attempt`;
- `state`: queued, running, waiting_owner, limited (E3, §4.4), done, failed or cancelled;
- `started_at`, `ended_at`;
- `agent`: `{role, model, session_id, pid, cwd}`, absent for a mechanical step;
- `questions`: the `Q<n>` it asked;
- `result`: a summary of at most 10 lines;
- `cost`: `{usd_estimate, input, output, cache_read}`;
- `error`.

An agent step streams to `steps/<step>.jsonl`.

*As built in E1b:*
- The step ID is `<YYYYMMDD>-<NNNN>-<kind>[-<slice>]`, where `NNNN` is one more than the day's highest.
- The record adds four fields:
  - `action`: the `why` of the `next` action it serves; steps with the same kind, slice and action count as the same work's attempts;
  - `recoveries`: the resumes after a lost process;
  - `resumable`: a step a stop cancelled;
  - `agent.pid_started`: the process's start time, for the liveness check of §8.
- Lane branches are `lane/<ID>`, and `lane/*` joins the default `git.lane_branch_globs` as an agent lane.
- The worktrees go under `[engine] worktrees` (default `../{project}-lanes`, relative to the main root). A worktree that already holds the branch is reused, and an existing branch is checked out without `-b`.
- A merge step never stages over a merge already staged (the owner's, or one left behind). It fails with "a merge of <ID> is already staged; finish or abort it" and leaves that stage as it was. It aborts only a stage it made itself: on a FIX item left (`REVIEW_UNDECIDED`, because decide steps come in E3), a conflict or a failed finish. A clean merge of a slice is followed in the same tick by the cleanup; a merge without a slice has none.
- The cleanup removes the worktree (with its per-slice target dirs inside it) and the branch, prunes, and removes the `{id}` scratch dir only. It touches only the engine's own lane dir: the slice ID must be one plain path component, and the dir must be a direct child of `[engine] worktrees` that does not hold the main checkout. Git errors fail the step. The dir is deleted only when `git worktree remove --force` succeeded and left files behind, or when the dir is itself the checkout of `lane/<ID>`. Anything else fails the step and the dir stays.
- Each tick plans at most one cleanup, before the ranked actions, for a merged slice the engine launched whose lane dir or `lane/<ID>` branch is still there and whose last cleanup is not done. That cleanup does not end the tick's plan. Every cleanup serves one action (its `why` is fixed), so a failing cleanup counts toward the failures-in-a-row rule of §6.
- An agent step's record is written (running, no agent) before `Agents::start` is called, then rewritten with its agent.
- E1b's binary runs `NoAgents`, so it runs mechanical steps only. Agent steps run behind the `Agents` trait (start, poll, cancel, resume, alive), and E1c supplies `claude -p`.
- The scripted fake (`caster_engine::scripted`) compiles only under `cfg(test)` or the `fake-agents` feature. Only the crate's own dev-dependency enables that feature, so `cargo install` and `xtask dist` never build it.

### 3.1 Mechanical steps: no model

| What | The engine runs |
|---|---|
| `push` | the `push` op: gate pass, attested private origin, non-agent caller, as today |
| a clean merge (`merge`, no FIX item left) | `merge stage`, then `merge finish`: acceptance, gate, STATUS line, `merged` |
| a lane's worktree | `git worktree add <worktrees>/<ID> -b lane/<ID> <base>`, then `lane setup --id <ID>`; since SP11.b its `[lane] setup` commands run as a job (§3.4) |
| after the brief step | write the brief the agent returned, `brief lint`, `brief commit` |
| after the plan step (the `slices` step, E3) | `slice new <ID> --title … [--depends …] --commit`, once per planned slice |
| after a review | `review record <ID> --stdin` with the reviewer's JSON |
| after a decide step | `decide` once per finding |
| after a build or fix step | `lane report --stdin` with the lane's final report |
| `check_run`, `check_stalled` | the engine watches its own children: pid, stream activity (§4.4) |
| after `merged` | remove the lane's worktree, its branch and its target dirs |

The engine runs no shell command that a model wrote. Everything a model decides runs inside that model's session, under caster's hooks, or comes back as structured output that the engine validates and applies through an op.

### 3.2 Agent steps: `claude -p`

| Step | Role (plugin agent) | cwd | Writes files | Returns |
|---|---|---|---|---|
| plan | `planner` (new, sonnet) | main root | no | JSON: the first milestone's slices, in dependency order |
| brief | `brief-writer` | main root | no | the brief's text (the engine writes and lints it; findings go back by `--resume`) |
| build | `lane` | its worktree | yes, in the worktree only | the lane report |
| review | `reviewer` | the lane's worktree | no | `caster.review/1` JSON |
| decide | `decider` (new, sonnet) | main root | no | one decision per finding |
| fix | `fixer` | the lane's worktree | yes, in the worktree only | the lane report |

- **Agents outside a worktree never write.** The plan, brief, review and decide steps return `structured_output` (`--json-schema`), and the engine applies it. Only build and fix steps write, and only inside their worktree.
- **The merger agent goes away.** A merge with FIX items or a conflict becomes a fix step in the lane's worktree: merge the integration branch into the lane, apply the FIX items, pass the gate. The engine then merges mechanically. No agent edits the main checkout, which is why Claude Code's worktree rule for background sessions no longer matters.
- **As built in E3.**
  - **Roles.** `Role` gains `planner` and `decider` (appended, so the order of the older roles holds), each with a plugin agent (`templates/plugin/agents/{planner,decider}.md.j2`, rendered into `plugin/agents/`) whose `tools:` are `Read, Grep, Glob`, `StructuredOutput` and `ask_add` (E6a), a `[roles.planner]` and `[roles.decider]` entry (sonnet, 60 turns, 30 min) and an engine contract (`templates/engine/{plan,decide}.md.j2`). The two have no `color:`: the eight colors Claude Code offers are taken, and they run only as engine steps. The fix step uses the existing `fixer` agent and contract `templates/engine/fix.md.j2`; `[roles.fixer]` now defaults to 120 turns and 60 min, since a fix step merges, fixes and passes the gate.
  - **Tools** (`caster_engine::claude::role_tools`): the planner and the decider get `Read`, `Grep`, `Glob` and `ask_add`; the fixer gets its plugin agent's tools (`Bash`, `Read`, `Edit`, `Write`, `Grep`, `Glob`) and `ask_add`. `caster_state::ops::ASK_ROLES` gains the three roles.
  - **The plan step** starts when the plan has no slice (`TickView.plan_empty`: no slice derived and none in the plan file) and no plan step's slices wait. Its prompt names the project, `[project] milestone` (or the README and docs when none), the ID grammar and the plan file; its schema is `{milestone, slices: [{id, title, depends}]}`. The engine checks the slices before any `slice new` (`caster_engine::mech::check_plan`): one at least and 30 at most; each ID non-empty, listed once, a plain path component (`mech::lane_id_ok`) and of the project's grammar (checked by `slice new` itself under `--plan`, which writes nothing); a title of one line, at most 200 characters, with no secret-like text (`caster_formats::secrets::guard`, as a decision's reason); an ID already planned only as the very same entry; each dependency a slice listed before it or planned already, never itself. The problems go back once in one line ("The engine cannot use your plan: …"); a second refusal fails the step, and nothing is written.
  - **A plan added in part resumes where it stopped.** A checked plan is written to `@ops/engine/plan.json` (`EnginePlan {v, step, milestone, slices}`), and the plan step ends. The next tick's mechanical `slices` step first checks the file's slices again with `check_plan` (the file may have changed since the plan step wrote it), so a file that does not check adds no slice and fails the step; then it adds the slices in order with `slice new --commit`, skipping a slice planned already as the same entry, and removes the file once every slice is in. When a `slice new` fails, the file stays, the step's error names the slices added before it, and the next tick runs the step again (left to the owner after two failures in a row, §6). A slice planned meanwhile as another entry fails the step (`TXN_CONFLICT`). An engine that stops during the step leaves the file, and the next start resumes it. The choice over all-or-nothing: each `slice new --commit` is its own commit through the gate, so undoing the added ones would rewrite the integration branch.
  - **The decide step** runs in the lane's worktree, its cwd, when `next` ranks a decide action: read-only, as the reviewer (`Read`, `Grep`, `Glob`, the hooks' reviewer rules), rather than a main-checkout session pointed at a sibling worktree's path. Without the worktree it fails, as a review does. It pins the review's commit (`StepAgent.review_sha`) and refuses to start without an open finding. Its prompt lists the open findings (number, severity, lens, place, summary, evidence, failure scenario, proposed fix) and the brief's path. Its schema is `{decisions: [{n, decision: fix|no_change|later, reason}]}`. Each decision must name an open finding, once, with a reason that holds no secret-like text, and every open finding needs one. A MUST finding is a blocker: it must be decided `fix`, never `later` nor `no_change`; the fixer still verifies each FIX item and may reject it with evidence (its report's `Deviations`). Otherwise the output goes back once. A review that moved during the step fails it. The decisions go to `review decide`, one by one.
  - **The fix step** replaces the merge step of a slice whose review has FIX items and no fix yet (`TickView.to_fix`), or whose last merge stage conflicted, or was refused for what the lane can fix (§6), with no fix step done since. It runs as the `fixer` in the lane's worktree and pins the review's commit. Its prompt names the worktree and branch, the merge's error after a conflict (`AgentTask.note`), the steps (`git merge --no-edit <integration>` in the lane, the FIX items, `caster lane commit`) and the FIX items with their reasons. It ends with the lane report, applied through `lane report` as a build's. The engine then records the fix with `caster_merge::review::record_fix` (a library call, no op and no agent tool): only over the reviewed commit the step pinned, only at a lane head that descends from it, and only when the lane branch's tip is that head (not only the worktree's `HEAD`); `Review.fixed = {sha, step}`. A new `review record` drops it.
  - **A fix carries no unreviewed content.** The rule compares content, not file names. For every path whose tree entry differs between the reviewed commit and the fix's head (`git diff --name-only --no-renames --ignore-submodules=none -z <reviewed> <head>`: content, mode, type, a symlink's target, a submodule's commit, or presence, so renames, deletions and edits inside a merge commit all count), the head must hold what the integration branch holds, at its tip or at the commit of it the lane merged (their merge base, when the tip moved on since the fixer's merge): that content came from merging the integration branch. Otherwise the path must be a file a finding decided `fix` names, a test beside one, or a path the stage of the merge this fix serves left conflicted. A test beside a FIX file is a regular file at the fix's head (mode `100644`: no symlink, submodule or executable) and, when the FIX file has a crate root (the non-empty part of its path before its nearest `src`), a Rust source or a fixture (`.rs`, `.json`, `.jsonl`, `.toml`, `.txt`, `.md`, `.snap`, `.yaml`, `.yml`) under `<root>/tests/` or a test-named file under `<root>/src/`; without one (a file at the repository's root, or under a top-level `src`), only a test-named file in the FIX file's own directory; never a path with a component that starts with `.git`, anything under `src/bin/`, a file no fix may change (below), nor a `*.sh`, `*.ps1`, `*.cmd` or `*.bat` script. The conflicted paths are noted by the merge step before it aborts its stage (`caster_merge::merge::conflicted_paths`, `StepRecord.conflicts`, new) and copied to the fix step that serves it. Anything else, and `record_fix` records nothing (`FixRecord::Beyond`): the step is done, its result names the paths, and the lane's head is stale against the review, so `next` asks for a re-review; no new state. A fix that changed nothing (the lane's head is still the reviewed commit, its fixer having rejected every FIX item) records nothing either (`FixRecord::Unchanged`): the review stands as decided, the step fails, and the merge, still a fix step, is left to the owner after two failures. Any other refusal of `record_fix` (`REVIEW_STALE`) fails the step.
  - **A FIX item opens only the lane's own files** (`caster_merge::review::fix_scope`). A reviewer's free text names a finding's file, so before anything else `record_fix` checks every file a finding decided `fix` names: it must differ between the merge base of the integration branch and the reviewed commit, and that commit (the lane's own changes), and be none that no fix may change whatever a review says: a `Cargo.toml`, `Cargo.lock` or `build.rs` anywhere, anything under `.cargo/`, `.github/`, `.caster/` or `.claude/` (`never_fixable`), or a protected path of the integration branch's config, but, for a charter `S` slice an owner act opened, the protected paths its charter step may write (docs/design/specialists.md §9.3, SP5.c). A FIX item outside that scope makes the step fail with the files and why (`FixRecord::OutOfScope`), the fix that changed nothing included; nothing is recorded, so once the fixer moved the lane past the reviewed commit, the lane goes back to review, and otherwise the merge, still a fix step, is left to the owner after two failures.
  - **No replace ref stands in for an object.** Every git child caster spawns runs with `GIT_NO_REPLACE_OBJECTS=1` (`caster-merge`'s `Repo`, `caster-io`'s `gitx`, the engine's own calls, and the other crates' git runners), so a `git replace <reviewed> <head>` cannot make the reviewed commit read as the fix's head. `record_fix`, `merge stage` and `merge finish` also refuse (`POLICY_DENIED`, naming the refs) while `refs/replace/` holds any ref, and the hooks deny every agent `git replace`, an argument naming `refs/replace`, `git update-ref --stdin` and `git fast-import` (R-GIT-03).
  - **A reviewer decides nothing.** The engine drops a finding's `decision` and a `fixed` from a review step's output before it records it; `review record` and the SubagentStop hook drop a `fixed` too.
  - **The merge after a fix.** A review covers `fixed.sha` when it has one, else `sha` (`Review::covered`): `merge stage`, `merge finish`, `merge plan`, `review check` and the stale-review flag all compare the lane's head with it, so the fix commit is merged without a second review. `merge stage` reports `fixed`, and the engine's merge goes on with FIX items when the stage's source is the fixed commit. A lane that holds a merge commit (the fix merged the integration branch) is staged as one `git merge --squash` of its head (`MergeLock.squash`), so the conflict resolution is kept; a lane without one is cherry-picked as before. The squash brings the lane's whole content against the integration branch, the merge commit's resolution included, and that content is covered: by the review, which saw the lane at its head, or, for a fixed lane, by `record_fix`'s guard, which admits no content beyond the reviewed commit's and the integration branch's but the FIX items' files, the tests beside them and the stage's conflicted paths.
  - **Confinement.** The hooks resolve the planner and the decider to the reviewers' actor (`caster_hooks::role`): they write nothing (R-REV-01) and read no review, decision or ops file (R-REV-02), registered by a step token or as plugin agents. The fixer is confined as a lane in its worktree, as before.

### 3.3 Agent steps in E1c

- **`ClaudeAgents`** (`crates/caster-engine/src/claude.rs`) implements `Agents` with `caster_claude::headless`. The shipped binary uses it. Tests set its `cli` to the `fake-exec` binary.
- **One thread per running step.** The thread runs `headless::spawn` with the step's `StepControl` and sends the outcome on a channel, and `poll` reads that channel. After a restart, a live step (§8) is followed from its record: the engine waits for the pid to end, then reads the `result` line of the step's jsonl.
- **What each kind gets and returns:**

  | Kind | Prompt on stdin | `--json-schema` | Applied through |
  |---|---|---|---|
  | build | the prompt of `lane plan <ID>` | none | `lane report <ID>` with the final message |
  | review | the text of `review packet <ID>` | `caster.review/1` | `review record <ID>` |
  | brief | the slice's plan entry and the brief's sections | `{ "brief": string }` | `brief new` if absent, the text written, `brief lint`; findings go back once by `--resume`; then `brief commit` |

- **The contract.** `--append-system-prompt-file` points at `@ops/engine/contracts/<kind>.md`, rendered from `templates/engine/<kind>.md.j2`. It tells the agent:
  - it runs headless, and nobody reads it until the end;
  - for a build, the engine already made the worktree and ran `lane setup`;
  - to ask through `ask_add` with a default and go on;
  - what its final output is.
- **Tools.** A role's `--allowedTools` are an allowlist per role: the lane gets the `tools:` of its plugin agent (`templates/plugin/agents/`), the reviewer `Read`, `Grep`, `Glob` and `Bash`, the brief-writer `Read`, `Grep` and `Glob`; a role whose step has a schema also gets `StructuredOutput`, and every role `ask_add` (E6a).
- **Before the spawn**, the engine writes the step token of §5 and picks the session UUID.
- **Output checks.**
  - A final message or structured output that fails to parse, or fails its schema, goes back once by `--resume` with the error. A second failure fails the step.
  - `is_error`, or a `subtype` other than `success`, fails the step.
- **Stalls and timeouts.**
  - No stream line for `lane.stall_min` kills the process tree. The step resumes once, with "Continue where you stopped." and `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1`. A second stall fails it.
  - Past `roles.<role>.timeout_min`, the step fails as timed out.
  - Usage limits are E3.
- **Cost.** The result's `total_cost_usd` and `usage` become the step's `cost` and go on its `step.ended` line.
- **As built in E1c.**
  - `caster_engine::claude::ClaudeAgents` runs the user config's `[claude] cli`. A `fake-agents` build still takes the scripted fake when `CASTER_ENGINE_FAKE_AGENTS` names a script.
  - **`--json-schema` is inline.** The CLI reference (read 2026-11-20) takes the schema itself, not a file. `StepSpec.json_schema` is the schema's JSON text, passed on one line; `spawn` refuses one that is not a JSON object.
  - **A resume repeats `--model` and `--json-schema`.** The CLI does not document that a resume keeps them. It does document that a session records its system prompt, so the contract is not given again.
  - **The stream is a file, not a pipe.** The child's stdout is the step's JSONL, and a thread follows the file: each new line stamps `last_line_ms`, and the last `result` message is the outcome. A step therefore outlives an engine that ends, and the next engine follows it by its pid (`StepControl.pid`, new) and reads its result with `headless::final_result`: the last `result` line after the last `system`/`init` line.
  - **A pid is a process only with its start time.** `headless::spawn` reads the child's start time right after the spawn, while it still holds the child, so the pid cannot be another process's yet (`StepControl.pid_started`), and the agent records both. A pid without its start time never matches (`process_matches`): the engine neither follows nor kills it, and takes its step as dead, so recovery applies the JSONL's result or resumes.
  - **A followed step** is watched by its pid and start time, through one process table refreshed for that pid only, once a second (`headless::ProcessWatch`). Its stall is a JSONL that stops growing, and a stop, a stall or the timeout kill its tree by pid (`headless::kill_tree`) when the watch still sees it. A lost step whose JSONL already ends with its result is applied rather than run again; it still counts as its one recovery.
  - **The engine's thread waits at most 1 s for a run's pid.** The run's own thread waits up to 20 s and then fails the run. A pid that comes later reaches the record at a later poll. `AgentPoll::Relaunched` hands the engine the agent of a resume inside a step (after a stall or a send-back), or a pid it did not know yet, so the record holds the live pid. The session the result reports replaces the picked UUID for later resumes and on the record.
  - **A resume marks the stream.** Before every resume the engine appends `{"type":"caster","subtype":"resume"}` to the step's JSONL (`headless::mark_resume`), and `final_result` reads only what follows the last mark or `init` line. A resume cut before its first line therefore never hands back the result of the run before it.
  - **`Agents::poll` and `Agents::cancel` take the step record mutably.** `ClaudeAgents` keeps the step's tallies there, and the engine writes the record whenever a poll changed it, besides `Relaunched` and the end.
  - **The output checks are the ops'.** A build's final message is checked by `lane report`'s parser, a review by `review record` (`caster.review/1` and `[review]`), a brief by the presence of its `brief` text. A refusal coded `REPORT_INVALID`, `REVIEW_INVALID`, `BRIEF_LINT`, `SECRET_DETECTED` or `USAGE` goes back once; any other error fails the step. A build's or fix's report that the parser reads but whose `Accepted:` line is missing or does not start with yes, partly or no goes back once too, before `lane report` (`caster_formats::report::parse_lane_report_stated`): `lane report` would record the default `no` (or its lenient reading, `none` as `no`), and the slice would read `rejected` though its lane never said so. A brief's lint findings have their own single round, so a brief can go back twice: once for a malformed output and once for lint.
  - **A review's `sha` is checked against the commit the step pinned.** When a review step starts, the engine records the review packet's commit on the step's agent (`StepAgent.review_sha`), and the `--json-schema` it passes requires `sha`. The review must name that commit: an empty `sha`, or another commit, goes back once with the reason and then fails the step. A `sha` of 7 or more hex digits that starts the pinned commit counts as it and is written in full. An empty `id` is filled in with the slice; another slice goes back once too. The engine always sets `reviewer`, to the step's model, whatever the model wrote there. (Before round 2 of E1c's security review, an empty `sha` was filled in from a packet recomputed when the output was applied, so a lane that committed meanwhile had the review recorded against its new commit.)
  - **The brief's prompt** is its plan entry (`depends`, `touches`, `gate`, from `slice show`) and the text of its working copy: the owner's, else the skeleton `brief new` writes, which the start removes again once read. The engine writes the brief a step returns only for its `brief lint` and `brief commit`, and puts the working copy back as it was when they fail, so no brief of a running step sits in the integration worktree: an untracked file there keeps the gate hook from recording a pass for any commit made meanwhile, and caster's commits refuse it (`Git::commit_gated`, architecture §8.3). A run of 2026-12-05 had one brief committed while another step's skeleton sat there, with no pass, and its push refused `GATE_MISSING`. The entry's `title` and `goal` (a charter slice's, specialists §6.1) are quoted, each line after `> ` with control, invisible and bidi characters dropped (`caster_formats::invisible`) and secrets redacted after the quoting, and called data that changes no rule of the step; a goal over 4,000 characters is cut. `depends`, `touches` and `gate` are each kept on one line with nothing hidden. `brief commit`'s summary is the plan's title.
  - **A slice its lane rejects is briefed again once (as built, acceptance pass 14).** A slice whose latest lane report reads `Accepted: no` (`rejected`) got only the owner's card from `next`, and no owner act clears the flag, so a lane that stopped under its brief's stop rule ("the dossier lacks a needed source") ended the run. Now, when no diagnosis is planned for it, no review of it is recorded (reviewed work stays the owner's to re-plan), no lane started after the report, its dependencies merged, it was not briefed again before and the re-brief's brief steps did not fail twice since the report, `next` ranks a brief action for it (`REBRIEF_WHY`, first among the briefs; none while the owner's hold blocks the brief writer) instead of the card, and `TickView.rejected` leaves it out. The engine's brief step for it starts from its committed brief as the skeleton and adds the report's deviations and open items to the prompt, quoted as data like the plan entry's words (each redacted, then capped), with the ask for a new brief that accounts for them (narrow the goal, or name what the lane lacked). Its apply, for a step of that `why`, first checks that the slice is still rejected and its lane, if any, still at the report's commit (else the step fails and nothing goes); an unchanged brief goes back to the session; then it lints the new brief, keeps the rejected lane's head under `refs/caster/rejected/<ID>/<sha7>` (`mech::park_rejected`), removes the lane (`mech::cleanup`: worktree, branch, scratch) and its finished `lanes.json` records (`caster_flow::forget_lanes`, so the new lane in the same path records its own `lane.started`), and commits the brief, which replaces the old one. A done brief step of that `why` that ended after the rejected report supersedes it (`derive`: the report is no longer the slice's, so the slice is briefed, not rejected) and sets `SliceFacts.rebriefed`, timed or not; the next launch starts a new lane from the integration head. A second rejection finds `rebriefed` set and gets the owner's card, as before, so a slice is briefed again at most once; so does a re-brief whose brief steps failed twice (a commit that fails after the cleanup leaves the slice rejected with its lane parked under the ref). The acceptance harness stops on a rejected slice only when `next` does not brief it again.
  - **The contracts** (`templates/engine/{build,review,brief}.md.j2`, rendered by `caster_templates::engine_contract`) tell the agent to go on with a default and name the choice in its final output. `ask_add` is an orchestrator-only MCP tool until E2 opens it to the step roles (§7).
  - **Tools are an allowlist per role** (`caster_engine::claude::role_tools`), so a tool added to a plugin agent's `tools:` reaches no reviewer or brief-writer; the reverse also holds, since an `--agent` session gets no tool outside its agent's `tools:` (§14), so every allowlisted tool is listed in the agent too, as a test checks (E6a). The lane gets its plugin agent's `tools:` (`caster_templates::agent_tools`). The reviewer runs in the lane's worktree and gets `Read`, `Grep`, `Glob` and `Bash`, which the hooks confine to the reviewers' allowlist (R-REV-01); its caster MCP read tools are none, since architecture §9 gives reviewers no caster MCP tool. The brief-writer runs in the main checkout and gets `Read`, `Grep` and `Glob`: the engine writes, lints and commits its brief. The brief-writer, reviewer, planner and decider also get `StructuredOutput`, the tool `--json-schema` adds for their output. No other role runs an engine step. The list also keeps every MCP server but caster's out of a `-p` session: under `--permission-mode dontAsk` a tool outside `--allowedTools` is refused without a prompt, while the PreToolUse hook passes an MCP tool that is not caster's for every role.
  - **Every run has its step token** (§5), written by `caster_hooks::files::write_step_token` under the ops lock as `engine/tokens/<nonce>.json`: the start's names the session UUID the engine picked (`session_id`), and each resume's names the session it resumes (`resume_of`). The nonce is 32 hex digits from the operating system's CSPRNG (`caster_adopt::try_nonce`), and an existing token is never replaced. The token's `worktree` is the step's cwd (the main checkout for a brief). A run's token lives only until its SessionStart is past: the run's thread removes it as soon as a step token registered the step's session since the token's creation (checked once a second, `caster_hooks::files::step_registered`), or the run's first stream line came (`StepControl::lines`, which skips a hook's `system`/`hook_*` event lines), and when the run ends; so a start that fails leaves none. The session UUID is a version 4 UUID from the same source.
  - **The timeout counts run time.** `ran_ms` on the step record adds up the step's runs: each run's time is added when it ends or a stop cuts it, and written every 30 s while it runs. The run clock starts again at a resume or a follow, so the time while no engine ran never counts. `ClaudeAgents.stall` and `.timeout` override `lane.stall_min` and `roles.<role>.timeout_min` for tests.
  - **"Once" is once per step.** The step record keeps `stalls`, `refused`, `lint_rounds` and the summed `cost`, and a session rebuilt after a restart starts from them: a step sent back before a restart fails on its next refusal after it.
  - **A run that ends without a result line** fails the step.
  - **Cost.** The runs of a step add up. `input` counts cache writes, and `step.ended` gains `cost` (`caster.ledger/1`).
  - **Model text is redacted.** Text a model wrote that reaches an error, the step record or the ledger (a quoted result, a refused output, a review's verdict) goes through `caster_formats::secrets::redact` first. A start that fails says why in a fixed sentence, never with the run's output.
  - **A run's thread that dies** before its spawn returns cancels the run and kills its tree when its pid still names it, then fails the run.
  - **Environment.** `CASTER_ENGINE_TOKEN` joins the variables a step never inherits. `CASTER_ENGINE=1` reaches the step, so its shell is an agent's. `[engine] claude_auth` (`"subscription"`, the default, or `"inherit"`) and `[engine] cargo_jobs` (default 2) are config keys, read into `StepSpec.inherit_auth` and `StepSpec.cargo_jobs` (§4.2).
  - **Claude sessions are read once a minute.** Each tick computes the status, which lists Claude's sessions through `claude agents --json`, a process. Every context the engine builds reads them through `caster_engine::sessions::CachedSessions`, which spawns that read at most once per 60 s and keeps a failed read as long. A read never blocks a tick for more than its own timeout (20 s). The verdict still reads live quotas, through their own cache (`[quota] refresh_secs`).
  - **A slice with a step under way gets no second one, of any kind** (§6). E1b's check looked only at the same kind, so a build whose report went back to its session, after it had committed, could get a review of its half-done lane meanwhile.
  - **Tests** run `fake-exec` as `claude`. Its new queue mode (`FAKE_EXEC_QUEUE`) plays a different scripted run on each spawn, with per-run settings, `{head}` and a commit message.

### 3.4 Jobs: programs outside the tick

*As built in SP11.a (docs/design/specialists.md §7.3).* The tick runs a mechanical step to its end, so a program that runs for minutes (a lane's first import or build, a proof run) runs as a **job** instead: a worker process the engine starts and polls. SP11.a builds the mechanism; SP11.b puts it in the tick (below) with `[lane] setup` as its first job, and SP13.b adds the proof step.

- **The trait.** `caster_engine::jobs::Jobs` sits beside `Agents`, with `start`, `poll`, `cancel` and `alive`. `ProcessJobs` runs the engine's own binary as the worker. `ScriptedJobs`, behind the `fake-agents` feature like the scripted agents, plays per kind and slice how many polls a job runs and how it ends: done, failed, lost or never.
- **The job's directory.** `@ops/engine/jobs/<step>/` holds:
  - `job.json` (`{v, step, items, keep_going}`): each item has a name, a program (an absolute path, or a bare name, which the platform resolves against the item's own `PATH` and its default places; a relative path with a separator is refused, since Windows and Unix resolve it differently), argv, an absolute cwd with no `..`, an environment policy and a timeout of 1 s to 7 days. `job.json` is written create-new, and `create` refuses a directory that already exists, so the engine reads results only from a directory it made.
  - `token.json`: the one-time token.
  - `results/<n>.json`: one result per finished item, `n` from 1.
  - `running.json`: the item the worker runs now (`{n, pid, pid_started}`).
  - `started/<n>`: written create-new before item `n` starts.
  - `logs/<n>.log`: each item's output.
  - `tmp/`.
  - `worker.log`: the worker's own output.
- **The step record.** `StepRecord.job` (`StepJob`) holds the worker's `pid` and `pid_started`, the `dir` (forward slashes), the `digest` (the SHA-256 of `job.json` as written), the item count `items` and the count `done` with a result.
- **Starting.** The engine writes `job.json` and a token `{nonce, digest, created, expires}` that is valid for 2 minutes. It then starts `caster-engine job --dir <dir>` detached (`caster_io::proc::spawn_detached`), in the job's directory, with output to `worker.log`. The worker's environment is the engine's (as `EnvFacts` read it), less every session, step and job token, plus `CASTER_JOB_TOKEN` (the nonce). "Every token" is the four of caster (`CASTER_JOB_TOKEN`, `CASTER_ENGINE_TOKEN`, `CASTER_UP_TOKEN`, `CASTER_STEP_TOKEN`) and any other name that starts with `CASTER_` and holds `TOKEN`.
- **The worker.** `caster-engine job` is the binary's own command, not an op of the registry.
  - **The token.** It first consumes the token: the file is deleted whatever the verdict, and only the process whose delete removed it may use it. The nonce must match in constant time, within the token's lifetime. Without the token, or with a stale one, the worker refuses with `POLICY_DENIED`, as `caster-engine run` refuses without its start token.
  - **The job.** It then refuses a `job.json` whose SHA-256 is not the token's digest, whose step is not its directory's name, or that does not parse strictly (unknown keys are refused).
  - **A dead worker's item.** It kills the item a dead worker left running, which `running.json` names. The kill happens only when the pid still started at its recorded time; on Unix such an item outlives its worker in its own process group.
  - **The items.** It runs, in order, each item that has no `results/<n>.json`. An item that has a result never runs again.
  - **An interrupted item.** An item an earlier worker started (`started/<n>`) and never finished does not run again either: it gets a failed result whose error says it was interrupted. A setup command may not be idempotent, and the cut's rule is to never run one twice.
  - **Stopping.** Without `keep_going`, a failed or unreadable result, found or written, stops the job there, also when a worker starts again.
- **An item.** It starts in a cleared environment.
  - **Environment.** `clear` (the default) keeps only the named variables of the worker's environment, plus `set`. `overlay` takes the worker's environment less `remove`, plus `set`, as `lane setup` runs its commands today. That means the owner's other variables, `CASTER_ENGINE=1` among them, as a setup command gets them inside the engine today. No policy can pass a token.
  - **Running.** stdin is the null device. stdout and stderr go to `logs/<n>.log`, with no window. On Unix the item leads its own process group.
  - **Timeout.** At its timeout the worker kills the item's tree (`taskkill /T /F` on Windows, the process group on Unix, through `caster_claude::headless::kill_tree` as for agent steps) while the child is not yet reaped, so the pid is still the item's.
  - **The result.** `{n, name, code, timed_out, error?, started_at, ended_at, tail}`. `tail` holds the output's last 20 lines, with control characters dropped, at most 4,000 characters. Secrets are redacted over the whole 16 KiB read and again over the lines kept, so a key whose header is above those lines is still redacted. The result is written whole to `tmp/`, then hard-linked to `results/<n>.json`. A hard link fails when that name exists, so no reader sees half a result and no result is replaced. Where hard links fail for another reason, the worker falls back to a plain create-new write. On that path a reader may see a half-written result: unreadable, which counts as not yet while the worker lives and as a failure once it is gone.
- **Polling** (`jobs::observe`).
  - **The directory and job.json.** The record's directory must be `@ops/engine/jobs/<step>` and a real directory (not a link or a reparse point). Its `job.json` must still have the record's digest.
  - **results/.** Every entry must be a regular file `<n>.json`: `n` written without leading zeros, from 1 to the item count, at most 64 KiB. A result must name its own item's number and name. Anything else ends the job failed.
  - **The engine judges.** A result passes only with code 0, no timeout and no error. Nothing in the file says pass, and a file with a `pass` or `ok` key does not parse.
  - **Order.** The results decide first: a failed item without `keep_going`, or every item done. Otherwise a live worker (pid and start time) is `Running`. Once the worker is gone, the results are read again, because the worker may have published its last result meanwhile. An unreadable result is then a failure, and items left with no result are `Lost`, never a pass.
- **Cancel** kills the worker's tree first, so it starts no other item, and then the item `running.json` names. Each kill happens only when the pid still started at its recorded time. On Unix the item's group is not the worker's.
- **What stays soft** (specialists §7.9).
  - The token, the digest and the start-time checks keep a stray `caster-engine job` from running the engine's job, and make edits to its files evident. They are no boundary against lane code, which runs with the owner's rights and can rewrite any of these files.
  - A process that left its tree (Windows) or its group (Unix) survives a kill. A Windows Job Object would catch it, but it needs `unsafe`, which the workspace forbids, or a new crate (the cut's "Para o dono").
  - An item started in the instant between its spawn and `running.json` is missed by a cancel on Unix.
  - A worker the engine started but did not record yet survives a crash of the engine (SP11.b records the step before `start`, as it does for agents). A start that failed leaves its directory, so the same step ID cannot start a job again: a retry is a new step.

*As built in SP11.b.* Jobs run in the tick.

- **Lane setup is a job.** A launch's worktree step runs `git worktree add` and `lane setup --id <ID>` in the tick with `no_steps` (an input the engine sets, not on the command line), which records the lane, links and copies but runs no command. The `[lane] setup` commands (`caster_flow::lane_setup_commands`, from the main root's trusted config) become the job's items, one per command, each as `lane setup` runs it: `sh -c <command>` in the worktree, the step environment over the engine's (only the variables that differ from the engine's are written in `job.json`), the gate's timeout. An item is named by its command on one line. The job stops at the first command that fails (no `keep_going`), as `lane setup` does. Without setup commands the step ends done in the tick and the build starts at once, as before.
- **Recorded first.** The step's record names its job (`jobs::planned`: the directory, the digest of the `job.json` about to be written, the item count) before `Jobs::start`, so a crash during the start leaves a step whose directory recovery can find. A start that fails fails the step. A crash before the directory was made leaves a step none of whose commands ran: the next start starts its job, the commands read again from the trusted config, since `next` proposes no launch of a slice whose lane is recorded.
- **Step 1 of the tick** polls each running job step beside the agent steps. Its `job.done` follows the results. An end is judged by the engine (§3.4 above): done, the worktree step's result says `lane setup ran <n> steps`; failed, the step fails with `GATE_FAILED: lane setup step <n> of <total> failed (<how>): <command>` and the command's last output lines, as `lane setup` said it, and the launch fails as before.
- **The build starts on a later tick.** `next` proposes no launch for a slice whose lane is recorded, so the plan starts, before the actions of `next`, the build of every slice whose last step is a worktree step that ended done and that is not merged: an agent step held back as a launch is (the `max_agents` slots, the holds, a blocking question, a specialist that starts nothing). The same rule covers an engine that ended between a worktree step and its build. A build that failed to start is a step after the worktree step, so it is not started again.
- **Outside `max_agents`.** A job step is not an agent step and takes no agent slot. Setup jobs are bounded by the launches (`[lane] max_parallel`); `[proof] max_jobs` will cap proof jobs only (SP13.b).
- **A worker that is gone.** A job whose worker is gone with items left (`Lost`) gets a new worker once (`Jobs::restart`: a fresh one-time token for the same `job.json`, `jobs::rearm`), recorded as a resume (`step.started` with `resumed`, `recoveries` 1); the new worker runs only the items with no result and fails one an earlier worker started, so a command never runs twice. A job whose worker never started gets its first without spending that restart. Lost again, the step fails, after `Jobs::cancel` kills the item a dead worker may have left running (only a pid that still started at its recorded time).
- **Soft spots.** A worker whose start time could not be read right after its spawn counts as gone, as an agent's does: a second worker then fails the item the first still runs, as interrupted, and kills it; nothing runs twice. An engine that dies between a restart's spawn and its record leaves the same two workers, with the same outcome. Job directories stay under `@ops/engine/jobs/` after the lane's cleanup.
- **Items see no token.** A setup command gets the engine's environment less every caster token (§3.4 above), where the in-process `lane setup` passed the engine's own; a command that ran `caster` as the engine cannot.
- **Stop.** `engine stop` leaves a running job's worker running (a setup command cut half way could not run again), and the next start re-attaches it.
- **The binary** runs `ProcessJobs::current()`, its own `job` command. `Engine::new` runs no job (`NoJobs`) until `Engine::with_jobs`.

*As built in SP13.b* (docs/design/specialists.md §7.3, §7.4). The proof step is the second job.

- **Ranked by `next`.** `ActionKind::Proof` maps to `StepKind::Proof`. A proof step takes no agent slot, and one runs at a time, since every job shares the two proof trees (`[proof] max_jobs` above 1 waits for trees of each job's own); a proof start does not close the plan. A proof whose subject conflicted makes the slice's next proof a fix step, as a conflicted merge does (`last_conflict`), and failures in a row of the same action leave the slice to the owner as for a merge.
- **Recorded with its pair.** The record carries `proof {lane_head, integration, subject}` before anything runs, and `proof.receipt`, the SHA-256 of the receipt line, once it ends; a receipt counts only with that done record and that digest (`caster_state::proof::Receipts`).
- **Items are proof runs.** A proof job's items carry `run` instead of a program (`jobs::check` refuses the mix), and `job.json` carries `proof` (`proof::ProofJob`: the slice, paths, pair, subject, the `[proof]` section, the item definitions, the seed, the thresholds read, every planned run). The worker runs each item in-process with `caster_flow::proof` and records the instrument's pid in `running.json` while it runs, so `Jobs::cancel` and a restarted worker kill it as they kill a setup command. `keep_going` is set: one run that fails does not stop the others.
- **Judged in the tick.** When the job ends with a result for every run and the fingerprint, `proof_ended` builds the receipt (`proof::receipt`), appends `proof.ran`, then records the step done with the line's digest; a line that cannot be appended fails the step, so its attempts count. Otherwise the step fails and nothing is appended.

## 4. Starting Claude

### 4.1 The command

`caster-claude` stays the only crate that spawns `claude` (architecture §1). It gains `headless::spawn(StepSpec)`:

```
claude -p [--plugin-dir <[claude] plugin_dir>] --setting-sources project,local
       --output-format stream-json --verbose --session-id <uuid> --agent caster:<role> --model <roles.<role>.model>
       --permission-mode dontAsk --allowedTools <the role's tools> --max-turns <roles.<role>.max_turns>
       [--json-schema <file>] --append-system-prompt-file <the step's contract>
```

- The prompt goes on stdin.
- The cwd is the step's cwd.
- `--plugin-dir` comes from the user config's `[claude] plugin_dir` (A3 of `docs/design/acceptance.md`), on the
  start and on every resume (§4.4): a resume without it would run without the plugin's hooks. Empty, the default,
  passes none, and steps run the plugin installed in Claude Code. It is a machine fact: a project's or a lane's
  `caster.toml` with `[claude]` is refused (`CONFIG_SCOPE`), so no lane chooses the plugin every step loads. The
  path is absolute (`~` expanded) and lies outside the project's checkouts (the main checkout, the integration
  worktree, `[engine] worktrees`), where a lane's work lands once merged; a relative one would resolve against
  the step's cwd, a worktree its lane writes. A run whose plugin dir breaks either rule, or is not a directory,
  does not start, a start or a resume alike: that step fails, and the others go on. `xtask real` confirmed live
  that `claude -p --plugin-dir <dir> --agent <plugin>:<name>` runs the plugin's agent with its hooks (§14); the
  acceptance's steps load the plugin this way, with no plugin installed (acceptance §1).
- `--setting-sources project,local` (`caster_claude::headless::SETTING_SOURCES`), on the start and on every resume:
  a step loads the project's `.claude/settings.json` and `.claude/settings.local.json`, never the user's
  `~/.claude/settings.json`. The plugins and hooks the machine's owner set up for their own sessions would run in
  every step, cost tokens, change the agents' behaviour and act inside a lane. caster's plugin still loads from
  `--plugin-dir`, and one `caster setup --plugin local` installed at local scope (its marketplace declared in the
  user settings) still loads in the checkout it was installed in (§14); a lane's worktree never got that one, with
  or without the flag (§14). A project-scope install (`--plugin github`) is enabled in the project's settings,
  which load (not probed live). A caster plugin installed only at user scope no longer loads, and a step's
  `--agent caster:<role>` then ends at once (exit 1, `--agent ... not found`), never as another agent. What else
  the user settings hold goes with them (not probed one by one): an `apiKeyHelper` or an `env` entry (a provider,
  a proxy) set only there no longer reaches a step, and goes in the engine's environment or the project's
  settings instead; the owner's own `permissions` allow and deny rules no longer apply to a step, whose tools are
  its role's `--allowedTools` under `dontAsk`, policed by caster's hooks from its plugin. Managed settings and
  plugins, Claude Code's built-in plugins and the account's claude.ai connectors are not settings sources and
  still load.
- stdout streams to the step's jsonl. The stream parser moves from `caster-exec/src/stream.rs` to `caster-formats`, before E7 removes caster-exec.
- The final `result` message gives the session ID, `subtype`, `is_error`, `num_turns`, `total_cost_usd` (an estimate) and `usage`.

### 4.2 Environment

- The step starts from the engine's environment (`StepSpec::from_env` with the engine's `EnvFacts`), and the child gets exactly the result (`env_clear`, then the variables).
- It always loses `CASTER_UP_TOKEN`, `CASTER_ENGINE_TOKEN` and `CASTER_SANDBOX`, and an inherited `CASTER_STEP_TOKEN` or `CLAUDE_CODE_RESUME_INTERRUPTED_TURN`.
- It loses `ANTHROPIC_API_KEY` and `ANTHROPIC_AUTH_TOKEN`, unless `[engine] claude_auth = "inherit"`. The default, `"subscription"`, bills the owner's plan: the unmodified binary on the owner's own machine for the owner's own projects, which is ordinary use under Claude Code's legal page. A caster given to others would need an API key.
- It gains:
  - `CASTER_ROLE=<role>` and `CASTER_ENGINE_STEP=<step>`;
  - `CASTER_STEP_TOKEN=<nonce>` (§5): a fresh one-time token for every run, a start or a resume;
  - `CARGO_BUILD_JOBS=<engine.cargo_jobs>`, default 2: the owner's machine is shared with his games;
  - for a resume after a cut turn, `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1` (§4.4).

### 4.3 Limits

- `roles.<role>.max_turns` and `roles.<role>.timeout_min` are new `RoleModel` fields, with defaults per role. Lane: 200 turns, 120 min. Reviewer: 60 turns, 30 min.
- A step past its timeout is killed (process tree) and fails. The timeout counts the step's run time across its runs (`ran_ms`, §3.3), not the time while no engine ran.

### 4.4 Stalls and cuts

- **A stall** is no stream line for `lane.stall_min`. The engine kills the process tree and resumes once: `claude -p --resume <session>` with the continue line on stdin and `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1`. A second stall fails the step and flags the slice.
  - `headless::spawn` takes a `StepControl`: every stdout line stamps `last_line_ms`, and `cancel` kills the process tree and ends the step as `Cancelled` (a timeout ends it as `TimedOut`).
  - A resume (`StepSpec::resumed`) runs `claude -p [--plugin-dir <dir>] --setting-sources project,local --resume <session> --output-format stream-json --verbose --permission-mode dontAsk --allowedTools <tools> --max-turns <n>`, sends its message on stdin (a Windows `.cmd` shim breaks a multi-line argument), and appends to the step's JSONL.
- **A usage limit.** A result or stream text "hit your … limit", or an API error status 429, sets the engine's state to `limited` until the reset that the quota reader gives (`caster-claude/src/quota.rs`). No agent step starts while it is limited, and the cut step resumes after the reset.
  - The `-p` form of a limit hit is not documented. E6 confirms it live.
- **As built in E3.**
  - **Detection is conservative** (`caster_engine::claude`). A run that did not succeed (`is_error`, a `subtype` other than `success`, or a failed exit) is cut only when it is an error (`is_error`) whose result text, or its error when it ended without a result, starts with a limit message (`limit_start`, `LIMIT_PREFIXES`, trimmed and case-insensitive, typographic apostrophes read as plain): `claude ai usage limit reached`, `usage limit reached`, `you've hit your limit`, `you've hit your 5-hour limit`, `you've hit your weekly limit`, `5-hour limit reached`, `weekly limit reached`, `api error: 429`. They are the forms Claude Code prints interactively (`Claude AI usage limit reached|<reset>`, `You've hit your limit · resets 3pm`, `5-hour limit reached`, `Weekly limit reached`) and the API's 429. Failing that, one of the last three lines of its stream after the last resume mark or `init` must be a `result` line with `is_error` set whose text starts with one. A phrase quoted inside other text, model text, an API-error system line, an assistant error line and a tool's output never count. A hit an error result reported (the run's own `is_error` result, or such a line of its stream) is marked so (`AgentLimit::from_error`); one read from the error of a run that ended without a result is not. A run that succeeded is never cut, until E6 confirms the form a limit takes there (§14): its final message is the model's to write, and a build, fix or lane step has no schema that keeps a model from ending with a limit's text.
  - **The reset** (`caster_engine::limit_reset`), among resets that lie ahead and at most 8 days out, and what backs the hit (`LimitBacking`); only a full Claude quota window (at least 99% used) backs one: the reset the text names (`… limit reached|<unix seconds>`, milliseconds read too) when a full window resets within 15 minutes of it (`Said`); else, for a hit an error result reported only, the latest reset of a full window (`Window`), so a window full for another reason never turns another text into a hold until the week's reset; else, unbacked, the one the text names, or `EngineOptions.limit_wait` (`LIMIT_WAIT`, 30 min), capped at 6 hours from now, since a text alone is no proof of a far reset. The quota reader is read when the context may (`network` and `read_claude_data`). The hold is the later of the one already set and the hit's reset (`limit_until`), and an unbacked reset never extends it past 6 hours from now. A later cut never shortens a hold already set.
  - **The cut step** is `limited` (`StepState::Limited`, new): it keeps its session, has no process, and counts the cut in `limit_cuts` (new), not in `stalls` or `refused`. It keeps its slice busy (§6). Its result says "cut by a usage limit (<what the run said>); it resumes after <time> UTC". A step resumes after at most five cuts (`LIMIT_MAX_CUTS`): its sixth fails it, "cut by a usage limit again (<what the run said>), after 5 cuts, the most a step resumes after; …", the hold set all the same.
  - **The engine's hold.** `Engine.limited_until` is written to `state.json` (`limited_until`, new) and restored from it when an engine starts before the reset. While it holds, the state word is `limited`, the reason "a usage limit holds the agent steps until <time> UTC", no agent step starts or resumes (waiting steps included), and mechanical steps go on. `engine status` shows `limited_until` while the live engine is limited, and its text adds "Limited until <time>". While it holds, a budget or owner hold keeps its word (`held`), and the limit's reason joins the hold's ("<the hold's reason>; a usage limit holds the agent steps until <time> UTC"), never replacing it.
  - **Repeated hits.** `state.json` counts every hit the text's corroborated reset does not back (not `Said`; a `Window` hit counts too) since the last agent step that ended done (`EngineState.limit_hits`, new): an agent step that ends done shows the quota works and sets the count back to zero, so limits spread over days never add up. At the fifth (`LIMIT_MAX_HITS`), the engine stays `limited` with no reset (`EngineState.limit_stuck`, new), its reason "repeated usage-limit hits; start the engine again to clear": no agent step starts or resumes however long it waits, and mechanical steps go on; a step that ends done meanwhile does not lift it.
  - **The owner clears a limit** with `caster engine start`, an owner act: on an engine whose `state.json` says limited, the start lifts `limited_until`, zeroes `limit_hits` and clears `limit_stuck` (`caster_state::engine::clear_limit`, under the ops lock; a `limited` word becomes `stopped`) before its engine starts, so the new engine's loop does not hold until the old reset, and its first tick resumes the cut steps. No other op clears it.
  - **The resume.** Each tick after the reset, before it plans, the engine resumes its limited steps within `max_agents` (`Agents::resume_cut`): `--resume <session>` with "Continue where you stopped." and `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1`, a fresh step token, the stream marked, so the limit's result line is never applied. It counts no stall, refusal or recovery. A resume that cannot start fails the step.
  - No ledger line records a cut: the step record and `state.json` carry it. `fake-exec` plays a limit as a result with `is_error` and `Claude AI usage limit reached|<epoch>`.

## 5. Roles for headless sessions

A `claude -p` session is not a subagent of a session, so role resolution would read it as interactive: policy fails open and nothing confines it to its worktree (`crates/caster-hooks/src/role.rs:31`). The engine registers each session it starts:

- **Before every run**, a start or a resume, the engine writes a fresh one-time step token: `@ops/engine/tokens/<nonce>.json` with `{step, role, slice, worktree, session_id | resume_of, created, expires}`. A start's token names the session UUID the engine picked (`session_id`); a resume's names the session it resumes (`resume_of`).
- **A token lives only until its run's SessionStart is past.** The engine removes it as soon as the registration appears in `sessions.json`, or the run's first stream line comes: the SessionStart hook runs before that line, so a token still there then was not consumed, and the session stays confined by the fail-closed rule below. It also removes it when the run ends.
- **No agent reads the tokens, or runs caster's hooks by hand.** `@ops/engine/tokens/` is a credential path to every role but the owner's interactive session (R-PATH-01, `caster_hooks` spec): reads, searches, listings and shell reads of it are denied. `caster hook …` is denied from Bash to the same roles (R-CLAUDE-01, `caster_hooks::HOOK_COMMAND`), so an agent cannot forge a SessionStart with a token it saw.
- **The SessionStart hook** consumes `CASTER_STEP_TOKEN` under the ops lock, as it consumes `CASTER_UP_TOKEN` today: single use, valid 10 minutes, constant-time compare. It then records `session_id → {role, step, slice, worktree}` in `sessions.json` and a `session.role` ledger line via `step_token`.
  - The token registers only an agent role, only for the step in the session's `CASTER_ENGINE_STEP`, and only when `created` is not ahead of the clock and `expires` is at most 10 minutes ahead (60 s of skew each). The named token is deleted whatever the verdict; expired or invalid tokens are deleted on the way.
  - A start's token registers only the session it names: another session presenting it registers nothing and spends it. A token naming neither kind, or both, registers nothing.
  - **A resume's token is no bearer token.** It registers only at a SessionStart whose `source` is `resume`, only when `sessions.json` holds `resume_of` as registered by a step token for the same step, role, slice and worktree, and only that session or, when the CLI forks a new ID at the resume, a session no registration holds and first seen no earlier than the token's creation (less 60 s of skew). An older session, such as the owner's plain interactive one, is never taken over. A forged resume for another step, role or slice, of a session no step token registered (the orchestrator's, say), or at another `source`, registers nothing and spends the token.
  - **A step registration never overwrites another.** `SessionsFile::register_step` refuses, and registers nothing, when the session is registered another way (an up token, an owner-typed `/caster:orchestrate`, a demoted orchestrator) or for another step, role or slice; the hook logs the refusal. This holds for a start's token as for a resume's, so no token demotes the orchestrator or the owner's session.
  - A session that presents `CASTER_STEP_TOKEN` never falls back to `CASTER_UP_TOKEN`: a spent or wrong step token leaves it unregistered. A session with `CASTER_ENGINE_STEP` never registers as the orchestrator at all, through an up token at its start or a `/caster:orchestrate <nonce>` prompt.
  - `sessions.json` never prunes a session registered in the last 24 hours, however many sessions start meanwhile: a running step keeps its role, and each run registers its session again.
- **Role resolution gains one rule, before the registered roles and "interactive":** a session whose environment has `CASTER_ENGINE_STEP` has the role its step token registered for that step, and otherwise the confined role `digest`, which reads through the reviewers' allowlist and writes nothing (`caster_hooks::CONFINED`). It never resolves to interactive, so forging the variable can only lower rights. `CASTER_ROLE` alone grants nothing, because an environment variable is forgeable.
- **The failure paths fail closed too.** `caster hook` captures its environment once, at its start (`EnvFacts::detect`), builds its context from it, and every path that answers without resolving the role reads `CASTER_ENGINE_STEP` from it: a context that cannot be built, stdin that is not a JSON object, a panic in the handler, a failure policy that panics in turn (`caster::hook` `fallback`), and a session outside any known project (`caster_hooks::handle`). On each, an engine step's PreToolUse is denied, as a subagent's is, and the other events answer with a `systemMessage` at most, granting nothing.
- **The registered roles are confined like subagent roles.**
  - A lane or fixer writes only inside its worktree.
  - A reviewer, planner, decider or brief-writer writes nothing.
  - R-CLAUDE-01 forbids every role to run `claude`.
  - No role makes an owner act: its Bash children carry `CLAUDECODE=1`.
  - No role records a review, decides a finding, adds a slice to the plan, records a lane report or writes or commits a brief (E3). The ops that do (`review record`, `review decide`, `slice new`, `lane report`, `brief new`, `brief commit`) and `record_fix` refuse an agent's environment, through the CLI and MCP alike (`caster_op::refuse_agent_writer`, `POLICY_DENIED`): an engine step's variable (`CASTER_ENGINE_STEP` or `CASTER_STEP_TOKEN`, any value), a sandbox or executor marker, or a role other than the orchestrator's in `CASTER_ROLE`. The engine (`CASTER_ENGINE`, which carries none of them) applies its steps' outputs in its own process, and the orchestrator's Claude Code session (`CLAUDECODE`, `CASTER_AGENT_SHELL`) keeps the 0.1 flow's `review record`, `review decide` and MCP `decide`. Since a shell can unset a variable, the hooks deny `caster review record` and `caster review decide` to a lane, a fixer, a brief writer and every other subagent (R-LANE-02), wrappers such as `env -u` unwrapped; the reviewer, planner, decider and digest are kept to read-only ops by R-REV-01's allowlist. The SubagentStop hook of an engine step's session records no lane report and no review of its subagents.
  - No engine step stages, finishes or aborts a merge (E3): the engine runs its merges itself, in its own process. `merge stage`, `merge finish` and `merge abort` refuse an engine step's variable (`CASTER_ENGINE_STEP` or `CASTER_STEP_TOKEN`, any value; `caster_op::refuse_engine_step`, `POLICY_DENIED`), and only those, so the 0.1 flow's merger subagent keeps them; `engine start` drops both from the engine's environment. The hooks deny `caster merge stage`, `finish` and `abort` to a lane, a fixer, a brief writer, a reviewer (the planner and the decider act as one) and the digest (R-LANE-02), wrappers unwrapped; the merger and the orchestrator keep them.
- **The engine is not an agent.**
  - It starts only through an owner act.
  - It runs with `CASTER_ENGINE=1`, and every owner-act op refuses under that marker.
  - It never answers, holds, signs off or allows a protected path.

## 6. Scheduling and budget

- **Order.** The ranking of `next`, unchanged: push, merge, decide, review, resume, checks, launches, briefs, questions. The plan step comes before briefs when the plan has no slice. Briefs rank among themselves by how long they have waited: since the slice's plan commit or its last dependency's merge commit, whichever is later, oldest first, then by ID (`caster_state::next`, `ready_since`; unknown times first). Ranked by ID alone, briefs got only the agent slots left over, so a track that sorts late waited behind every other track's briefs for as long as those kept coming (acceptance pass 9: SUM0-S1, ready from the first hire, never started in stage 3).
- **Concurrency.**
  - `[engine] max_agents` (default 2) counts running `claude` steps.
  - `lane.max_parallel` still caps lanes.
  - Mechanical steps run one at a time, under the ops lock where their op takes it.
- **The budget verdict.**
  - `go`: as ranked.
  - `slow`: no new step on an opus role; sonnet and haiku steps go on.
  - `hold`: no new agent step.
  - Running steps finish their turn in every case.
- **Hold and go.**
  - An owner hold stops new steps.
  - `go` resumes.
  - Stop (owner act) kills the running agents and leaves their steps resumable.
- **As built in E1b** (`caster_engine::plan`, a pure function of the tick's view and the step records):
  - an owner hold starts nothing, mechanical steps included;
  - the verdict `hold` still lets mechanical steps start;
  - `slow` skips a step whose role's model names opus;
  - `lane.max_parallel` stays with `next`, which offers no launch beyond it;
  - a slice with a running step gets no second one;
  - a mechanical step, or a launch (its worktree, then the build), is the last start of its tick;
  - an action (one kind, slice and `why`) whose attempts failed twice in a row (`EngineOptions::max_attempts`) is left to the owner. A done or cancelled attempt resets the count, so an action that comes back after it succeeded, such as a push of the same number of commits, runs again. A launch's worktree that worked belongs to the attempt of its build. The tick's reason, shown by `engine status`, says "left to the owner: <kind> <slice>: failed twice (<last error>)". Only the failures of steps that started at this engine run's start or later count, so starting the engine again retries an action left to the owner. The budget is per run: only the owner starts the engine, and nothing restarts it on its own;
  - an owner hold or a budget hold keeps its reason when the caster runs no agent steps.
- **As built in E3:**
  - a merge action whose slice is in `to_fix`, or whose last merge step failed with `MERGE_CONFLICT` and has no fix step done since, starts a fix step instead, serving the same action (its `why`); without agents it starts nothing;
  - the merge's own failures in a row are counted first, fix steps between them or not, so a merge that conflicts again after a fix is left to the owner after its second failure, with no third fix;
  - a merge refused for what the slice's own lane can fix with a new commit (`caster_merge::merge::lane_can_fix`: `RATCHET` unless only the owner's loosening lifts every weakening it names, `CHARTER_SCOPE`, `EXAM_INVALID` for an exam the slice changes but not one at the integration head, `FOREIGN_HANDOFF`) starts a fix step instead of the merge, as a conflict does, and is no failed try of the merge (`tries` reads it as it reads `owner_wait`): the refusal, as the merge step recorded it, is the fix's first FIX item (`AgentTask.finding`). The refusal stands: the merge checks the fix's head again, and the same refusal (its code) after a done fix step in the run leaves the merge to the owner at once, "left to the owner: merge <slice>: refused again after the lane's fix (<error>)", whatever `max_attempts` is (`sent_back`, `Sent::again`): one round per code and run. The fix widens nothing `record_fix` admits: a fix that changes a file no FIX item of the review names (the exam a `RATCHET` names, say) is `Beyond`, and `next` asks for a re-review before the merge (acceptance pass 13: SUM0-S3, refused `RATCHET` twice, ended the run);
  - a merge refused `PROTECTED_PATH_TOUCHED` at the slice's lane head is not ranked again while `owner state` lists that refusal (`caster_state::next`, `awaiting_allow`): `next` shows an owner card instead, so the merge is not refused again and runs after the owner's Allow (the kill table first, for an instrument change). Before, the engine tried it again at once and, refused twice before any owner could answer, left it to the owner for the rest of its run (acceptance pass 8, HQ0-S2);
  - a merge refused for what only an owner act lifts (`PROTECTED_PATH_TOUCHED`, the Allow; `REBASELINE_PENDING`, the accept), which `next` holds the merge for, is no failed try of it and starts its count again, so the merge has its full tries after the act (`tries`, `owner_wait`). Before, the expected protected refusal used up one of the two, and one more refusal after the Allow left the merge to the owner (acceptance pass 9, AUD0-S3: `RATCHET` once). The same refusal right after it counts, so a merge `next` ranks while the refusal stands (not recorded, or recorded without its commit) is still left to the owner;
  - when no mechanical step or launch ended the plan, a `slices` step starts while `@ops/engine/plan.json` waits (`TickView.plan_pending`), else a plan step while the plan has no slice; one of each at a time, each left to the owner after two failures in a row;
  - while a usage limit holds (`TickView.limited_until`, which the engine sets), no agent step starts, the plan step included, and the state word is `limited` unless a hold applies, whose word and reason stay with the limit's reason joined; a `limited` step keeps its slice busy.

## 7. Owner questions

- **How an agent asks.** It asks through MCP `ask_add` with a default and `blocks`. The question records the asking step (new field `step`).
- **A step that can go on with the default** does so, as today.
- **A step that cannot** ends its turn with the line `Status: waiting on Q<n>[, Q<m>]`. The step becomes `waiting_owner`, the slices it blocks do not launch, and everything else keeps running.
- **When every question of a waiting step is answered,** the engine resumes it with one message: `claude -p --resume <session> "The owner answered: Q3: … Q4: …"`. Nobody pastes anything.
- **Send answers** (owner act `release`, a button on Needs you) resumes the waiting steps now. An unanswered question takes its default, and the message says so.
- **Answer only records.** "Answer and tell", the nudge and the clipboard hand-off are removed (`crates/caster-app/src/acts.rs:90`).
- **As built in E2.**
  - **Who may ask.** MCP `ask_add` is open to the owner's and the orchestrator's sessions and to the six engine roles: lane, reviewer, brief-writer, fixer, planner and decider (`caster_state::ops::ASK_ROLES`). `caster_engine::claude::role_tools` adds `mcp__plugin_caster_team__ask_add` to every engine role's allowlist, and since E6a every engine role's plugin agent lists it in its `tools:` too, as an `--agent` session gets no tool outside them (§14). The PreToolUse hook passes `ask_add` to an agent role only in an engine step's session (`caster_hooks::pre_tool::STEP_ONLY_TOOLS`): a lane or reviewer subagent of an interactive session still may not ask.
  - **The asking step comes from the registration and the engine's record, never from an argument, a text or a shell.** Only the MCP server attaches a step (`Ctx::mcp`, set by `caster mcp serve`): it reads `CASTER_ENGINE_STEP` from its environment, which Claude Code gave it from the session's and the session's agent cannot change. The step must be one a step token registered in `sessions.json` for an agent role, and the engine's record of it must be `running` with that role as `agent.role` (`caster_state::owner::asking_step`). Otherwise the question is recorded with no step, so it holds no step back. `caster ask add` from a shell never records a step, whatever its environment names, and the PreToolUse hook denies `caster mcp serve` to agents with the session commands of R-CLAUDE-01 (`caster_hooks::MCP_COMMAND`), so an agent cannot start a server of its own. The tool has no `step` argument, and an unknown argument is refused. The question gets `step` (`caster.questions/1`), written as `**Step:** <step>` in the questions file (the marker is not localized), and `ask.added` gets `step`, with the registered role as its source.
  - **No text sets a field.** `ask.add` makes every text of the question inert first (title, question, context, options, default, group, blocks; `caster_formats::questions::neutral`): a backslash goes before the colon of every field or answer marker the parser knows (`**Step\:**`), which Markdown shows unchanged. The fields caster writes after the texts win over any earlier one (`**Step:**` and `**Blocks:**` are last-wins), so even a questions file an older caster wrote cannot carry a step or blocks in a text.
  - **The waiting line is parsed strictly** (`caster_engine::claude::waiting_on`): the last non-empty line of the final message must be exactly `Status: waiting on Q<n>` or `Status: waiting on Q<n>, Q<m>`, with positive numbers and no leading zeros. Every number must be a question that this step asked (its `step` is the step's ID) and that is still open: a step never waits on an answer it already has, so its waiting line cannot make the engine resume it again and again. Anything else is a normal end: a build's final message goes to `lane report`, a review's or brief's output to its op.
  - **Three waits at most.** The record counts the turns a step ended waiting (`wait_rounds`, `caster_engine::MAX_WAIT_ROUNDS` = 3). A fourth fails the step: "the step ended a turn waiting on the owner (Q2) for the fourth time; a step waits at most 3 times, so it fails"; the plan then retries the action as for any failed step.
  - **A waiting end read back after a crash still waits.** A run whose end this engine did not see (a step an earlier engine started, rebuilt from its record, whose final result is read from its stream) counts its waiting line even for questions answered since it ended: it did end waiting, and those answers resume it at once. So a waiting turn is never applied as an output, wherever the engine stopped between the run's end and the `waiting_owner` record.
  - **A waiting step** keeps its session and leaves the agents: its state is `waiting_owner`, `questions` lists `Q1`, `waiting_since` is set, the pid is cleared, and the ledger gets `step.waiting {step, step_kind, slice, questions}` with the question numbers only. It does not count toward `max_agents`. The plan holds back the launch of every slice an open question of a waiting step `blocks` ("an open question of a waiting step blocks the launch of …"), and the tick's reason starts with "waiting on the owner: <step> (Q1)". The engine's state is `waiting` when it starts nothing and runs nothing.
  - **The resume.** Each tick, before it plans, the engine resumes a waiting step when every question it waits on is answered, or when an `owner.act {act: release}` is recorded at or after its `waiting_since`. It resumes through the resume path of §3.3 (`Agents::resume_with`: `--resume <session>`, a fresh step token naming `resume_of`, the stream marked), with one stdin message: "The owner answered:", a line per question (`Q3: <answer>`, `Q4: not answered; take its default: <default>.`, or `Q5: not answered, and it has no default: choose yourself, and name your choice in your final output.`), then "Go on from where you stopped." (`caster_engine::reply_to`). A resume counts toward `max_agents` and waits under an owner hold or a budget hold. The step is running again and `step.started` gains `answers` (the numbers) and `released`; a resume that cannot start fails the step ("the resume with the owner's answers failed: …", for example "the step's working directory <dir> is gone" or "the step has no session to resume"). A waiting step has no process, so a restart neither recovers nor cancels it: it stays `waiting_owner` and resumes once answered.
  - **Answer texts stay out of the engine's lines.** The answer is in the questions file and in the owner's `owner.act` line, as before; `step.waiting` and `step.started` carry question numbers only.
  - **`ask release`** (`caster ask release`, contract `caster.ask.release/1`) is an owner act (`Effect::Owner`): it is refused under `CASTER_ENGINE`, in an agent's shell and without a terminal, its command line joins the owner commands the PreToolUse hook denies to agents (`caster_hooks::OWNER_COMMANDS`, R-OWN-01), it has no MCP tool, records `owner.act {act: release}` and lists the steps waiting when it ran. A step that starts waiting after a release waits for its answers or the next release.
  - **`next`** ranks the open questions a waiting step waits on first among the questions, and says "the <kind> <slice> step <step> waits on it". **`engine status`** lists the waiting steps (`waiting`: step, kind, slice, questions, since), and its text says "Waiting on the owner: <step> (<kind> <slice>) on Q1, Q2".
  - **The contracts** (`templates/engine/{build,review,brief}.md.j2`) tell the agent to ask with `ask_add` (title, question, options, `default`, `blocks`) and go on with the default, and, only when it cannot go on, to end its turn with the waiting line, naming only questions it asked, and to finish the work once the owner's answers come.
  - **The app's acts only record.** "Answer and tell", the `[app]` nudge, the clipboard hand-off, `session_send` and `SendResult` are gone from the app's Rust side; every act's confirm has one button and Cancel (`confirm::Choice::Act`), and `ActOutcome` has no `told`. "Open in terminal" still opens the orchestrator's console on a click. The React front end follows the regenerated types (no `told`).

## 8. Recovery

- **The engine starts and finds running steps.**
  - The pid is alive and its start time matches: the engine follows its jsonl again.
  - The pid is gone: the engine resumes once with `--resume <session>`, then fails the step.
- **After a reboot** the owner starts the engine again. The app offers "Resume engine" when `state.json` says it was running. Worktrees and lanes survive.
- **`caster recover`** reads engine steps as it reads lanes today.
- **As built in E1b.**
  - "Alive" means that the pid runs and its start time matches the record within 2 s. Without a recorded start time, a running pid counts as alive. (Since E1c it never does: a pid without its start time may be another process's, §3.3.)
  - A step a stop cancelled (`resumable`) is resumed on the next start without counting as a recovery.
  - A step whose process was lost is resumed once (`recoveries` 1). If it is lost again, the step fails.
  - An agent step found running with no agent was written but never handed to its agent. It starts again, as the same step and attempt and without counting a recovery. A build or a review needs its lane's worktree to start again (never the main checkout); without it, or without agents, the step fails. The same rule applies when one starts: only a brief (and, from E3, a plan) runs in the main checkout, and a build, review, decide or fix without its worktree fails with "no worktree for lane <ID>".
  - A stop records `engine.stopped` even when `state.json` cannot be written.
  - A mechanical step found running fails ("the engine stopped during this mechanical step"). Its op either completed or rolled back, and the next tick's `next` derives what is left.
  - *SP11.b.* A job step found running (§3.4) is followed again when its worker is alive (pid and start time). Otherwise its results are read: an end is recorded, and items left with no result get a new worker once, which runs only those. A launch's setup job whose directory was never made (the engine ended before its start) starts now, none of its commands having run; any other such job fails.
  - The acceptance test starts the engine through the registry with the owner's capabilities, since the built binary refuses the owner act without a terminal (which it asserts). It then reads `caster engine status` through the built binary.

## 9. The app

The screens are drawn in design A with React (docs/design/ui.md); this section says what they show.

- **Project.** An Engine panel replaces Start orchestrator. It shows:
  - the engine's state: stopped, running, held, waiting for you, or limited until HH:MM;
  - Start and Stop: owner acts, each behind a native confirm;
  - the running steps: kind, slice, role, model, elapsed time, cost so far, and the last line;
  - the next actions.
- **Agents** replaces Session.
  - It lists the steps, running first, each with its live stream rendered like today's chat feed. There is no compose box.
  - For a finished or waiting step, "Open in terminal" runs `claude --resume <session>` in a console, so the owner can talk to that agent.
  - *Deferred (2026-11-21):* E4 ships Agents without "Open in terminal" for a step's session, because CAP011 bans `--resume` from the app's sources and E6 must first confirm how a resumed step session behaves outside the engine.
- **Needs you.** Answer records the answer. When a step waits on questions, "Send answers" appears. Hold and go are unchanged.
- **As built in E4.**
  - **Reads.** `engine_status` returns `caster.engine.status/1` as the CLI prints it (`engine.status` joins the app's `READ_OPS`). `step_feed` pages a step's stream (`@ops/engine/steps/<step>.jsonl`) into the session feed's items. Its step argument must be a step `engine_status` lists (at most 96 characters), so no argument names a path. The Engine panel, Agents and Needs you read both every 2.5 s while open; Overview, the sidebar and the top bar read the card's `engine` summary between reads.
  - **The Engine panel** (Overview, `engine-panel`) shows the state with its reason ("Limited until HH:MM" when limited), the running steps (kind, slice, role, model, elapsed time, cost so far from the step's `usd_estimate`, last stream line) and Next up below it. A step's elapsed time runs to its end, or to the engine's last tick while it runs. The panel offers one act: Stop… while the engine is live, Resume engine… when `engine status` reads interrupted, else Start….
  - **The acts** `act_engine_start`, `act_engine_stop` and `act_release` run through `acts::run` like every owner act: the owner check, refusals before the dialog (a live engine refuses Start with `RUN_ACTIVE`; Stop needs a live engine and Send answers a waiting step, else `USAGE`), the native confirm, then `engine.start`, `engine.stop` (default wait) or `ask.release` from `ACT_OPS`. The start confirm reads "Resume the engine" when interrupted. Cancel writes nothing.
  - **Agents** (Ctrl+3, `screen-agents`) lists the steps running first, then waiting, queued and the rest. Running and waiting steps open their stream; a mechanical step says it has no agent and no stream.
  - **The hook.** `caster engine start` and `caster engine stop` join `OWNER_COMMANDS`, so R-OWN-01 denies them to every agent role.
  - **Crash reports.** A screen's error boundary sends its error to `frontend_error`, which redacts secrets, caps each text and writes the report to `app.log`, where Diagnostics shows it.

## 10. Adoption

These are the hexbore findings of 2026-11-20.

- **The Adopt step asks for the gate's verify command.**
  - A preset fills it in.
  - The generic preset offers a bootstrap command that passes until the project's build exists, and the owner can edit it.
  - `init` writes it.
- **A new last setup step, "Commit the adoption":** one commit of the adoption's files on the integration branch, through the gate, after a native confirm. The engine refuses to start on a branch with no commits.
- **An optional step, "Private origin":** add a remote and attest that it is private. Until there is one, there is no push.
- **As built in E5a.**
  - **The gate command.**
    - `caster init --verify <CMD>` writes `gate.verify`, and `InitOutput` carries `verify` and `bootstrap`.
    - A preset's command is used as it is. When the preset has none (generic), init writes `init::BOOTSTRAP_VERIFY`, an `echo` that passes until the owner sets the project's own command.
    - The presets stay as they are, so a `caster.toml` without `gate.verify` still fails validation.
    - On an existing `caster.toml`, a `--verify` equal to its `gate.verify` changes nothing. Any other value is `USAGE`: change it in the file.
  - **`caster adopt commit`** (`caster.adopt.commit/1`, an agent writer's refusal first, no ledger event):
    - HEAD must be `git.integration_branch`, and an unborn branch counts.
    - It stages the files of init's newest record that git shows as new or changed. The hooks are staged with `--chmod=+x`.
    - Any other staged path is `DIRTY_TREE`. Nothing to commit is ok, with `committed: false`.
    - It commits "Adopt caster (<preset> preset)" through `Git::commit` with the project's hooks path, so the pre-commit gate runs and logs its pass. `--plan` lists the paths and the subject.
  - **The app's setup flow:** Git, Adopt, Set up, Check, Commit, Private origin.
    - **Adopt** shows the gate command in a field (`setup-verify`) prefilled from init's plan, with a note when it is the bootstrap. An edit reads the plan again: `adopt_plan` with `verify`, which reaches the CLI as one argv element `--verify=<text>`. Apply… shows the command verbatim in its confirm.
    - **Commit** reads `adopt commit --plan`, then commits after the owner check and a native confirm that shows the gate command that runs. Open project waits until this step is done, or skipped because there was nothing to commit. A project cloned with its `caster.toml` has no init record on the machine (`NOT_FOUND`, remedy `caster init`), so its Commit step is skipped too.
    - **Private origin** is optional (Skip and open project).
      - The owner types the address of the folder's `git.remote`. After the owner check and a confirm, the app runs `git remote add -- <remote> <address>`, then Attest… records `attest-private`.
      - A remote that already exists is shown, never replaced, and only Attest… is offered.
    - The address is a `remote_address` input of at most 300 characters.
      - Its forms are https with no user part (so no token lands in `.git/config`), ssh, or scp-like.
      - It is printable ASCII only, with no password, no `file:` URL or local path, never `::` and no leading `-`.
    - The gate command is a `gate_command` input: one line of at most 1000 characters with no leading `-`. It has no control, zero-width, bidi or byte-order character.
    - Both pass the secret guard, and the app's trace keeps only their length. A confirm shows either text exactly as typed: only the app's own part is made plain.
    - `caster doctor` warns (GIT003) while `gate.verify` is still the bootstrap.

## 11. What goes away in 0.2

- `caster up`, `up-token.json` and the orchestrator registration by token or by `/caster:orchestrate`.
  **As built in E5b:** the op, its contract and schema, the session launcher provider and `claude --bg` launcher are
  gone. SessionStart and UserPromptSubmit consume no up token, and `/caster:orchestrate`, bare or with a nonce,
  registers nothing and is no owner act. Existing orchestrator registrations and old ledger lines still read;
  `caster up` stays in the hooks' owner-command list as a defence against an older binary. Nonce generation moved
  to `caster-adopt/src/nonce.rs` for the engine's start and step tokens. MCP `next` and `status` serve an
  interactive session.
- `plugin/skills/orchestrate`.
- The merger agent.
- **The cockpit** (slice E8): the `caster-cockpit` crate, `caster cockpit`, its docs, fixtures and screenshots. Owner, 2026-11-20: "cockpit morre, seguimos apenas com o caster em desktop".
- **Secondary executors** (slice E7): the `caster-exec` and `caster-guard` crates; the `kimi`, `codex` and `generic` adapters; `caster run` and the `executor` ops; the `[executors]` config, the machine entries and `setup --executor`; the EXE doctor checks; the `launch_executor` and executor `check_run` actions of `next`; the executor brief mode and BR008's executor lint; the Kimi quota reader; the app's Executors panel; R-EXEC rules, methodology chapter 13, `guides/adding-an-executor.md` and the security page's executor sections.
- The app's Start orchestrator, "Answer and tell" and the nudge.
- `next`, `status` and the other read tools become readable from an interactive session, so the owner can still ask Claude Code about the project.
- The methodology's chapters on the orchestrator session describe the engine instead.

## 12. Safety

- **Unchanged:**
  - lanes are confined and reviews are blind;
  - a protected path needs `allow-protected`;
  - a push needs the gate's pass and an attested private origin;
  - owner acts come only from the owner, in the app or a terminal.
- **New:**
  - The engine is a long-running process on the owner's account, started only by an owner act.
  - It records every step.
  - It spawns only `claude`, through `caster-claude`, and (from SP11.a) its own job workers, which run only the programs the engine wrote into `job.json` (§3.4).
  - Agents outside worktrees write nothing (§3.2).
  - Headless sessions are registered and confined (§5).

## 13. Slices

| Slice | What | Depends |
|---|---|---|
| E1a | `caster-claude::headless` (spawn, stream, result, kill, resume); the stream parser moved to `caster-formats`; engine step tokens and the hook rule of §5; `RoleModel` gains `max_turns` and `timeout_min`. Tests with a scripted fake `claude`. | |
| E1b | `caster-engine`: lock, state, step store, tick, recovery; the mechanical steps of §3.1; `caster engine start, stop, run, status`; agent steps behind a trait, with a scripted fake. | E1a |
| E1c | The agent steps brief, build and review through `caster_claude::headless`: step tokens, prompts and contracts, JSON schemas, applying their outputs through ops; stalls and resume. Fake `claude` only. | E1b |
| E2 | Questions: `step` on questions, `waiting_owner`, resume with answers, `release` and Send answers; Answer without tell. | E1c |
| E3 | The plan and decide steps (new `planner` and `decider` agents, JSON schemas); fix steps replace the merger; usage-limit backoff. | E1c |
| U0, U1, U2 | The app in React and design A, with the debug package (docs/design/ui.md §6). | |
| E4 | The app: the Engine panel, Agents, Needs you, Resume engine. | E2, E3, U2 |
| E7a-E7e | Remove the secondary executors (§11), in five steps that each keep the workspace building: the app's Rust side, caster-exec, caster-guard, the contract surface, then templates, plugin and docs. | E1a, U2 |
| E8 | Remove the cockpit (§11). | |
| E5 | Adoption (§10); the orchestrator session's removals of §11; docs, methodology, CHANGELOG; version 0.2.0. | E3, E4, E7e, E8 |
| E6 | Real-path acceptance on a real project from scratch, through the app only, with real `claude -p` (owner go): §4 and §5 facts confirmed live. Started on hexbore (E6a fixed what it found); dropped on 2026-11-26: the 0.3 acceptance (`docs/design/specialists.md` §11) runs all of 0.3, the engine included, end to end on a new project made for the test and confirms §14's facts. | E5 |

## 14. Facts E6 confirms live

E6 was dropped on 2026-11-26; the 0.3 acceptance (`docs/design/specialists.md` §11) confirms these facts instead, and
"E6" elsewhere in this document now means that run.

- The hook input of a `claude -p --agent caster:<role>` session, and whether `agent_type` is present. *Confirmed live (`xtask real`, 2026-12-04, Claude Code 2.1.337):* a plugin agent loaded with `--plugin-dir` runs as `--agent <plugin>:<agent>`, and SessionStart, UserPromptSubmit and Stop carry `agent_type`, the scoped name given to `--agent`, and no `agent_id` (AgentSession).
- A usage-limit hit in `-p`: exit code, `subtype`, text, and whether it names its reset; E3 detects the forms of §4.4 (`caster_engine::claude::LIMIT_PREFIXES`, from an error result only), and cuts no run that succeeded until this confirms the form a limit takes there.
- `--resume` of a finished `-p` session with a new prompt.
- Plugin hooks firing in `-p` inside a worktree.
- `--permission-mode dontAsk` with `--allowedTools` for Bash.
- `--json-schema` and `structured_output` with an `--agent`. *Confirmed live for the schema's form (`claude -p` without `--agent`, 2026-12-05, Claude Code 2.1.337; JsonSchemaDraft):* the CLI compiles the schema before the session starts, with a validator (Ajv's messages) that knows draft-07's meta-schema and not draft 2020-12's. A root `"$schema": "https://json-schema.org/draft/2020-12/schema"`, which every schema of the contract catalog carries, ends the run at once: exit 1, no result message, and `Error: --json-schema is not a valid JSON Schema: no schema with key or ref "https://json-schema.org/draft/2020-12/schema"` (the second real acceptance pass lost every review step to it). A schema with no `$schema`, or with draft-07's, is taken: `$defs` with `#/$defs/` refs and `definitions` with `#/definitions/` refs both work, a ref is resolved and enforced on the `StructuredOutput` call (a value outside its enum comes back as a tool error, `Output does not match required schema: ...`), and `const`, `oneOf`, `anyOf`, `default`, `minimum` and an unknown `format` (`uint32`) pass. So every step's schema goes on the command line without its root `$schema` (`caster_claude::headless`, for a start and every resume); the review's, built from `caster.review/1`, was the only one that had one.
- Whether the `isolation: worktree` of a plugin agent's frontmatter is ignored when the agent runs as `--agent`.
- Whether an `--agent` session's tools are limited to its frontmatter `tools:` as well as `--allowedTools` (E2 lists `ask_add` in both for the lane). *Confirmed live (E6, 2026-11-22):* they are. The planner's step failed because its agent did not list `StructuredOutput`, the tool `--json-schema` adds; since E6a every engine role's agent lists `ask_add`, and those whose steps have a schema (brief-writer, reviewer, planner, decider) list `StructuredOutput`, as their `--allowedTools` do.
- That the plugin's MCP server of a `-p` session inherits the session's environment, `CASTER_ENGINE_STEP` included, which `ask.add` reads for the asking step (E2).
- Whether a `--json-schema` step can end its turn with a plain final message (the waiting line of §7) and no `structured_output`, and how the result reports it. *Seen live (acceptance stage 3, 2026-12-05, Claude Code 2.1.337, `--agent caster:brief-writer`, a specialist's brief asked for its contract nonce):* the model ended a turn with a text and no `StructuredOutput` call; Claude Code answered with a user message, `[structured-output-enforce] You MUST call the StructuredOutput tool to complete this request. Call this tool now.`, the model then called it, and the result line's `result` was the structured output's JSON text, not the model's text. So a step with a schema has no free-text final message: its contract nonce goes in a `contract_nonce` field the engine adds to its schema (specialists §9.2), and a waiting turn without an output may not end such a step on this version (not probed further). In that run the model's text began `no contract nonce`, the fallback the ask allows when the system prompt gives none, so whether the appended contract reached it (fact S4) is still open.
- Which settings a step loads (`--setting-sources`). *Confirmed live (2026-12-09, Claude Code 2.1.341, StepSettingSources):* with `--setting-sources project,local` a `claude -p --agent <plugin>:<agent>` session still logs in (`apiKeySource` none, a success) and no longer loads the user settings' hooks and enabled plugins or the claude.ai-synced plugins (13 plugins and 61 skills fell to 9 and 29, six SessionStart hooks to five), while the project's and the local settings' hooks and env, a `--plugin-dir` plugin, and a plugin installed at local scope from a marketplace `claude plugin marketplace add` declared in the user settings (what `caster setup --plugin local` does) still load and fire. Managed settings and plugins, built-in plugins and the account's claude.ai connectors still load. So every step's start and resume carry `--setting-sources project,local` (`caster_claude::headless`). Seen in the same probes: an `--agent` Claude Code cannot find ends the session at once (exit 1, `--agent '<name>' not found`), never runs another agent; and a plugin installed at local scope in a checkout is not loaded in a git worktree of it, with or without the flag (UnknownAgent, LocalPluginWorktree).
- That the contract appended with `--append-system-prompt-file` reaches an `--agent` step, so a specialist's step can echo its contract nonce (specialists §9.2, fact S4). *Confirmed live (2026-12-05, Claude Code 2.1.337):* probe sessions of a plugin `--agent` returned the appended file's nonce with and without `--json-schema`, and in the acceptance a specialist's brief echoed it in the `contract_nonce` field the engine adds to a structured step's schema (`fixtures/claude-code-facts/SP2.toml`). Before that field, a structured step answered `no contract nonce`: its contract forbade the nonce in a tool call, and its final message is the `StructuredOutput` call.

`cargo xtask real --owner-go` confirmed these live on 2026-12-04 with Claude Code 2.1.337, in print sessions started from a terminal on Windows (`fixtures/claude-code-facts/ACC-A4.toml`):

- V2: a bare name in a plugin agent's `skills:` puts that plugin skill's body into the subagent's context at start; the subagent needs no Skill tool for it.
- V4: `CLAUDE_ENV_FILE` is set in plugin SessionStart hooks of print sessions; whether an export written to it reaches a later Bash call was not probed.
- V5: every hook of a `-p` session sees `CLAUDE_CODE_ENTRYPOINT=sdk-cli`, whether the launching session's value was inherited or removed; SessionStart's `source` is `startup`.
- V11: a plugin subagent's `agent_type` is `<plugin>:<name>`, so caster's are `caster:<name>`; SubagentStart carries no `prompt`, `task_prompt` or `description`.
- F-AT: SubagentStart, SubagentStop and a subagent's own tool events carry `agent_type` and `agent_id`; the main session's tool events carry neither.
- V1 and V12, print-mode halves only: an exec-form hook resolves a bare command on PATH, and the session's environment reaches every hook. MCP servers, a GUI-launched Claude Code and `--bg` were not probed, so both stay unverified with their fallbacks.
