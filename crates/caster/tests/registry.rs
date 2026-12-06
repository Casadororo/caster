//! The registry against architecture §8.2 and §9: unique names, CLI paths and MCP tools, a schema for every
//! data contract, MCP limited to Read and Ops, and the op count. These tests run no op body.

use caster::registry;
use caster_contracts::ErrorCode;
use caster_contracts::schema;
use caster_op::fakes;
use caster_op::{Capabilities, Effect, EnvFacts, McpFamily, OpEntry, Role};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The rows of architecture §8.2 that are registry ops: every row except `completions` (an adapter command),
/// `hook` and `mcp serve` (dispatched by the binary), with the multi-command rows expanded; plus `adopt commit`
/// (E5a, engine.md §10); plus the owner's `request`, `cancel` and `charter open`, and the reads `specialist list`
/// and `specialist show` (specialists §9.3); plus the owner's `specialist hire` (specialists §6.1); plus the reads
/// `proof show` and `evidence file` (specialists §9.3); plus the owner's `baseline accept` (specialists §6.5) and
/// `machine` (specialists §8).
const OPS_IN_ARCHITECTURE: usize = 87;

/// The MCP tools of architecture §9, by family.
const MCP_TOOLS: &[(&str, McpFamily)] = &[
    ("status", McpFamily::Core),
    ("next", McpFamily::Core),
    ("slice", McpFamily::Core),
    ("slices", McpFamily::Core),
    ("brief_lint", McpFamily::Core),
    ("lane_plan", McpFamily::Core),
    ("lane_report", McpFamily::Core),
    ("gate_last", McpFamily::Core),
    ("queue_note", McpFamily::Core),
    ("review_packet", McpFamily::Review),
    ("review_digest", McpFamily::Review),
    ("decide", McpFamily::Review),
    ("questions", McpFamily::Owner),
    ("ask_add", McpFamily::Owner),
    ("owner_state", McpFamily::Owner),
    ("budget", McpFamily::Economy),
    ("quota", McpFamily::Economy),
    ("cost", McpFamily::Economy),
    ("recover", McpFamily::Recovery),
    ("doctor", McpFamily::Admin),
    ("merge_plan", McpFamily::Admin),
];

fn entries() -> Vec<OpEntry> {
    registry().iter().copied().collect()
}

fn unique<T: Ord + Clone + std::fmt::Debug>(what: &str, items: impl IntoIterator<Item = T>) {
    let mut seen = BTreeSet::new();
    let dups: Vec<T> = items.into_iter().filter(|i| !seen.insert(i.clone())).collect();
    assert!(dups.is_empty(), "duplicate {what}: {dups:?}");
}

#[test]
fn op_names_cli_paths_and_mcp_tools_are_unique() {
    let ops = entries();
    unique("op name", ops.iter().map(|e| e.name));
    unique("CLI path", ops.iter().map(|e| e.cli.to_vec()));
    unique("MCP tool", ops.iter().filter_map(|e| e.mcp.map(|m| m.tool)));
}

#[test]
fn op_count_matches_the_architecture() {
    assert_eq!(registry().len(), OPS_IN_ARCHITECTURE);
}

#[test]
fn every_data_contract_has_a_schema() {
    for e in entries() {
        assert!(
            schema::schema(e.data_contract).is_some(),
            "{}: no schema for {}",
            e.name,
            e.data_contract
        );
    }
}

#[test]
fn mcp_has_no_owner_ops() {
    for e in entries().iter().filter(|e| e.mcp.is_some()) {
        assert!(
            matches!(e.effect, Effect::Read | Effect::Ops),
            "{} is an MCP tool with effect {}",
            e.name,
            e.effect.as_str()
        );
    }
}

#[test]
fn mcp_tools_are_those_of_the_architecture() {
    let got: BTreeMap<&str, McpFamily> = entries()
        .iter()
        .filter_map(|e| e.mcp.map(|m| (m.tool, m.family)))
        .collect();
    let want: BTreeMap<&str, McpFamily> = MCP_TOOLS.iter().copied().collect();
    assert_eq!(got, want);
}

#[test]
fn mcp_roles_follow_the_gating_table() {
    let lane_tools = ["status", "slice", "slices", "brief_lint", "gate_last"];
    for e in entries() {
        let Some(m) = e.mcp else { continue };
        assert!(
            m.allows(Role::Orchestrator),
            "{}: the orchestrator may call every tool",
            m.tool
        );
        // Engine §7: `ask_add` is open to the engine steps' roles, which the PreToolUse hook lets through only in
        // an engine step's session. Digests get none; reviewers get no other.
        let asks = m.tool == "ask_add";
        for r in [Role::Reviewer, Role::BriefWriter] {
            assert_eq!(m.allows(r), asks, "{}: {} access", m.tool, r.as_str());
        }
        assert!(!m.allows(Role::Digest), "{}: digests get none", m.tool);
        assert_eq!(
            m.allows(Role::Lane),
            lane_tools.contains(&m.tool) || asks,
            "{}: lane access",
            m.tool
        );
        let scribe = lane_tools.contains(&m.tool) || m.tool == "queue_note";
        assert_eq!(m.allows(Role::Scribe), scribe, "{}: scribe access", m.tool);
    }
}

/// Specialists §9.3: the reads withheld from reviewers are registered Read ops with no MCP tool, so the hook's
/// name list cannot drift from the registry; and every Read op of the specialists' area (`specialist`, `proof`,
/// `evidence`) is withheld, so a later one cannot reach reviewers by being left off the list.
#[test]
fn reviewer_withheld_reads_are_registered_read_ops() {
    let ops = entries();
    for name in caster_hooks::REVIEWER_WITHHELD {
        let e = ops
            .iter()
            .find(|e| e.name == *name)
            .unwrap_or_else(|| panic!("{name} is withheld from reviewers but not registered"));
        assert_eq!(e.effect, Effect::Read, "{name}");
        assert!(e.mcp.is_none(), "{name} is an MCP tool");
    }
    for e in ops.iter().filter(|e| e.effect == Effect::Read) {
        let area = matches!(e.cli.first(), Some(&("specialist" | "proof" | "evidence")));
        assert_eq!(
            caster_hooks::REVIEWER_WITHHELD.contains(&e.name),
            area,
            "{}: withheld from reviewers exactly when it reads the specialists' area",
            e.name
        );
    }
}

/// R-REV-01 (SEC.b): no op's CLI path begins another's. The reviewer's allowlist takes the words after a listed op's
/// for that op's arguments, so caster-hooks leaves off a Read op whose path begins another op's; one such op would
/// quietly take a read away from reviewers.
#[test]
fn no_op_cli_path_begins_another() {
    let ops = entries();
    for e in &ops {
        for o in &ops {
            assert!(
                !(o.cli.len() > e.cli.len() && o.cli.starts_with(e.cli)),
                "`{}` begins `{}`",
                e.command_line(),
                o.command_line()
            );
        }
    }
}

#[test]
fn op_names_are_their_cli_paths_joined_with_dots() {
    for e in entries() {
        assert_eq!(e.name, e.cli.join("."), "{}", e.name);
        assert!(
            !e.about.is_empty() && e.about.chars().count() <= 100,
            "{}: about of {} chars",
            e.name,
            e.about.len()
        );
        assert!(
            e.data_contract.starts_with("caster.") && e.data_contract.ends_with("/1"),
            "{}",
            e.name
        );
    }
}

#[test]
fn families_register_in_the_architecture_order() {
    let names: Vec<&str> = entries().iter().map(|e| e.name).collect();
    let first = |n: &str| names.iter().position(|x| *x == n).unwrap();
    let order = [
        "init",
        "doctor",
        "status",
        "brief.new",
        "review.packet",
        "measure.cost",
        "engine.start",
    ];
    let positions: Vec<usize> = order.iter().map(|n| first(n)).collect();
    assert!(positions.windows(2).all(|w| w[0] < w[1]), "{order:?} at {positions:?}");
}

#[test]
fn caster_up_is_an_unknown_command() {
    let reg = registry();
    assert!(reg.iter().all(|op| op.name != "up" && op.cli != ["up"]));
    let err = reg
        .run_json(&fakes::ctx(Path::new(".")), "up", serde_json::json!({}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage);
    assert!(err.message.contains("unknown op"), "{err}");
}

#[test]
fn caster_executor_and_caster_run_are_unknown_commands() {
    let reg = registry();
    assert!(
        reg.iter()
            .all(|op| !op.name.starts_with("executor.") && op.name != "run")
    );
    let ctx = fakes::ctx(Path::new("."));
    for name in [
        "executor.list",
        "executor.runs",
        "executor.clone",
        "executor.install",
        "executor.smoke",
        "executor.fetch",
        "run",
    ] {
        let err = reg.run_json(&ctx, name, serde_json::json!({})).unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage, "{name}");
        assert!(err.message.contains("unknown op"), "{name}: {err}");
    }
}

#[test]
fn every_catalog_contract_is_served_by_an_op() {
    let served: BTreeSet<&str> = entries().iter().map(|e| e.data_contract).collect();
    // Contracts that are not an op's own: the envelope, the error, the ledger line, the review record, a
    // specialist's exam (a file caster reads, docs/design/specialists.md §3.3), a proof step's receipt (the ledger
    // line `proof.ran` the engine writes, §7.3), the card form of `status` (its default and `--card` output, which the
    // envelope names), and the two adapter-level outputs (`--help` and `completions` under `--json`), and the session
    // feed, which no op serves until D4.
    let not_ops = [
        "caster/1",
        "caster.error/1",
        "caster.ledger/1",
        "caster.review/1",
        "caster.exam/1",
        "caster.receipt/1",
        "caster.status.card/1",
        "caster.help/1",
        "caster.completions/1",
        "caster.session.feed/1",
    ];
    for name in schema::contract_names() {
        assert!(
            served.contains(name) || not_ops.contains(&name),
            "{name} is served by no op"
        );
    }
}

#[test]
fn op_output_schemas_are_their_data_contracts() {
    for e in entries() {
        let output = (e.output_schema)();
        if e.name == "status" {
            // `--card` or `--full`: the card or the snapshot.
            let text = serde_json::to_string(&output).unwrap();
            assert!(text.contains("StatusCard") && text.contains("StatusSnapshot"), "{text}");
            continue;
        }
        assert_eq!(output, schema::schema(e.data_contract).unwrap(), "{}", e.name);
    }
}

#[test]
fn op_input_schemas_are_objects() {
    for e in entries() {
        let input = serde_json::to_value((e.input_schema)()).unwrap();
        assert_eq!(input["type"], "object", "{}: {input}", e.name);
    }
}

#[test]
fn every_op_builds_a_clap_command() {
    for e in entries() {
        (e.augment)(caster_op::clap::Command::new(e.name)).debug_assert();
    }
}

#[test]
fn owner_ops_are_refused_before_their_body_without_the_owner_capability() {
    let reg = registry();
    let ctx = fakes::ctx(Path::new("."));
    let owner_ops: Vec<&str> = reg
        .iter()
        .filter(|e| e.effect == Effect::Owner)
        .map(|e| e.name)
        .collect();
    assert_eq!(
        owner_ops,
        [
            "specialist.hire",
            "ask.answer",
            "ask.release",
            "hold",
            "go",
            "signoff",
            "allow-protected",
            "attest-private",
            "request",
            "cancel",
            "charter.open",
            "baseline.accept",
            "machine",
            "engine.start",
            "engine.stop"
        ]
    );
    for name in owner_ops {
        let err = reg.run_json(&ctx, name, serde_json::json!({})).unwrap_err();
        assert_eq!(err.code, ErrorCode::OwnerOnly, "{name}");
    }
}

/// Specialists §5.1, R-OWN-01: `request` and `cancel` are owner acts, refused before their body under every agent
/// marker (an engine step's, the engine's own, an agent shell's, Claude Code's) even on a terminal, and kept off
/// MCP.
#[test]
fn request_ops_refuse_agent_env() {
    let reg = registry();
    let calls = [
        (
            "request",
            serde_json::json!({"to": ["head"], "text": "plan the next milestone"}),
        ),
        ("cancel", serde_json::json!({"request": "R1"})),
    ];
    for (name, _) in &calls {
        let e = reg.iter().find(|e| e.name == *name).expect("registered");
        assert_eq!((e.effect, e.mcp.is_none()), (Effect::Owner, true), "{name}");
    }
    for vars in [
        &[
            ("CASTER_ENGINE", "1"),
            ("CASTER_ENGINE_STEP", "20261121-0004-plan"),
            ("CASTER_ROLE", "planner"),
            ("CLAUDECODE", "1"),
        ][..],
        &[("CASTER_ENGINE", "1")][..],
        &[("CASTER_AGENT_SHELL", "1")][..],
        &[("CLAUDECODE", "1")][..],
    ] {
        let mut ctx = fakes::ctx(Path::new("."));
        ctx.env = EnvFacts::from_vars(
            vars.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
            true,
            true,
        );
        ctx.caps = Capabilities::compute(&ctx.env, &ctx.cwd, &ctx.user);
        assert!(!ctx.caps.owner_act, "{vars:?}");
        for (name, input) in &calls {
            let err = reg.run_json(&ctx, name, input.clone()).unwrap_err();
            assert_eq!(err.code, ErrorCode::OwnerOnly, "{name} {vars:?}: {err:?}");
        }
    }
}

/// Specialists §9.3, R-OWN-01: `charter open` is an owner act, refused before its body under every agent marker (an
/// engine step's, the engine's own, an agent shell's, Claude Code's) even on a terminal, and kept off MCP; the
/// public `slice new` refuses a charter ID even in the owner's own shell, so no other op opens one.
#[test]
fn charter_open_refused_in_agent_env() {
    let reg = registry();
    let input = serde_json::json!({"specialist": "alpha", "goal": "tighten the canon", "commit": true});
    let e = reg.iter().find(|e| e.name == "charter.open").expect("registered");
    assert_eq!(
        (e.effect, e.mcp.is_none(), e.cli),
        (Effect::Owner, true, &["charter", "open"][..])
    );
    // A role hint alone leaves the owner capability (it is no agent marker), so the op's body refuses it.
    for (vars, code) in [
        (
            &[
                ("CASTER_ENGINE", "1"),
                ("CASTER_ENGINE_STEP", "20261121-0004-plan"),
                ("CASTER_ROLE", "planner"),
                ("CLAUDECODE", "1"),
            ][..],
            ErrorCode::OwnerOnly,
        ),
        (&[("CASTER_ENGINE", "1")][..], ErrorCode::OwnerOnly),
        (&[("CASTER_AGENT_SHELL", "1")][..], ErrorCode::OwnerOnly),
        (&[("CLAUDECODE", "1")][..], ErrorCode::OwnerOnly),
        (&[("CASTER_ROLE", "lane")][..], ErrorCode::PolicyDenied),
    ] {
        let mut ctx = fakes::ctx(Path::new("."));
        ctx.env = EnvFacts::from_vars(
            vars.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
            true,
            true,
        );
        ctx.caps = Capabilities::compute(&ctx.env, &ctx.cwd, &ctx.user);
        let err = reg.run_json(&ctx, "charter.open", input.clone()).unwrap_err();
        assert_eq!(err.code, code, "{vars:?}: {err:?}");
    }
}

/// Specialists §6.1, R-OWN-01: `specialist hire` is an owner act, refused before its body under every agent marker
/// (an engine step's, the engine's own, an agent shell's, Claude Code's) even on a terminal, from the desktop app's
/// surface without its owner check, and kept off MCP.
#[test]
fn hire_refuses_agent_env_and_non_owner_surface() {
    let reg = registry();
    let input = serde_json::json!({"id": "alpha", "from": "build/hire/alpha"});
    let e = reg.iter().find(|e| e.name == "specialist.hire").expect("registered");
    assert_eq!(
        (e.effect, e.mcp.is_none(), e.cli),
        (Effect::Owner, true, &["specialist", "hire"][..])
    );
    // A role hint alone leaves the owner capability (it is no agent marker), so the op's body refuses it.
    for (vars, code) in [
        (
            &[
                ("CASTER_ENGINE", "1"),
                ("CASTER_ENGINE_STEP", "20261121-0004-plan"),
                ("CASTER_ROLE", "planner"),
                ("CLAUDECODE", "1"),
            ][..],
            ErrorCode::OwnerOnly,
        ),
        (&[("CASTER_ENGINE", "1")][..], ErrorCode::OwnerOnly),
        (&[("CASTER_AGENT_SHELL", "1")][..], ErrorCode::OwnerOnly),
        (&[("CLAUDECODE", "1")][..], ErrorCode::OwnerOnly),
        (&[("CASTER_ROLE", "lane")][..], ErrorCode::PolicyDenied),
    ] {
        let mut ctx = fakes::ctx(Path::new("."));
        ctx.env = EnvFacts::from_vars(
            vars.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
            true,
            true,
        );
        ctx.caps = Capabilities::compute(&ctx.env, &ctx.cwd, &ctx.user);
        let err = reg.run_json(&ctx, "specialist.hire", input.clone()).unwrap_err();
        assert_eq!(err.code, code, "{vars:?}: {err:?}");
    }
    // The desktop app's surface without its owner check (the ancestor walk not run) has no owner capability.
    let mut ctx = fakes::ctx(Path::new("."));
    ctx.surface = caster_op::Surface::App;
    ctx.env = EnvFacts::from_vars(Default::default(), false, false);
    ctx.caps = Capabilities::compute_desktop(&ctx.env, &ctx.cwd, &ctx.user);
    let err = reg.run_json(&ctx, "specialist.hire", input).unwrap_err();
    assert_eq!(err.code, ErrorCode::OwnerOnly, "{err:?}");
}

#[test]
fn machine_and_remote_ops_are_refused_before_their_body_in_a_sandbox() {
    let reg = registry();
    let mut ctx = fakes::ctx(Path::new("."));
    ctx.env = EnvFacts::from_vars([("CASTER_SANDBOX".to_string(), "1".to_string())].into(), true, true);
    ctx.caps = Capabilities::compute(&ctx.env, &ctx.cwd, &ctx.user);
    let confined: Vec<&str> = reg
        .iter()
        .filter(|e| matches!(e.effect, Effect::Machine | Effect::Remote))
        .map(|e| e.name)
        .collect();
    assert_eq!(confined, ["setup", "uninstall", "rollback", "push"]);
    for name in confined {
        let err = reg.run_json(&ctx, name, serde_json::json!({})).unwrap_err();
        assert_eq!(err.code, ErrorCode::CapabilityDenied, "{name}");
    }
}

/// Engine §5 (E3): the ops that write review, decision, plan or lane-report state refuse an agent's environment (an
/// engine step's, a subagent role's) before their body; the orchestrator's session and the engine pass that check
/// (and fail here only for want of a project). The engine applies its steps' outputs in its own process.
#[test]
fn review_decision_plan_and_report_writes_refuse_an_agents_environment() {
    let reg = registry();
    let writes = [
        (
            "review.record",
            serde_json::json!({"id": "G1-S1", "file": "review.json"}),
        ),
        (
            "review.decide",
            serde_json::json!({"id": "G1-S1", "n": 1, "decision": "fix", "reason": "x"}),
        ),
        ("slice.new", serde_json::json!({"id": "G1-S9", "title": "x"})),
        ("lane.report", serde_json::json!({"id": "G1-S1", "file": "report.md"})),
        ("brief.new", serde_json::json!({"id": "G1-S1"})),
        ("brief.commit", serde_json::json!({"ids": ["G1-S1"], "summary": "x"})),
        // E5a: the adoption's commit is the owner's, or the app's on the owner's confirm.
        ("adopt.commit", serde_json::json!({})),
    ];
    let ctx_with = |vars: &[(&str, &str)]| {
        let mut ctx = fakes::ctx(Path::new("."));
        ctx.env = EnvFacts::from_vars(
            vars.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
            false,
            false,
        );
        ctx.caps = Capabilities::all();
        ctx
    };
    for vars in [
        &[
            ("CASTER_ENGINE_STEP", "20261121-0004-fix-G1-S1"),
            ("CASTER_ROLE", "fixer"),
        ][..],
        &[("CASTER_STEP_TOKEN", "nonce")][..],
        &[("CASTER_ROLE", "lane")][..],
    ] {
        let ctx = ctx_with(vars);
        for (name, input) in &writes {
            let err = reg.run_json(&ctx, name, input.clone()).unwrap_err();
            assert_eq!(err.code, ErrorCode::PolicyDenied, "{name} {vars:?}: {err:?}");
        }
    }
    for vars in [
        &[
            ("CASTER_ROLE", "orchestrator"),
            ("CLAUDECODE", "1"),
            ("CASTER_AGENT_SHELL", "1"),
        ][..],
        &[("CASTER_ENGINE", "1")][..],
    ] {
        let ctx = ctx_with(vars);
        for (name, input) in &writes {
            let err = reg.run_json(&ctx, name, input.clone()).unwrap_err();
            assert_ne!(err.code, ErrorCode::PolicyDenied, "{name} {vars:?}: {err:?}");
        }
    }
}

#[test]
fn mcp_tools_require_the_arguments_their_ops_cannot_run_without() {
    let list = caster_mcp::tool_list(&registry(), &caster_mcp::ServeOpts::default());
    let required = |name: &str| -> Vec<String> {
        let t = list["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("no tool {name}"));
        t["inputSchema"]["required"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect())
            .unwrap_or_default()
    };
    assert_eq!(required("decide"), vec!["id", "n", "decision"]);
    assert_eq!(required("lane_plan"), vec!["id"]);
    assert_eq!(required("queue_note"), vec!["text"]);
    assert!(required("status").is_empty());
    assert!(required("slices").is_empty());
}

#[test]
fn status_refuses_card_and_full_together_from_json_as_from_the_command_line() {
    let ctx = fakes::ctx(Path::new("."));
    let e = registry()
        .run_json(&ctx, "status", serde_json::json!({"card": true, "full": true}))
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{}", e.message);
}
