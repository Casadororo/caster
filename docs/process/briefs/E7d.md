# E7d: Remove the secondary executors, step 4: the contract surface
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
The fourth of the five steps of docs/design/engine.md §11. With caster-exec (E7b) and caster-guard (E7c) gone, every
contract type, field, variant, option and code path that configures, routes, runs, observes, lints or recovers a
secondary executor goes, together with every user and every generated file, so the workspace builds before and
after. The fenced lists below are the whole job: do exactly them, plus the fallout the compiler and clippy name (an
import, helper, field or parameter left unused). Line numbers are foundation 5d40842; where an earlier step moved a
line, find it by the item named.

## Decisions
```text
- Old files stay readable. `[executors]` in caster.toml and `[[executors]]` in the user config load with CFG020
  warnings (no new finding). Ledger `executor.run` lines read as `Event::Other`; a line whose `src.role` is
  `executor` is skipped like any line that does not parse (nothing ever wrote that role).
- The record of who built a slice stays: brief meta `executor=` (Brief.executor), plan `executor`
  (PlannedSlice.executor), SliceRow.executor, the merge subject's `{executor}`, the `Caster-Executor` trailer,
  STATUS.md's `(<executor> <sha7>)`, MergedEvent.executor. New work writes `claude`; 0.1 records keep their name.
- EXECUTOR_FAILED stays (caster-claude's headless steps return it). EnvPolicy::Clear stays (the engine uses it).
  EXECUTOR_MARKERS, AGENT_HOSTS and the `~/.codex`, `~/.kimi` secret paths stay (owner checks, credentials).
- A sandbox marker still confines: the hooks resolve it to `CONFINED` (digest); EnvFacts gives the hint
  Role::Digest; capabilities stay none. The public signatures of Capabilities::compute, compute_desktop and
  desktop_refusal do not change.
- ActionKind::CheckRun and ActionDo.background go: executor runs were their only producers.
- R-EXEC-01 leaves rules.toml here, with the leak lint that is its last test, and with every `sandbox:*` enforcer.
- Setup's record and uninstall keep removing the `[[executors]]` entries 0.1's `setup --executor` wrote.
```

## Inputs
- docs/design/engine.md §11 and §13 (the E7a-E7e row).

## Behaviours
- `a_caster_toml_with_executors_loads_with_a_warning`
- `a_user_config_with_executors_loads_with_a_warning`
- `old_ledger_lines_with_an_executor_run_still_parse`
- `a_sandbox_marker_resolves_to_the_confined_role`
- `next_launches_a_lane_for_a_slice_planned_for_a_removed_executor`
- `uninstall_removes_a_recorded_0_1_executor_entry`

## Code map
- crates/caster-contracts/src/exec.rs:42 - `ExecEvent`, the only type that stays
- crates/caster-contracts/src/config.rs:807 - `ProjectExecutor`; :947 `UserExecutor`
- crates/caster-contracts/src/state.rs:249 - `ExecutorSummary`; :273 `LaunchExecutor`
- crates/caster-state/src/next.rs:300 - `routed_executor` and the launch split
- crates/caster-formats/src/brief.rs:300 - BR008
- crates/caster-policy/src/engine.rs:33 - `Rule::Exec01`
- crates/caster-hooks/src/role.rs:37 - the sandbox role
- methodology/rules.toml:72 - R-EXEC-01

## Delete
```text
fixtures/policy/r_exec_01.toml
fixtures/exec/kimi-stream.jsonl            (if still present: only caster-exec's tests read the three)
fixtures/exec/codex-stream.jsonl
fixtures/exec/generic-stream.jsonl
crates/caster-formats/src/leak.rs
crates/caster-formats/tests/snapshots/goldens__golden_leak_scan.snap
crates/caster-core/src/config/snapshots/caster_core__config__tests__explain_executor_enabled.snap
```

## Edit
```text
# caster-contracts
src/exec.rs:1          doc -> "One parsed line of a stream-json output (`caster_formats::stream`)."
src/exec.rs:3,5        delete the TxnPlan/TxnResult and LintFinding imports
src/exec.rs:11-41      delete Handoff, RunSummary
src/exec.rs:58-154     delete RunLock, ExecutorInfo, ExecutorList, ExecutorRuns, ExecutorClone, ExecutorInstall,
                       SmokeResult, ExecutorFetch (ExecEvent :42-57 stays)
src/config.rs:43-44,74 delete ProjectConfig.executors and its default
src/config.rs:237      doc: "no lane or fixer may change"
src/config.rs:688      hold_blocks default -> ["lane", "brief-writer"]
src/config.rs:807-833  delete ProjectExecutor and its Default
src/config.rs:874,890  delete UserConfig.executors and its default
src/config.rs:947-986  delete UserExecutor and its Default
src/economy.rs:2       "the readers in caster-claude" (drop caster-exec)
src/economy.rs:26      doc: "The provider, for example `claude`."
src/error.rs:69,122,171,206,220   delete BriefLeak / BRIEF_LEAK from the enum, ALL, as_str, category, exit_code
src/flow.rs:64         Brief.executor doc: "`claude`; a 0.1 brief may name a removed executor."
src/flow.rs:75         LintFinding doc: drop ", or a leak term"
src/flow.rs:123        delete BriefNewOutput.executor
src/flow.rs:158        PlannedSlice.executor: add doc "`claude`; a 0.1 plan may name a removed executor."
src/input.rs:125-126   delete ExecutorListInput from the unit-input list
src/input.rs:145-147   delete InitInput.executors
src/input.rs:164-167   delete SetupInput.executors
src/input.rs:384-385   delete SliceNewInput.executor
src/input.rs:438-440   delete BriefNewInput.executor
src/input.rs:452-454   delete BriefLintInput.executor
src/input.rs:870-940   delete the executors block (ExecutorRunsInput ... RunInput)
src/ledger.rs:29,48,65 delete Role::Executor from the enum, ALL and as_str
src/ledger.rs:274-275,317   delete Event::ExecutorRun and its kind arm
src/ledger.rs:610      RecoveredEvent.action doc: "`resume`, `relaunch` or `workflow`."
src/ledger.rs:614-626  delete ExecutorRunEvent
src/lib.rs:37-48       delete LEAK_TERMS and its doc
src/rules.rs:25,27     Audience docs: drop the executor clauses ("Every agent: the AGENTS.md block.",
                       "Claude Code agents only: the CLAUDE.md block.")
src/rules.rs:33        ENFORCER_PREFIXES -> ["hook", "cli", "git", "xtask"]
src/state.rs:6         delete the RunSummary import
src/state.rs:76-79     delete Flag::RunDead
src/state.rs:92-94     SliceRow.executor doc "`claude`, or the executor a 0.1 record names"; lane doc "The lane branch, while one exists."
src/state.rs:193       delete RunKind::Executor
src/state.rs:249-257   delete ExecutorSummary
src/state.rs:271,273   delete ActionKind::CheckRun and ActionKind::LaunchExecutor
src/state.rs:280,295-296   ActionDo doc: drop the background clause; delete ActionDo.background
src/state.rs:355       delete StatusCard.executors
src/state.rs:401       delete StatusSnapshot.runs
tests/contracts.rs:74,81,105-106,108-115,228-233,268,345   drop the deleted types from the roundtrip lists
tests/contracts.rs:417 delete the "executors" member of the card example
tests/contracts.rs:421-422  next example -> kind "launch", do {"agent":"caster:lane"}, no background
tests/contracts.rs:767 hold_blocks = ["lane", "brief-writer"]
tests/contracts.rs:784-785  delete "[executors]" and the blank line after it
tests/contracts.rs:896-902,912   delete the [executors.kimi] table and its assert
tests/contracts.rs:943-952,976,978   delete the [[executors]] entry and its two lines
tests/contracts.rs:1150  delete ("BRIEF_LEAK", ...)
tests/contracts.rs:1201-1211  rename roles_and_leak_terms -> roles_round_trip; delete the LEAK_TERMS lines
tests/contracts.rs:1230  delete ("run_dead", Flag::RunDead)
                       new test old_ledger_lines_with_an_executor_run_still_parse: an `executor.run` line parses
                       and its event is Event::Other
tests/inputs.rs:109-114  drop the executor inputs
tests/inputs.rs:128-130  parse only ["--preset", "rust"]; delete the executors assert
tests/rules_toml.rs:14   delete ("R-EXEC-01", Strength::Soft)
tests/rules_toml.rs:49   delete "leak_lint_cases" from MANDATED
tests/rules_toml.rs:207-208  drop "R-EXEC-01" from the audience list; comment: "never reach the AGENTS.md block"
# caster-core
src/config.rs:42       drop ProjectExecutor, UserExecutor from the import
src/config.rs:425-434  delete the executors loop of CFG011
src/config.rs:645-647  delete the doc paragraph on `executors`
src/config.rs:651-667,672-688   delete both `executors` branches of scope_check (keep the else-if chains)
src/config.rs:724-728,735-738   delete is_user_executor_field and is_project_executor_field
src/config.rs:1570     "Path globs no lane or fixer may change; ..."
src/config.rs:1851-1881  delete the executors.* project rows
src/config.rs:1939-1980  delete the executors[] user rows
src/config.rs:2091,2097  delete both executors element defaults
src/config.rs:2129-2130  examples -> `owner_gates[0].name`; "(`schema`)"
src/conventions.rs:21  "naming the merged lane commit"
src/conventions.rs:23  "naming the agent that built the slice (`claude`; a 0.1 merge may name a removed executor)"
src/config/tests.rs:423,426   delete the executors assert and the [[executors]] ConfigScope case (keep the
                       [[executors]] entry at :411: a 0.1 user config still loads)
src/config/tests.rs:531  rename config_scope_executor_shapes_and_project_entries -> config_scope_project_entries;
                       delete :532-545; drop the [[executors]] entry from :562
src/config/tests.rs:578  delete ("explain_executor_enabled", ...)
src/config/tests.rs:592-599  delete the executors explain asserts
src/config/tests.rs:718,724-725  expected CFG020 keys gain "executors" (first, sorted); this is
                       a_caster_toml_with_executors_loads_with_a_warning: split it out under that name
                       new test a_user_config_with_executors_loads_with_a_warning: unknown_keys on a user table
                       with [[executors]] gives one CFG020 warning, key "executors"
# caster-op
src/lib.rs:59,74,89    delete Family::Exec
src/lib.rs:109         Machine doc: "the user config, the plugin."
src/env.rs:37-40       sandbox doc unchanged; role_hint doc: "`digest` in a sandbox, else the role CASTER_ROLE names"
src/env.rs:75-77       in a sandbox role_hint = Some(Role::Digest)
src/env.rs:126         WriteMachine doc: "the user config, the plugin."
src/env.rs:164,188,219,227   drop "or ... executor clone" from the docs and the CapabilityDenied message
src/env.rs:228-239     confinement: only the sandbox; rename the unused params to `_cwd`, `_user`
src/env.rs:269-272     expand_home doc: "An absolute path from a configured one (a project repo):"
src/env.rs:364,380     expect Some(Role::Digest)
src/env.rs:427-448     delete capabilities_under_an_executor_clone_allow_nothing
src/registry.rs:170,174  messages: "is refused in a sandbox"
src/ctx.rs:141         doc: "Every doctor check (caster-doctor's)."  (if E7b left it)
src/providers.rs:36    doc: "The provider, for example `claude`."
src/providers.rs:75    doc: "caster-doctor provides them"  (if E7b left it)
tests/desktop_owner.rs:8   drop UserExecutor from the import
tests/desktop_owner.rs:103-133  rename -> desktop_owner_check_refuses_a_sandbox; delete the clone half (:110-132)
# caster-state
src/lib.rs:25,31       delete the RunEvidence re-export and the RunSummary import
src/lib.rs:57,69       docs: "Lane branches, newest first." / "Each lane branch's own commits"
src/lib.rs:83-84       delete Evidence.runs
src/lib.rs:281-286     delete run_summaries
src/evidence.rs:1-2    doc: drop "executor runs,"
src/evidence.rs:9      delete the exec import
src/evidence.rs:25     "The most lane refs whose own commits are read"
src/evidence.rs:28     delete RunEvidence and its impl (to :61)
src/evidence.rs:129    delete the read_runs call (and `host` if it becomes unused)
src/evidence.rs:167    doc: drop "executor refs"
src/evidence.rs:207-217  comment "Lane branches by `git.lane_branch_globs`."; delete the refs/caster match
src/evidence.rs:328    delete read_runs (to its closing brace)
src/evidence.rs:389,402,407-409  state_key: drop runs from the doc, the list and the read_dir
src/derive.rs:26,30    docs: drop "or executor ref", "executor ref commits,"
src/derive.rs:47-49    delete SliceFacts.run_executor and run_active
src/derive.rs:88-94    delete the executor_ref and e.runs loops
src/derive.rs:110      doc: "then every lane ref's own commits"
src/derive.rs:147      delete the Event::ExecutorRun arm
src/derive.rs:155-160  delete executor_ref
src/derive.rs:472-487  lane loop: comment "Lane branches (newest first: ...)"; no executor_ref match, so
                       (kind, short) from the branch only; :510-512 id = named or lane_id_by_branch
src/derive.rs:531-560  keep only the lane-commit arm's body (no `match exec_id`)
src/derive.rs:595-614  delete the executor runs block
src/derive.rs:798,803  "no running lane or lane commit" / "no accepted report or gated lane commit"
src/derive.rs:861,864  tests: delete the RunEvidence and RunLock imports
src/derive.rs:894-903  delete the exec_ref helper
src/derive.rs:1004-1031  stages_from_artefacts: delete exec_ref, the run, and the G28-E3C review/lane/executor and
                       G29-K2 Building/run asserts; add assert_eq!(get(&s, "D1").row.executor, "kimi")
src/derive.rs:1050-1057,1070-1074  delete the exec_ref call and the lane_head assert
src/derive.rs:1118-1119  delete the executor_ref asserts
src/next.rs:1-8        doc: drop "and stalled or dead executor runs" and "(executor-routed first ...)"
src/next.rs:144        comment: "6. Stalled lanes."
src/next.rs:165-178    delete the e.runs loop
src/next.rs:304-315    delete routed_executor; on_claude_lane -> `s.row.stage == Stage::Building`, doc "building on a lane"
src/next.rs:337-342,345-347,357-371   delete busy_executors, exec_out, taken_exec, the RunDead filter and the
                       routed branch: every candidate takes the lane path
src/next.rs:396-403    `out.extend(claude_out)` only
src/next.rs:452-453    tests: delete the ProjectExecutor and RunLock imports
src/next.rs:750-779    replace with next_budget_slow_notes_it_and_hold_launches_none (G1-S1 only: Go and Slow give
                       [Launch G1-S1], Slow's why has "budget slow", Hold gives none)
src/next.rs:857-876    delete next_dead_run_is_checked
                       new test next_launches_a_lane_for_a_slice_planned_for_a_removed_executor: w.plan("G1-S1",
                       &[], "kimi").brief("G1-S1") ranks [Launch G1-S1] with agent caster:lane
src/snapshot.rs:14     drop ExecutorSummary from the import
src/snapshot.rs:95,135 drop the `usage` argument and parameter of build_card
src/snapshot.rs:101    delete snap.runs
src/snapshot.rs:151-161  r.kind = lane_kind.unwrap_or_default(); started = s.facts.started_at
src/snapshot.rs:209    launch set: ActionKind::Launch only
src/snapshot.rs:242-274  delete the executors block (and `window`)
src/snapshot.rs:394,396  delete the CheckRun and LaunchExecutor arms
src/snapshot.rs:529-546  delete the "Executors:" card line
src/snapshot.rs:603    delete the RunKind::Executor arm
src/recover.rs:1,8     doc: "after a cut or a stale lane"; delete the executor bullet
src/recover.rs:10      delete the RunEvidence import
src/recover.rs:120-171 delete run_action and clone_commits
src/recover.rs:180    `let Ok(p) = ctx.project() else {...}` -> `if ctx.project().is_err() { return out; }`
src/recover.rs:193-194 drop the run_active and RunKind::Executor conditions
src/recover.rs:203-205 delete the dead-run loop
src/ops.rs:720-735     slice new: executor = PRIMARY_EXECUTOR; delete the enabled check
src/ops.rs:932,994     delete Flag::RunDead
src/ops.rs:961,963,1101  delete K::CheckRun and K::LaunchExecutor
src/ops.rs:1051        delete the "Executors:" label
src/ops.rs:1125-1131   the cmd arm prints `cmd` only
tests/stages.rs:220-227  delete flag_run_dead
tests/common/mod.rs:174-180  delete run_lock
tests/snapshots/explain__explain_planned.snap, explain__explain_cut.snap, explain__explain_building_gate_missing.snap
                       regenerate (the derive.rs:798,803 texts)
# caster-formats
src/lib.rs:2           "and the secret lint"
src/lib.rs:13          delete `pub mod leak;`
src/brief.rs:1         doc: drop ", leak lint"
src/brief.rs:10-11     delete the leak import; import only BriefSection
src/brief.rs:18,29-31  BR002 doc "Over `max_words`."; delete BR008
src/brief.rs:42-57     LintCtx: delete `executor` and `forbidden` and their defaults
src/brief.rs:62        DEFAULT_EXECUTOR doc: "The executor a brief names when its meta names none."
src/brief.rs:219-227   BR002: max_words only
src/brief.rs:300-326   delete BR008 and leak_lint
src/brief.rs:624-640   delete numbered_lines
tests/brief.rs:3,26-31 drop ProjectExecutor; delete the executor helper
tests/brief.rs:183-188 delete the executor half of brief_lint_br002_word_limits
tests/brief.rs:250-272 delete brief_lint_br008_executor_leak
tests/brief.rs:337-341 delete brief_leak_lint_is_br008
tests/goldens.rs:3,8   drop ProjectExecutor and leak
tests/goldens.rs:56-66 golden_brief_lint_findings: title "# BAD: A brief"; cfg.max_words = 10 instead of the executor
tests/goldens.rs:206-210  delete golden_leak_scan
tests/lints.rs:1,12    doc "The secret lint (§6.6)."; drop leak from the import
tests/lints.rs:14-75   delete the leak lint section (leak_lint_cases)
tests/snapshots/goldens__golden_brief_lint_findings.snap   regenerate (no BR008; "over max_words 10")
# caster-flow
src/brief.rs:13        delete the ProjectExecutor import
src/brief.rs:110-148   delete primary_terms and lint_executor
src/brief.rs:150-170   lint_brief: no `executor` parameter; plain LintCtx (file_id only)
src/brief.rs:213-226   lint_row: no `executor` parameter
src/brief.rs:243-255   new_op: delete the executor match
src/brief.rs:285       `.with("executor", json!(fbrief::DEFAULT_EXECUTOR))`
src/brief.rs:293       delete out.executor
src/brief.rs:333,340,361   lint_op: no executor
src/ops.rs:398-402     "wrote {} ({mode} brief of {})"
tests/brief.rs:2       doc: drop "and as an executor brief"
tests/brief.rs:15-41   lint() and new() lose the executor parameter (update every caller)
tests/brief.rs:49      config_full fourth argument ""
tests/brief.rs:69-72   delete the Some("nobody") brief-new assert
tests/brief.rs:88-99   delete the executor-brief block
tests/render.rs:69     delete v.executor
tests/snapshots/render__flow_text_renderings.snap   regenerate
# caster-hooks
src/role.rs:3          "1. CASTER_SANDBOX or an executor marker -> [`CONFINED`];"
src/role.rs:37-39      `return CONFINED;`
src/role.rs:99,117,163 delete the Role::Executor arms and assert
                       new test a_sandbox_marker_resolves_to_the_confined_role
src/facts.rs:40-46     delete the RunKind::Executor arm
src/facts.rs:69,71     delete the CheckRun and LaunchExecutor arms
src/facts.rs:179-190   delete the executors loop
src/spec.rs:121-145    Facts: delete executor_homes (doc "the user's home, the Claude Code home and the ops dir")
src/spec.rs:369        delete r.executor_homes
tests/pre_tool_use.rs:393   rename -> hook_credential_paths_are_never_read
# caster-policy (E7c removed the guard side and the `primary` feature)
src/lib.rs:38,67-69    Actor doc "Who is acting."; delete Actor::Executor
src/lib.rs:108-109     delete Roots.executor_homes
src/engine.rs:33,74    delete Rule::Exec01
src/engine.rs:134      delete What::ExecutorHome
src/engine.rs:180,206  delete Kind::Executor and its arm
src/engine.rs:225-228  strict(): `self.subagent()`, doc "Subagents: a command no rule can read is refused."
src/engine.rs:232,443,1330   drop Kind::Executor
src/engine.rs:281-282,361-362   delete View.exec_homes and View.read_also
src/engine.rs:609-613  delete the executor inline-code deny
src/engine.rs:733-738  denied_rule() -> Rule::Claude01
src/engine.rs:1172-1177,1208-1210,1247-1256,1384-1386   delete the executor and exec_homes branches
src/engine.rs:1345     `_ => Rule::Dynamic`
src/texts.rs:159       delete the ExecutorHome arm
tests/policy_tables.rs:254-257,282   delete policy_table_r_exec_01 and "r_exec_01.toml"
fixtures/policy/_spec.toml:53         delete executor_homes
fixtures/policy/dynamic.toml:1-2      "refused for subagents ("DYNAMIC")"
fixtures/policy/r_lane_01.toml:2      "The orchestrator may run a command in the background."
fixtures/policy/r_lane_01.toml:48     command = "cargo test"
fixtures/policy/r_path_01.toml:1      "nobody reads credential paths, or writes the ops dir or <git-common>/caster."
fixtures/policy/r_path_01.toml:21-28  delete both exec-home cases
# caster-doctor
src/checks/mod.rs:94, src/checks/plugin.rs:235   "(sandbox)"
src/checks/rules.rs:10   delete the `sandbox:<layer>` row
src/checks/rules.rs:356  delete `&& a.has("sandbox:guard")`
src/config_ops.rs:77,149,322-327   example key -> `owner_gates[0].name` (Key, Index(0), Key("name"))
tests/config.rs:94       delete "executors.kimi.enabled"
tests/config.rs:119      user config without the [[executors]] entry
tests/config.rs:137-146  delete the executors asserts
tests/snapshots/config__config_explain_text.snap   regenerate
# caster-adopt
src/init.rs:13-16        drop the executors clause of the doc
src/init.rs:325-348      delete check_executor and executor_tools
src/init.rs:385-395      delete the executor blocks and t.insert("executors", ...)
src/init.rs:473-487      delete new_execs; write when new_chain is not empty; edit_config(&text, &new_chain)
src/init.rs:513-560      edit_config(text, chain): doc "Adds hook directories ..."; delete the executors block
src/init.rs:867-868,880-881,888-889   comments: replace "visible to executors" reasons with "kept from 0.1"
src/init.rs:1051-1062    rename -> adopt_edit_config_adds_chain_only; drop the executor arguments and asserts
src/setup.rs:4-6         doc: drop the --executor clause
src/setup.rs:26          drop ExecutorRec from the import
src/setup.rs:56-104      delete PRESET_KINDS and executor_entries
src/setup.rs:117-120,123-126   delete UserEdit.executors_*; user_config_edit(text, id, repo)
src/setup.rs:166-195     delete the executors block
src/setup.rs:280-298     delete execs and the kept loop; comment "The user config entry: the project's."
src/setup.rs:388         delete s.executors = ...
src/record.rs:63,67      docs: "0.1's `setup --executor`"
src/uninstall.rs:13      doc: "the [[executors]] entries 0.1's setup --executor added"
src/uninstall.rs:665     new unit test uninstall_removes_a_recorded_0_1_executor_entry over remove_executor_entry
                         (unchanged entry removed; a changed one gives None)
tests/init.rs:291-326    rename -> adopt_init_language_flag; delete :298, :304-306, :311-318, :323-325
tests/setup.rs:355-523   delete allowing_kimi ... uninstall_removes_setup_executor_entry
# caster-merge
src/lane.rs:1-11         doc: delete item 1, renumber; "its lane branch"
src/lane.rs:29-32,41,46  delete the executor fields; docs "The lane branch", "Every lane branch beyond ..."
src/lane.rs:55-75        delete the refs/caster loop
src/lane.rs:100,138-148  drop `executor` from Candidate and LaneSource
src/merge.rs:55-57       reference doc "The lane branch it came from."; delete MergeLock.executor
src/merge.rs:413         delete `executor: src.executor,`
src/merge.rs:680         `let executor = PRIMARY_EXECUTOR.to_string();`
tests/merge_flow.rs:646-673  delete merge_stage_picks_an_executor_ref
tests/push.rs:153        drop "executor" from the role list
# caster, caster-testkit, caster-templates, caster-io, caster-claude, caster-engine
caster/tests/registry.rs:115-118   delete the Role::Executor assert
caster/tests/next_colour.rs:78     drop "launch_executor"
caster/tests/scenario.rs:96        drop the [executors.kimi] lines from the config
caster/tests/scenario.rs:126-131   brief_slice loses `executor`; update the callers
caster/tests/common/mod.rs:163     doc example: "(a `[projects.<id>]` entry, say)"
caster/tests/snapshots/scenario__scenario_status_card.snap   regenerate
caster-testkit/tests/testkit.rs:125-129   delete the leak-term check
caster-templates/src/tests.rs:2,11 drop the leak-lint phrases; :5 delete the LEAK_TERMS import
caster-templates/src/tests.rs:104-107   delete leak_hits
caster-templates/src/tests.rs:234-258   delete templates_executor_files_contain_no_leak_term
caster-templates/src/tests.rs:300-302   delete the AGENTS.md leak check
caster-templates/src/tests.rs:309-312,322-324,339-341   no executors in the context; delete the executor asserts
caster-io/src/proc.rs:1    "a cleared environment for engine steps"
caster-claude/src/ops.rs:4 "(absent in a sandbox)"
caster-engine/src/engine.rs:90   drop "executor launches, "
# methodology
rules.toml:5-6           "audience: "all" rules go into the AGENTS.md block; "claude" rules into the CLAUDE.md
                         block. enforced_by: hook:<handler>, cli:<op>, git:<hook>, xtask:<check> or discipline."
rules.toml:72-96         delete the R-EXEC-01 rule
rules.toml:137,220,252,346   drop "executor" from applies_to
rules.toml:140,151,162   drop "sandbox:guard" from enforced_by
13-executors.md:16       drop " (R-EXEC-01)"  (E7e deletes the chapter)
case-study.md:53         drop "(R-EXEC-01) "
```

## Regenerate
```text
cargo run -q -p xtask --locked -- schemas
cargo build -p caster --bins --locked
cargo run -q -p xtask --locked -- reference
cargo run -q -p xtask --locked -- rules
cargo run -q -p xtask --locked -- app build        (ipc.json, then app/src/lib/gen/contracts.ts and ipc.ts)
INSTA_UPDATE=always cargo test --workspace --locked --features caster-claude/canary-endpoint
INSTA_UPDATE=always cargo test --manifest-path crates/caster-app/Cargo.toml --locked
Read every changed .snap: each diff is a removed executor item.
```

## Acceptance
```acceptance
run: cargo test --workspace --locked --features caster-claude/canary-endpoint
run: cargo clippy --workspace --all-targets --locked -- -D warnings
run: cargo test --manifest-path crates/caster-app/Cargo.toml --locked
run: cargo run -q -p xtask --locked -- check
run: cargo run -q -p xtask --locked -- reference --check
run: cargo run -q -p xtask --locked -- app gen --check
run: npm --prefix app test
entry: `caster init --executor kimi` and `caster brief lint <ID> --executor kimi` fail as unknown arguments, and `cargo test -p caster-core --lib a_caster_toml_with_executors_loads_with_a_warning` passes
```

## Out of scope
- caster-exec (E7b), caster-guard (E7c).
- Templates, plugin, evals, methodology prose, docs, screenshots (E7e).

## Coordination
After E7a, E7b, E7c and E8.
touches: crates/**, fixtures/**, schemas/**, docs/src/reference/**, app/src/lib/gen/**, app/fixture/**, app/test/**, xtask/**, methodology/rules.toml, methodology/14-safety.md, methodology/13-executors.md, methodology/case-study.md

## Stop rule
Time box 5 hours.

## Effort
high

## Owner-gated
None: E7d changes no protected path.
