# Security model

caster runs AI agents with write access to real worktrees, on the owner's machine, next to the owner's credentials. This page states what it protects, where the boundaries are, how strong each one is, and what it does not protect. To report a vulnerability, see `SECURITY.md` at the repository root.

## caster is not a sandbox

caster's isolation is layered, and each layer is documented with its strength:

- **hard**: a mechanism outside the agent's reach: a git hook, a refusal at merge, the push checks, the remote;
- **soft**: a Claude Code hook. It holds only while Claude Code runs the hooks, and an agent that finds a path the hooks do not observe is not stopped by it;
- **discipline**: prose only. No rule in v0.2 relies on discipline alone.

Every soft rule has a hard backstop. The git hooks, merge gate, push checks and remote branch protection stand behind the hooks, so work that slipped past a hook still cannot reach the integration branch or remote unchecked.

## Trust boundaries

| Boundary | What crosses it | What guards it |
|---|---|---|
| owner, engine and agents | holds, goes, sign-offs, answers, protected-path allowances, engine start and stop | owner acts exist only with provenance: the owner's typed prompt, a terminal or a confirmed app action (R-OWN-02); agents and the engine itself cannot run owner commands (R-OWN-01); an approval from a prompt or the app waits while a proof job runs |
| engine and agent steps | prompts, structured output, resumes | one-time step tokens bind session, role, step, slice and worktree; unregistered engine sessions fail closed as read-only digest; ops validate output before applying it |
| a lane's worktree and the rest of the repository | commits, config, hooks | only build and fix steps write, confined to their worktree (R-PATH-02); plan, brief, review and decide steps write nothing; protected paths refused at merge (R-LANE-04); trusted config only (R-CFG-01) |
| integration branch | merged work | the engine stages one merge at a time; FIX items and conflicts are fixed in the lane; acceptance and gate re-run with integration config (R-GATE-01, R-ACC-01) |
| machine and remote | pushes | `caster push` only, explicit refspec, private origin, fast-forward, gated, never forced (R-GIT-01); generated pre-push for humans |
| tools and vendor endpoints | credentials, quota numbers | pinned https hosts, no redirects, numbers-only caches (R-CRED-01) |
| tools and the project | files written into the repository | no executables except generated sh hooks (R-LOC-01); secret lint on free-text writes (R-SECRET-01) |

## Engine steps

The engine is a long-running process on the owner's account, started only by an owner act. It records every step and spawns only `claude`, through `caster-claude`.

Before every start or resume, the engine writes a fresh one-time token under `@ops/engine/tokens/`. SessionStart consumes it under the ops lock and registers the session's role, step, slice, worktree and session ID. A resume token works only for a previously registered session of the same step and role. Agents cannot read the token directory or invoke `caster hook` themselves.

A session marked as an engine step without valid registration resolves to the confined `digest` role, never interactive. Context-construction errors, malformed hook input and hook failure paths also deny its PreToolUse calls. No engine step can stage, finish or abort a merge, record reviews or decisions, add plan slices, commit briefs or report lanes: the engine applies checked output in its own process.

## Credential flow

- **Only one crate reads Claude Code data.** `caster-claude` is the only code that reads the Claude Code home, its credentials or transcripts, or runs `claude`. A repository check fails when another crate tries.
- **Credentials go only to their vendor.** The quota reader sends its token only to the pinned vendor API host. Clients are https-only, follow no redirects and never forward an authorization header.
- **Nothing keeps a credential.** Errors use fixed strings plus non-secret values and pass the secret redactor; quota caches hold numbers only; `caster report` includes neither credentials nor transcripts.
- **Agents cannot read credentials or step tokens.** PreToolUse denies those paths (R-PATH-01), and init merges native deny rules for credential paths.
- **Test endpoints never ship.** The local credential-test endpoint exists only behind a cargo feature release builds never enable. `xtask guard-scan` checks the binary; `xtask ci` and `dist` run that scan. A binary built another way, such as `cargo install`, is not scanned.

## Invariant matrix

This table restates `methodology/rules.toml`, which is the source; chapter [14](methodology/14-safety.md) has each rule's text.

| ID | Strength | Enforcement (backstop) | Tests |
|---|---|---|---|
| R-SEND-01 | hard | no messaging code; MCP pull-only; hooks answer only their own event; no asynchronous hooks | `arch_no_outbound`, `hooks_json_has_no_async` |
| R-CRED-01 | hard | pinned https hosts, no redirects, fixed errors, numbers-only cache, test endpoint off in releases | `claude_quota_canary_absent`, `claude_quota_host_pinned`, `http_client_refuses_redirect`, `report_has_no_canary` |
| R-SECRET-01 | hard | secret lint on every free-text write | `secret_lint_*` |
| R-LOC-01 | hard | global binaries; templates hold no code; capability checks | `init_writes_no_executables`, `settings_json_merge_roundtrip` |
| R-CFG-01 | soft | trusted config discovery; universal rules on bad config; merge reads integration config | `discover_trusted_ignores_worktree_copy`, `hook_uses_trusted_config`, `invalid_config_runs_universal_rules` |
| R-GIT-01 | soft | PreToolUse denial; checked `caster push`; pre-push shape checks; remote branch protection | `policy_table_r_git_01`, `git_push_uses_explicit_refspec`, `push_refuses_*` |
| R-GIT-02 | soft | PreToolUse with option, bundle and env-prefix handling; merge re-runs gate | `policy_table_r_git_02`, `git_option_abbrev_and_bundles` |
| R-GIT-03 | soft | PreToolUse; no replace refs in fix records or merges; remote branch protection | `policy_table_r_git_03`, `a_replace_ref_is_refused_by_the_fix_record_and_the_merge` |
| R-GIT-04 | soft | PreToolUse | `policy_table_r_git_04` |
| R-GATE-01 | hard | main-root pre-commit; missing-gate flag; merge re-runs gate and acceptance with integration config | `gate_*`, `post_commit_flags_missing_gate`, `merge_finish_reads_verify_from_integration` |
| R-ACC-01 | hard | BR009; merge policy; brief read from integration branch | `brief_lint_br009`, `accept_run_line_policy_checked`, `accept_reads_brief_from_integration` |
| R-OWN-01 | soft | PreToolUse; owner effect and capabilities; no owner op over MCP | `policy_table_r_own_01`, `owner_ops_refuse_agent_env`, `mcp_has_no_owner_ops` |
| R-OWN-02 | soft | provenance-only ledger acts; terminal and app owner checks; engine start and step tokens are single-use and expire | `prompt_owner_act_rejects_nested`, `prompt_owner_act_rejects_relay`, `orchestrate_prompts_and_up_tokens_register_nothing`, `desktop_owner_check_*`, `app_act_records_app_provenance` |
| R-CLAUDE-01 | soft | PreToolUse; no agent-started sessions or manual hook entry | `policy_table_r_claude_01`, `open_console_refuses_claude`, `app_has_no_claude_session_flags` |
| R-CTX-01 | soft | status card, `next`, digest, context guard, compact MCP budgets | `card_under_1500_chars`, `policy_table_r_ctx_01` |
| R-LANE-01 | soft | PreToolUse foreground and timeout rules | `policy_table_r_lane_01` |
| R-LANE-02 | soft | path policy; review, decision and merge ops denied to engine steps and agents | `hook_lane_status_edit_denied`, `engine_step_sessions_never_run_a_merge`, `merge_ops_refuse_an_engine_steps_environment` |
| R-LANE-03 | soft | parseable lane report; interactive SubagentStop sends a malformed one back once | `subagent_stop_blocks_malformed_report_once` |
| R-LANE-04 | hard | path and Bash-target policy (a charter step's exemption is R-SPEC-02's); merge refuses protected paths without owner allowance (specialist paths first need R-SPEC-01) | `policy_table_r_lane_04`, `protected_path_write_denied`, `merge_stage_refuses_protected` |
| R-PATH-01 | soft | PreToolUse and native credential denials; engine tokens unreadable | `policy_table_r_path_01` |
| R-PATH-02 | soft | PreToolUse worktree confinement | `policy_table_r_path_02` |
| R-PATH-03 | soft | merge worktree policy | `policy_table_r_path_03` |
| R-REV-01 | soft | PreToolUse allowlist for reviewers, digests, planners and deciders | `policy_table_r_rev_01` |
| R-REV-02 | soft | reviews, decisions and ops unreadable to blind roles | `reviewer_reads_of_reviews_denied`, `engine_planner_and_decider_sessions_read_only_as_reviewers` |
| R-REV-03 | soft | recorded packet and hash check; engine pins review commit | `reviewer_prompt_must_match_packet` |
| R-WF-01 | soft | SendMessage guard for interactive lanes and workflows | `sendmessage_to_workflow_denied`, `sendmessage_unknown_target_denied` |
| R-WF-02 | hard | workflow templates without commit, push or message steps; hold preamble | `workflow_template_has_no_commit` |
| R-SCOPE-01 | hard | `CONFIG_SCOPE` at load | `config_scope_*` |
| R-SPEC-01 | hard | `merge stage` refuses `CHARTER_SCOPE` before the protected-path check, and no Allow lifts it: a change under any `specialists/*/canon|proof` or the instrument paths merges only from that specialist's charter `S` slice with its `charter.opened` record and the owner act the record names, and only what the charter step may write (canon but `notes.md`, proof, the Head's instruments); `merge finish` checks again; a fix's FIX item on a protected path is refused but for what that opened charter slice may change; `slice new` and the plan check refuse charter IDs | `charter_slice_requires_owner_open_act`, `trial_slice_specialist_dir_change_refused`, `charter_slice_with_open_record_stages`, `instrument_path_change_needs_head_charter`, `non_charter_specialist_dir_change_refused_despite_allow`, `fix_scope_refuses_canon_in_non_charter_slice`, `slice_new_refuses_charter_track_id` |
| R-SPEC-02 | soft | PreToolUse exempts only the lane or fixer session a step token registered for a charter `S` slice an owner act opened (its `charter.opened` record and the owner act it names, read at the registration as the merge reads them): its specialist's canon but `notes.md`, its proof, and the instruments for the Head, with strict containment; no subagent, trial, control or degraded config | `charter_step_lane_writes_own_canon_and_proof`, `charter_step_lane_denied_other_specialist_dir`, `charter_step_rm_rf_specialists_denied`, `agent_typed_subagent_in_charter_step_gets_no_exemption`, `charter_step_without_its_record_gets_no_exemption`, `forged_charter_record_without_act_gets_no_exemption`, `head_charter_step_exempts_instrument_paths_only_for_head` |
| R-SPEC-03 | hard | `merge stage` refuses `PROOF_MISSING` (gate, exit 5) after `RATCHET` unless a `proof.ran` receipt counts for the lane head (its done proof step record of the same slice and pair holds the line's digest) and passes the runs the merge selects itself from the integration head's exams, config, plan class and brief (`caster_core::proof::select`, never the receipt's list): labelled `passed` (`claimed` only when no exam covers the touched paths, as the engine labels it), every selected run and every run it holds ended `pass`; a receipt of an older integration head stands only while the integration branch's change since touches none of its runs' `affected_by`, exam, instrument, `uses`, `inputs`, `threshold_from` file or `caster.toml`, and the selection runs nothing it did not, otherwise `PROOF_STALE`; no Allow lifts either, `merge plan` shows both and `merge finish` judges the pair again; `next` ranks only a proof job for a stale receipt; zero selected runs need no receipt; `brief lint` BR010 asks for the class's required items | `merge_refuses_without_passing_receipt`, `receipt_missing_an_affected_item_is_proof_missing`, `untouched_affected_by_keeps_an_older_receipt`, `stale_receipt_is_refused_until_proved_again`, `receipt_without_its_step_record_does_not_count`, `claimed_receipt_passes_a_selection_only_the_plan_class_made`, `stale_receipt_reruns_proof_only`, `brief_lint_br010_refuses_missing_required_item` |
| R-SPEC-04 | soft | the engine started by `caster engine start` replaces display names with specialist IDs in every prompt and resume message it sends a step; step contracts are caster's own text; CFG034 keeps names unambiguous | `display_name_never_reaches_any_prompt`, `substitution_ignores_case_and_accents_whole_word`, `display_name_is_not_replaced_inside_longer_word` |
| R-PROOF-01 | hard | `merge stage` refuses `RATCHET` after the protected-path check when a changed exam weakens the integration branch head's, compared on parsed values with defaults applied: an item removed or renamed, an item's kind, tier, instrument, uses, inputs, args, from, threshold_from or lease changed (an empty field of an item that is not armed may be filled), scenes or affected_by losing an entry, a threshold's direction or metric changed, its value moved against its direction, a band widened, a class or its required or fail_to_pass shrunk, [regression] shrunk, a field caster does not know changed, a new noise floor with no engine receipt measuring a variation; in the same proof directory, a rubric item changed or removed, or one added or changed that is not one binary question free of imperatives and verdict words, a known-bad or a mutant spec removed or changed, a golden replaced or removed, and a new golden whose content is neither evidence of a passed engine receipt nor a file an owner's own integration commit brought (no `merged` or `engine.committed` line names it); a change to that data without a passing `ratchet.ran` kill table its done proof step backs for the lane head on the current integration head, no failing one of that pair (every armed `{from}` judge passes each golden and fails each known-bad and each mutant the integration head's operators made with parameters drawn per run), and a change to an instrument path without that table, which the engine runs, with the slice's proof, only after the owner's Allow binds that commit (checked again when the job starts); an item is killed only by a known-bad the owner or the engine committed or a mutant of the integration head's golden failed by a near miss, and every other item is `unkilled` in the table and the receipts; only the `--loosen <item>.<field>=<value>` entries of the Allow bound to the judged commit lift a per-item exam change or a rubric item change, and only at the value the file now holds; `merge plan` shows it and `merge finish` compares again what the commit carries | `ratchet_refuses_required_shrink`, `ratchet_refuses_threshold_move_against_direction`, `ratchet_refuses_band_widening`, `ratchet_refuses_removed_item`, `ratchet_accepts_loosen_named_by_allow`, `ratchet_ignores_loosen_of_an_older_allow`, `noise_floor_citing_zero_variation_refused`, `new_golden_must_match_passed_receipt`, `golden_from_owner_commit_counts`, `ratchet_refuses_rubric_item_change_without_loosen`, `ratchet_refuses_known_bad_removal`, `rubric_item_with_imperative_is_refused`, `kill_table_runs_judges_against_goldens_and_known_bads`, `mutant_params_are_drawn_per_run_and_recorded`, `ratchet_refuses_without_kill_table_receipt`, `far_mutant_does_not_count`, `instrument_kill_table_waits_for_allow`, `exam_data_change_runs_integration_head_instruments`, `unkilled_item_pass_does_not_prove` |
| R-PROOF-02 | hard | `merge stage` refuses `EXAM_INVALID` after the charter scope and before the protected-path check, and no Allow lifts it: a changed `specialists/<id>/proof/exam.toml` must be a regular file spelled exactly so, parse strictly and lint clean against the config at the integration branch's head (every instrument and tool chain file under `[proof] instrument_paths`, every input protected and outside the measured specialist's `owns` or handed to it by another specialist's `produces`, no severity, a direction or band on each threshold); `merge plan` shows it and `merge finish` lints again what the commit carries | `item_input_in_measured_owns_refused`, `item_instrument_outside_instrument_paths_refused`, `exam_with_severity_on_item_refused_at_stage`, `exam_lint_runs_again_at_finish` |
| R-PROJ-* | soft | PreToolUse from `[policy] deny_bash` | `policy_table_r_proj` |

`cargo run -p xtask -- rules` fails when an enforced rule has no matching test, and `caster doctor --rules` shows which rules are live.

## Known limits

- **Hooks are soft.** They depend on Claude Code running them. A missing hook event or unobserved tool path leaves only the hard backstops.
- **Workflow-internal agents may not be hook-guarded.** Whether hooks fire inside a Claude Code Workflow is unverified; rendered workflows check the hold and brief first.
- **Interactive hook failures degrade.** Engine steps and subagents are denied, but the owner's interactive session gets an allow with warning so a crashing handler does not lock the owner out.
- **The gate log is a convenience.** A local process can append to it. It only saves re-running the gate on commit; merges and pushes do not trust it alone.
- **Some Claude Code facts are unverified.** Live-only facts ship with conservative fallbacks; doctor `FCT001` lists them until confirmed locally.
- **Remote branch protection is the owner's to configure.** caster documents but does not set it.
- **Lane-built code runs with the owner's rights.** A proof job runs code a lane built, unattended, and that code can write any file the owner can and synthesize input into the owner's windows. While a proof job runs, approval acts (protected-path allowances) typed in a prompt or confirmed in the app are refused with the wait (`RUN_ACTIVE` in the app); `caster allow-protected` in a terminal is not. The check reads the step records, `state.json` and the job files, and counts a job only while its worker or item process runs (pid and start time); the same code can rewrite those files, so the check raises the bar and does not close it. A separate low-privilege account for agent steps and proof jobs is later work.
- **Terminal owner acts are a heuristic.** A detached process with a new console can pass the terminal checks, so R-OWN-02 is soft; typed prompts and confirmed app actions are stronger provenances.
- **The pre-push hook checks shape, not review.** `--no-verify` skips it and other API clients bypass git. Remote branch protection is the hard backstop.
- **The secret lint is pattern matching.** Unknown, encoded or split secret forms can pass; treat it as a net, not proof.
- **caster's checks run locally.** There is no hosted CI. The commit gate covers formatting, lint, workspace tests and `xtask check`; other supply-chain, MSRV and docs checks run where someone invokes `xtask ci` or `dist`.
- **`require_private = false` turns privacy checking off**, for public projects. Private projects should keep `verify` or `attest`.
