//! The failure policy (architecture §10.4) and the in-process latency of PreToolUse.

mod common;

use caster_contracts::hook::{HookEvent, HookInput, HookOutput, PermissionDecision};
use caster_contracts::state::Stage;
use caster_op::EnvFacts;
use common::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The lane prompt `caster lane plan` writes.
fn lane_prompt() -> String {
    format!("Slice {ID}. Brief docs/process/briefs/{ID}.md (sha 3f2a91c0). Base 4be1c07. Picks: none.")
}

#[test]
fn hook_panic_denies_for_subagents_and_degrades_for_the_orchestrator() {
    let w = World::new();
    // A stale snapshot makes the lane launch check call the injected card, which panics.
    std::fs::remove_file(w.ops.join("snapshot.json")).unwrap();
    w.set_card(CardMode::Panic);
    let launch = json!({"subagent_type": "caster:lane", "prompt": lane_prompt()});

    // The orchestrator: no decision (the tool call goes on to the user's own permissions) and a systemMessage.
    let out = w.pre(&w.orchestrator(), "Agent", launch.clone());
    assert_eq!(decision(&out), None, "{out:?}");
    let m = out.system_message.clone().unwrap_or_default();
    assert!(
        m.starts_with("caster guard degraded: internal error: injected card panic"),
        "{m}"
    );
    // An interactive session too.
    let out = w.pre(&w.interactive(), "Agent", launch.clone());
    assert_eq!(decision(&out), None, "{out:?}");
    assert!(out.system_message.is_some());

    // A lane, any caster agent and any other subagent: a deny with a generic reason.
    for who in [
        w.lane_agent(),
        w.agent("merger", w.root()),
        Who::agent("a-x-01", "general-purpose", &w.lane),
    ] {
        let out = w.pre(&who, "Agent", launch.clone());
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
        let r = reason(&out);
        assert!(
            r.contains("caster could not check this tool call") && r.contains("hooks.log"),
            "{r}"
        );
        assert!(!r.contains("injected"), "the reason is generic: {r}");
    }

    // Every failure is logged, as one line without the payload.
    let log = w.hooks_log();
    assert_eq!(log.lines().count(), 5, "{log}");
    assert!(
        log.lines()
            .all(|l| l.contains(" pre-tool-use ") && l.contains("injected card panic")),
        "{log}"
    );
    assert!(log.contains(" lane ") && log.contains(" orchestrator "), "{log}");
    assert!(!log.contains("Slice G1-S1"), "no payload in hooks.log: {log}");

    // Other events answer with a systemMessage only.
    let out = w.run(HookEvent::SessionStart, &w.orchestrator(), json!({"source": "resume"}));
    assert!(out.hook_specific_output.is_none() && out.decision.is_none(), "{out:?}");
    assert!(
        out.system_message
            .unwrap_or_default()
            .starts_with("caster guard degraded:")
    );
}

/// The environment facts a hook captured, with `CASTER_ENGINE_STEP` when `step` is given.
fn facts(step: Option<&str>) -> EnvFacts {
    let vars: BTreeMap<String, String> = step
        .map(|s| ("CASTER_ENGINE_STEP".to_string(), s.to_string()))
        .into_iter()
        .collect();
    EnvFacts::from_vars(vars, false, false)
}

fn bash_input(agent: Option<&str>) -> HookInput {
    let mut v = json!({"session_id": "s", "tool_name": "Bash", "tool_input": {"command": "ls"}});
    if let Some(a) = agent {
        v["agent_id"] = json!(a);
    }
    serde_json::from_value(v).unwrap()
}

#[test]
fn hook_failure_without_a_context_follows_the_input() {
    let input = bash_input;
    let plain = facts(None);
    // An agent whose role was never resolved is denied; a session without an agent gets the message.
    let out = caster_hooks::on_failure(
        HookEvent::PreToolUse,
        &input(Some("a1")),
        None,
        &plain,
        "no context (IO)",
    );
    assert_eq!(decision(&out), Some(PermissionDecision::Deny));
    assert_eq!(
        out.system_message.as_deref(),
        Some("caster guard degraded: no context (IO)")
    );
    let out = caster_hooks::on_failure(HookEvent::PreToolUse, &input(None), None, &plain, "no context (IO)");
    assert_eq!(decision(&out), None);
    assert_eq!(
        out.system_message.as_deref(),
        Some("caster guard degraded: no context (IO)")
    );
    let out = caster_hooks::on_failure(HookEvent::SubagentStop, &input(Some("a1")), None, &plain, "x");
    assert_eq!(decision(&out), None);
    assert!(out.decision.is_none());
    // A reason that carries a secret is redacted before it is shown or logged.
    let token = format!("{}_{}", "ghp", "Zq7".repeat(12));
    let out = caster_hooks::on_failure(
        HookEvent::PreToolUse,
        &input(None),
        None,
        &plain,
        &format!("bad {token}"),
    );
    assert!(!out.system_message.unwrap_or_default().contains(&token));
}

/// Engine §5: an engine step's session never falls back to the interactive default. Without a context, with a
/// context whose handler panics, and outside any project, its tool calls are denied and nothing else is granted.
#[test]
fn an_engine_step_is_denied_on_the_failure_paths_and_outside_a_project() {
    let w = World::new();
    let step = facts(Some("build"));

    // No context (the hook could not build one, or stdin was not JSON): a deny, as for a subagent.
    let out = caster_hooks::on_failure(HookEvent::PreToolUse, &bash_input(None), None, &step, "no context (IO)");
    assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
    assert!(reason(&out).contains("caster could not check this tool call"));
    let out = caster_hooks::on_failure(HookEvent::SessionStart, &HookInput::default(), None, &step, "x");
    assert!(out.hook_specific_output.is_none() && out.decision.is_none(), "{out:?}");
    assert_eq!(out.system_message.as_deref(), Some("caster guard degraded: x"));
    // A blank step is no step.
    let out = caster_hooks::on_failure(HookEvent::PreToolUse, &bash_input(None), None, &facts(Some(" ")), "x");
    assert_eq!(decision(&out), None, "{out:?}");

    // A handler panic in an engine step's session: denied, where the same session without the step is not.
    std::fs::remove_file(w.ops.join("snapshot.json")).unwrap();
    w.set_card(CardMode::Panic);
    let launch = json!({"subagent_type": "caster:lane", "prompt": lane_prompt()});
    let engine = Who::session("headless-1", w.root()).with_env("CASTER_ENGINE_STEP", "build");
    let out = w.pre(&engine, "Agent", launch.clone());
    assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
    assert!(w.hooks_log().contains("injected card panic"));

    // Outside any project: no role can be resolved, so an engine step's tool call is denied; the other events
    // and a plain session answer nothing.
    let outside = w.scratch().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let ctx = w.ctx_at(&outside, &[("CASTER_ENGINE_STEP", "build")]);
    assert!(ctx.project.is_none(), "the scratch dir is not a project");
    let who = Who::session("headless-2", &outside);
    let out = w.run_with(
        HookEvent::PreToolUse,
        &ctx,
        who.input(
            HookEvent::PreToolUse,
            json!({"tool_name": "Read", "tool_input": {"file_path": "x"}}),
        ),
    );
    assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
    assert!(reason(&out).contains("no project for this engine step"), "{out:?}");
    let out = w.run_with(
        HookEvent::SessionStart,
        &ctx,
        who.input(HookEvent::SessionStart, json!({"source": "startup"})),
    );
    assert_eq!(out, HookOutput::default());
    let plain = w.ctx_at(&outside, &[]);
    let out = w.run_with(
        HookEvent::PreToolUse,
        &plain,
        who.input(
            HookEvent::PreToolUse,
            json!({"tool_name": "Read", "tool_input": {"file_path": "x"}}),
        ),
    );
    assert_eq!(out, HookOutput::default());
}

/// One PreToolUse invocation of the benchmark: who calls, and the tool input.
struct Call {
    lane: bool,
    tool: &'static str,
    input: serde_json::Value,
}

/// 200 invocations across the rules' paths: lanes and the orchestrator, commands that pass and commands that are
/// denied, and writes.
fn bench_calls(w: &World) -> Vec<Call> {
    let commands = [
        "cargo test -p parser && git status --short",
        "git commit -m \"fix: handle --no-verify in messages\"",
        "sh -c 'git push origin main'",
        "grep -rn TODO src | head -20",
        "echo done > build/G1-S1/out.txt",
    ];
    (0..200)
        .map(|i| {
            let lane = i % 4 != 3;
            if i % 10 == 9 {
                let path = if lane {
                    w.at_lane("src/x.rs")
                } else {
                    w.at_root("src/x.rs")
                };
                Call {
                    lane,
                    tool: "Write",
                    input: json!({"file_path": path, "content": "x"}),
                }
            } else {
                Call {
                    lane,
                    tool: "Bash",
                    input: json!({"command": commands[i % commands.len()]}),
                }
            }
        })
        .collect()
}

/// The 95th percentile of 200 samples.
fn p95(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[189]
}

/// Runs the benchmark: per invocation, the whole handler's time and the part of it spent inside the policy
/// engine's checks (timed by the handler itself, on the same call).
fn bench(w: &World) -> (Vec<Duration>, Vec<Duration>) {
    let lane = w.lane_agent();
    let orch = w.orchestrator();
    // One context per process, as the binary builds it.
    let lane_ctx = w.ctx_at(&lane.cwd, &[]);
    let orch_ctx = w.ctx_at(&orch.cwd, &[]);
    // Warm the caches the first call fills (regex compilation, the relay markers).
    let warm = lane.input(
        HookEvent::PreToolUse,
        json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
    );
    w.run_with(HookEvent::PreToolUse, &lane_ctx, warm);
    let mut totals = Vec::with_capacity(200);
    let mut engine = Vec::with_capacity(200);
    for call in bench_calls(w) {
        let (who, ctx) = if call.lane {
            (&lane, &lane_ctx)
        } else {
            (&orch, &orch_ctx)
        };
        let input = who.input(
            HookEvent::PreToolUse,
            json!({"tool_name": call.tool, "tool_input": call.input}),
        );
        caster_hooks::take_engine_time();
        let start = Instant::now();
        let out = w.run_with(HookEvent::PreToolUse, ctx, input);
        totals.push(start.elapsed());
        let e = caster_hooks::take_engine_time();
        assert!(e > Duration::ZERO, "every call runs the policy engine: {}", call.tool);
        engine.push(e);
        assert!(out.system_message.is_none(), "{out:?}");
    }
    (totals, engine)
}

/// The hook's own share of a PreToolUse call (role resolution, the trusted spec, the ops-dir reads, the answer)
/// stays under the 10 ms in-process budget of architecture §10.4. The handler times its own policy engine checks,
/// so the hook's share of each call is that call's total minus the engine time inside it, and the assertion is on
/// the 95th percentile of those per-call shares. The engine keeps its compiled glob sets, so the test below holds
/// the whole call to the same budget.
#[test]
fn hook_pre_tool_use_overhead_p95_under_10_ms() {
    let w = World::new();
    w.record_lanes();
    w.write_snapshot(&snapshot(&[(ID, Stage::Briefed)]));
    let (totals, engine) = bench(&w);
    let shares: Vec<Duration> = totals.iter().zip(&engine).map(|(t, e)| t.saturating_sub(*e)).collect();
    let (pt, pe, share) = (p95(totals), p95(engine), p95(shares));
    println!("PreToolUse in-process p95: total {pt:?}, policy engine {pe:?}, hook share {share:?}");
    assert!(
        share < Duration::from_millis(10),
        "p95 of the hook's per-call share {share:?} (total p95 {pt:?}, engine p95 {pe:?})"
    );
}

/// The whole PreToolUse call under 10 ms at p95 (architecture §10.4, build plan A4): the policy engine compiles
/// the protected and secret pattern sets once per spec and process.
#[test]
fn hook_pre_tool_use_in_process_p95_under_10_ms() {
    let w = World::new();
    w.record_lanes();
    w.write_snapshot(&snapshot(&[(ID, Stage::Briefed)]));
    let (totals, _) = bench(&w);
    let pt = p95(totals);
    assert!(pt < Duration::from_millis(10), "p95 {pt:?}");
}
