# Security model

caster runs AI agents with write access to a real repository, on the owner's machine, next to the owner's credentials. This page states what it protects, where the boundaries are, how strong each one is, and what it does not protect. To report a vulnerability, see `SECURITY.md` at the repository root.

## caster is not a sandbox

caster's isolation is layered, and each layer is documented with its strength:

- **hard**: a mechanism outside the agent's reach: a git hook, a refusal at merge, the push checks, the remote;
- **soft**: a Claude Code hook. It holds only while Claude Code runs the hooks, and an agent that finds a path the hooks do not observe is not stopped by it;
- **discipline**: prose only. No rule in v0.1 relies on discipline alone.

Every soft rule has a hard backstop. The git hooks, the merge gate (which re-runs the gate and the acceptance under the trusted config), the push checks and the remote's branch protection stand behind the hooks, so work that slipped past a hook still cannot reach the integration branch or the remote unchecked.

## Trust boundaries

| Boundary | What crosses it | What guards it |
|---|---|---|
| owner and agents | holds, goes, sign-offs, answers, protected-path allowances | owner acts exist only with provenance: the owner's typed prompt, a terminal, or a confirmed app action (R-OWN-02); agents cannot run owner commands (R-OWN-01) |
| orchestrator and subagents | launches, prompts, messages | role resolution from `agent_type`; per-role policy in PreToolUse; reviewer prompts must be recorded packets (R-REV-03); messages only to recorded lanes (R-WF-01) |
| a lane's worktree and the rest of the repository | commits, config, hooks | writes confined to the worktree (R-PATH-02); protected paths refused at merge (R-LANE-04); enforcement reads only the trusted config (R-CFG-01) |
| integration branch | merged work | one merger at a time; acceptance and gate re-run on the merged tree with the integration branch's config (R-GATE-01, R-ACC-01) |
| machine and remote | pushes | `caster push` only, with an explicit refspec, to a private origin, fast-forward, gated, never forced (R-GIT-01); the generated pre-push hook for humans |
| tools and vendor endpoints | credentials, quota numbers | pinned https hosts, no redirects, numbers-only caches (R-CRED-01) |
| tools and the project | files written into the repository | no executables except the generated sh hooks (R-LOC-01); secret lint on every free-text write (R-SECRET-01) |

## Credential flow

- **Only one crate reads Claude Code data.** `caster-claude` is the only code that reads the Claude Code home, its credentials or transcripts, or runs `claude`. A repository check fails when any other crate tries.
- **Credentials go only to their vendor.** The Claude quota reader sends its token only to the vendor's API host, pinned in code. Clients are https-only, follow no redirects and never forward an authorization header. Config can choose among pinned hosts, never supply one.
- **Nothing keeps a credential.** Errors are fixed strings plus non-secret values, and every error message passes the secret redactor before it is printed; quota caches under the user data dir hold numbers only; `caster report` never includes credentials or transcripts. Where a credential file's location is not known for an OS, the quota shows `unknown` rather than searching for it.
- **Agents cannot read credentials.** PreToolUse denies reads of credential paths to every role (R-PATH-01), and the settings fragment that `caster init` merges adds native deny rules for the same paths, which Claude Code applies without running anything.
- **Test endpoints never ship.** The local endpoint used by the credential tests exists only behind a cargo feature that release builds never enable. `cargo xtask guard-scan` checks that the release `caster` binary lacks the feature's marker; `cargo xtask ci` runs that scan, and `cargo xtask dist` runs it on the binaries it ships and writes nothing when it fails. Neither runs on each commit, and a binary built another way (`cargo install`) is not scanned.

## Invariant matrix

This table restates `methodology/rules.toml`, which is the source; chapter [14](methodology/14-safety.md) has each rule's text.

| ID | Strength | Enforcement (backstop) | Tests |
|---|---|---|---|
| R-SEND-01 | hard | no messaging code; MCP pull-only; hooks answer only their own event; no asynchronous hook entries | `arch_no_outbound`, `hooks_json_has_no_async` |
| R-CRED-01 | hard | `Secret` type; pinned https hosts, no redirects; fixed-string errors; numbers-only cache; test endpoint feature off in releases | `claude_quota_canary_absent`, `claude_quota_host_pinned`, `http_client_refuses_redirect`, `report_has_no_canary` |
| R-SECRET-01 | hard | the secret lint on every free-text write | `secret_lint_*` |
| R-LOC-01 | hard | global binaries; templates hold no code; capability checks (doctor `AGT003`) | `init_writes_no_executables`, `settings_json_merge_roundtrip` |
| R-CFG-01 | soft | trusted config discovery; universal rules on a known project with a bad config (merge reads from the integration branch) | `discover_trusted_ignores_worktree_copy`, `hook_uses_trusted_config`, `invalid_config_runs_universal_rules` |
| R-GIT-01 | soft | PreToolUse denial of raw pushes; `caster push` checks (the generated pre-push hook checks the remote, the ref and the fast-forward; remote branch protection is the only hard backstop) | `policy_table_r_git_01`, `git_push_uses_explicit_refspec`, `push_refuses_*` |
| R-GIT-02 | soft | PreToolUse with option-abbreviation, bundle and env-prefix handling (the merge re-runs the gate) | `policy_table_r_git_02`, `git_option_abbrev_and_bundles` |
| R-GIT-03 | soft | PreToolUse (branch protection on the remote) | `policy_table_r_git_03` |
| R-GIT-04 | soft | PreToolUse | `policy_table_r_git_04` |
| R-GATE-01 | hard | pre-commit hook from the main root; PostToolUse flags a missing gate; `merge finish` re-runs gate and acceptance with the integration branch's config | `gate_*`, `post_commit_flags_missing_gate`, `merge_finish_reads_verify_from_integration`, `init_chains_existing_hooks`, `init_delegates_lfs` |
| R-ACC-01 | hard | BR009; policy check under the merger's policy; brief read from the integration branch | `brief_lint_br009`, `accept_run_line_policy_checked`, `accept_reads_brief_from_integration` |
| R-OWN-01 | soft | PreToolUse; owner effect and capabilities (no owner op over MCP) | `policy_table_r_own_01`, `owner_ops_refuse_agent_env`, `mcp_has_no_owner_ops` |
| R-OWN-02 | soft | provenance-only ledger acts; a terminal with no agent marker and no agent host among its ancestors; one-time up token | `prompt_owner_act_rejects_nested`, `prompt_owner_act_rejects_relay`, `orchestrator_registration_needs_token_or_owner_prompt` |
| R-CLAUDE-01 | soft | PreToolUse | `policy_table_r_claude_01` |
| R-CTX-01 | soft | status card, `next`, digest agent, context guard, compact MCP (token budgets checked by `xtask check` in caster's own commit gate) | `card_under_1500_chars`, `policy_table_r_ctx_01` |
| R-LANE-01 | soft | PreToolUse | `policy_table_r_lane_01` |
| R-LANE-02 | soft | PreToolUse path policy (the merge writes STATUS itself); `caster review record` and `review decide` denied; `caster merge stage`, `finish` and `abort` denied to engine step roles, and refused with an engine step's variables set | `hook_lane_status_edit_denied`, `engine_step_sessions_never_run_a_merge` |
| R-LANE-03 | soft | SubagentStop blocks once on a malformed report | `subagent_stop_blocks_malformed_report_once` |
| R-LANE-04 | hard | PreToolUse path and Bash-target policy; `merge stage` refuses with `PROTECTED_PATH_TOUCHED` unless the owner allows | `policy_table_r_lane_04`, `protected_path_write_denied`, `merge_stage_refuses_protected` |
| R-PATH-01 | soft | PreToolUse; native deny rules for credential paths | `policy_table_r_path_01` |
| R-PATH-02 | soft | PreToolUse (the merge takes only the lane's commits) | `policy_table_r_path_02` |
| R-PATH-03 | soft | PreToolUse | `policy_table_r_path_03` |
| R-REV-01 | soft | PreToolUse allowlist | `policy_table_r_rev_01` |
| R-REV-02 | soft | PreToolUse read policy | `reviewer_reads_of_reviews_denied` |
| R-REV-03 | soft | Agent PreToolUse hash check | `reviewer_prompt_must_match_packet` |
| R-WF-01 | soft | SendMessage guard (`recover` emits a run resume or a relaunch) | `sendmessage_to_workflow_denied`, `sendmessage_unknown_target_denied` |
| R-WF-02 | hard | workflow templates without those steps; a preamble that checks the hold | `workflow_template_has_no_commit` |
| R-SCOPE-01 | hard | `CONFIG_SCOPE` at load (doctor `CFG002`) | `config_scope_*` |
| R-PROJ-* | soft | PreToolUse, from `[policy] deny_bash` | `policy_table_r_proj` |

`cargo run -p xtask -- rules` fails when an enforced rule has no matching test, and `caster doctor --rules` shows which rules are live in a project.

## Known limits

- **Hooks are soft.** They depend on Claude Code running them. A hook command that cannot be started, an event that does not fire, or a tool path the hooks do not observe leaves only the hard backstops.
- **Workflow-internal agents may not be hook-guarded.** Whether hooks fire for agents inside a Claude Code Workflow is unverified; rendered workflows start with a step that stops them on a hold or a failing brief, and doctor warns that workflow lanes are not hook-guarded.
- **A hook that fails internally degrades for the orchestrator.** Subagents are denied, but the orchestrator and interactive sessions get an allow with a warning, so a crashing handler does not lock the owner out.
- **The gate log is a convenience.** Any local process can append a line to it. It only saves re-running the gate on commit; nothing that merges or pushes trusts it alone. Its digest covers the verify command string, not the scripts that command runs.
- **Some Claude Code facts are unverified.** Facts that need a live session (how a print session is identified, whether hook environments carry a variable, how relayed messages are marked, and others) ship with their conservative fallback active; doctor `FCT001` lists each one until it is confirmed locally.
- **Remote branch protection is the owner's to configure.** caster documents it as a backstop for R-GIT-01 and R-GIT-03 but does not set it.
- **Terminal owner acts are a heuristic.** A terminal command counts as the owner's when stdin and stdout are terminals, no agent marker is set and no agent host (`claude`, `codex` ...) is among the process's ancestors. A process that an agent detaches from its own chain (its parent exits first) and gives a new console passes all three, so R-OWN-02 is soft; the owner's typed prompt and confirmed app actions are the stronger provenances.
- **The pre-push hook checks the push's shape, not its review.** It refuses another remote, a ref outside `push_refs`, a delete and a non-fast-forward; `git push --no-verify` skips it, and the forge API (`gh api` with a write method) does not pass through git at all (the policy refuses writes to the ref, contents, merge and branch endpoints, and any GraphQL call whose query holds a `mutation` or is read from a file). Remote branch protection is the only hard backstop for R-GIT-01.
- **The secret lint is pattern matching.** It knows the common key prefixes, private key blocks, credentials in URLs, authorization headers and password assignments; a secret in an unknown shape, encoded, or split across lines passes. Treat it as a net under the rule, not a proof.
- **caster's own checks run locally.** The repository has no hosted CI. Its commit gate runs the formatting, lint, the workspace tests (every mandated test of the matrix above) and `xtask check` on each commit; the guard scan, the MSRV build, the supply-chain checks and the docs build run only when someone runs `cargo xtask ci` (before a push or a release) or `cargo xtask dist`, and a step whose tool is not installed is skipped with a line saying so. On the remote side, branch protection, where the owner sets it, is the only check a push meets.
- **`require_private = false` turns the privacy check off**, for public projects. A private project should keep `verify` or `attest`.
