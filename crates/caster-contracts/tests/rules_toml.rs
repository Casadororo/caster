//! `methodology/rules.toml` holds one complete row per rule ID (architecture §11, §15) and maps every
//! mandated test name (build plan §1.10). `text` and `why` are not checked: slice F9 fills them.

use caster_contracts::hook::HookEvent;
use caster_contracts::ledger::Role;
use caster_contracts::rules::{ALL_ROLES, Audience, ENFORCER_PREFIXES, RulesFile, Strength};
use std::collections::BTreeSet;

/// Every rule ID of architecture §11 and §15, with its strength (§15; R-PROJ-* is hook-enforced).
const RULES: &[(&str, Strength)] = &[
    ("R-SEND-01", Strength::Hard),
    ("R-CRED-01", Strength::Hard),
    ("R-SECRET-01", Strength::Hard),
    ("R-EXEC-01", Strength::Hard),
    ("R-LOC-01", Strength::Hard),
    ("R-CFG-01", Strength::Soft),
    ("R-GIT-01", Strength::Hard),
    ("R-GIT-02", Strength::Soft),
    ("R-GIT-03", Strength::Soft),
    ("R-GIT-04", Strength::Soft),
    ("R-GATE-01", Strength::Hard),
    ("R-ACC-01", Strength::Hard),
    ("R-OWN-01", Strength::Soft),
    ("R-OWN-02", Strength::Hard),
    ("R-CLAUDE-01", Strength::Soft),
    ("R-CTX-01", Strength::Soft),
    ("R-LANE-01", Strength::Soft),
    ("R-LANE-02", Strength::Soft),
    ("R-LANE-03", Strength::Soft),
    ("R-LANE-04", Strength::Hard),
    ("R-PATH-01", Strength::Soft),
    ("R-PATH-02", Strength::Soft),
    ("R-PATH-03", Strength::Soft),
    ("R-REV-01", Strength::Soft),
    ("R-REV-02", Strength::Soft),
    ("R-REV-03", Strength::Soft),
    ("R-WF-01", Strength::Soft),
    ("R-WF-02", Strength::Hard),
    ("R-SCOPE-01", Strength::Hard),
    ("R-PROJ-*", Strength::Soft),
];

/// The mandated test names of build plan §1.10, exactly as written there.
const MANDATED: &[&str] = &[
    "mcp_has_no_owner_ops",
    "config_scope_*",
    "discover_trusted_ignores_worktree_copy",
    "git_push_uses_explicit_refspec",
    "leak_lint_cases",
    "brief_lint_br009",
    "secret_lint_*",
    "policy_table_r_git_01",
    "policy_table_r_git_02",
    "policy_table_r_git_03",
    "policy_table_r_git_04",
    "policy_table_r_own_01",
    "policy_table_r_claude_01",
    "policy_table_r_ctx_01",
    "policy_table_r_lane_01",
    "policy_table_r_lane_04",
    "policy_table_r_path_01",
    "policy_table_r_path_02",
    "policy_table_r_path_03",
    "policy_table_r_rev_01",
    "policy_table_r_proj",
    "git_option_abbrev_and_bundles",
    "guard_policy_cases",
    "claude_quota_canary_absent",
    "claude_quota_host_pinned",
    "http_client_refuses_redirect",
    "arch_no_outbound",
    "hooks_json_has_no_async",
    "exec_env_scrub",
    "exec_sparse_tree_hides_primary",
    "exec_guard_spec_passes_leak_lint",
    "kimi_quota_canary_absent",
    "kimi_quota_host_pinned",
    "card_under_1500_chars",
    "owner_ops_refuse_agent_env",
    "gate_*",
    "workflow_template_has_no_commit",
    "accept_run_line_policy_checked",
    "accept_reads_brief_from_integration",
    "post_commit_flags_missing_gate",
    "prompt_owner_act_rejects_nested",
    "prompt_owner_act_rejects_relay",
    "orchestrator_registration_needs_token_or_owner_prompt",
    "hook_lane_status_edit_denied",
    "subagent_stop_blocks_malformed_report_once",
    "protected_path_write_denied",
    "reviewer_reads_of_reviews_denied",
    "reviewer_prompt_must_match_packet",
    "sendmessage_to_workflow_denied",
    "sendmessage_unknown_target_denied",
    "hook_uses_trusted_config",
    "invalid_config_runs_universal_rules",
    "init_writes_no_executables",
    "init_chains_existing_hooks",
    "init_delegates_lfs",
    "settings_json_merge_roundtrip",
    "push_refuses_*",
    "merge_stage_refuses_protected",
    "merge_finish_reads_verify_from_integration",
    "report_has_no_canary",
    "guard_reasons_are_neutral",
    "cockpit_paste_has_no_cr",
];

/// The xtask checks of architecture §7.16.
const XTASK_CHECKS: &[&str] = &[
    "schemas",
    "manifests",
    "rules",
    "budgets",
    "reference",
    "capabilities",
    "genericity",
    "guard-scan",
    "hooks-json",
    "stubs",
    "check",
];

fn load() -> RulesFile {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../methodology/rules.toml");
    let text = std::fs::read_to_string(&path).expect("methodology/rules.toml exists");
    RulesFile::parse(&text).expect("rules.toml parses")
}

fn is_test_glob(t: &str) -> bool {
    let base = t.strip_suffix('*').unwrap_or(t);
    !base.is_empty()
        && base
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[test]
fn rules_toml_skeleton_is_complete() {
    let file = load();
    let ids: Vec<&str> = file.rule.iter().map(|r| r.id.as_str()).collect();
    let unique: BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "one row per rule ID");
    let expected: BTreeSet<&str> = RULES.iter().map(|(id, _)| *id).collect();
    assert_eq!(unique, expected, "exactly the rule IDs of architecture §11 and §15");

    let handlers: BTreeSet<&str> = HookEvent::ALL.iter().map(|e| e.handler()).collect();
    for (id, strength) in RULES {
        let r = file.get(id).unwrap();
        assert_eq!(r.strength, *strength, "{id}: strength");

        assert!(!r.tags.is_empty(), "{id}: tags");
        for t in &r.tags {
            assert!(
                !t.is_empty() && t.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                "{id}: tag {t}"
            );
        }

        assert!(!r.applies_to.is_empty(), "{id}: applies_to");
        if r.applies_to.iter().any(|a| a == ALL_ROLES) {
            assert_eq!(r.applies_to.len(), 1, "{id}: \"all\" stands alone");
        } else {
            for a in &r.applies_to {
                assert!(Role::from_name(a).is_some(), "{id}: unknown role {a}");
            }
            let set: BTreeSet<&String> = r.applies_to.iter().collect();
            assert_eq!(set.len(), r.applies_to.len(), "{id}: duplicate role");
        }

        assert!(!r.enforced_by.is_empty(), "{id}: enforced_by");
        for e in &r.enforced_by {
            if e == "discipline" {
                continue;
            }
            let (prefix, name) = e
                .split_once(':')
                .unwrap_or_else(|| panic!("{id}: {e} is not <kind>:<name>"));
            assert!(ENFORCER_PREFIXES.contains(&prefix), "{id}: {e}");
            assert!(!name.is_empty(), "{id}: {e}");
            match prefix {
                "hook" => assert!(handlers.contains(name), "{id}: unknown hook handler {name}"),
                "xtask" => assert!(XTASK_CHECKS.contains(&name), "{id}: unknown xtask check {name}"),
                "git" => assert!(
                    ["pre-commit", "pre-push"].contains(&name),
                    "{id}: unknown git hook {name}"
                ),
                _ => assert!(
                    name.chars().all(|c| c.is_ascii_lowercase() || c == '.' || c == '-'),
                    "{id}: {e}"
                ),
            }
        }
        if r.strength != Strength::Discipline {
            assert!(
                r.enforced_by.iter().any(|e| e != "discipline"),
                "{id}: a non-discipline rule names its mechanism"
            );
        }

        assert!(!r.tests.is_empty(), "{id}: tests");
        for t in &r.tests {
            assert!(is_test_glob(t), "{id}: test glob {t}");
        }
    }

    // Claude-specific rules never reach an executor's AGENTS.md (architecture §12.4).
    for id in ["R-CLAUDE-01", "R-WF-01", "R-WF-02", "R-REV-03", "R-EXEC-01", "R-OWN-02"] {
        assert_eq!(file.get(id).unwrap().audience, Audience::Claude, "{id}: audience");
    }

    // Every mandated test name is mapped, written exactly as in the build plan.
    let mapped: BTreeSet<&str> = file
        .rule
        .iter()
        .flat_map(|r| r.tests.iter().map(String::as_str))
        .collect();
    let missing: Vec<&&str> = MANDATED.iter().filter(|m| !mapped.contains(**m)).collect();
    assert!(missing.is_empty(), "mandated tests not mapped: {missing:?}");
}

#[test]
fn rule_test_globs_match_test_names() {
    let file = load();
    let gate = file.get("R-GATE-01").unwrap();
    assert!(gate.matches_test("gate_detached_wait"));
    assert!(gate.matches_test("post_commit_flags_missing_gate"));
    assert!(!gate.matches_test("post_commit_flags_missing_gate_extra"));
    assert!(
        file.get("R-SCOPE-01")
            .unwrap()
            .matches_test("config_scope_user_only_keys")
    );
    assert!(file.get("R-PATH-01").unwrap().applies_to_role("merger"));
    assert!(!file.get("R-PATH-03").unwrap().applies_to_role("lane"));
}
