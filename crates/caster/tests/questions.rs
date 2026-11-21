//! Owner questions in the engine (brief E2, docs/design/engine.md §7): a question asked from an engine step's
//! session records that step, taken from the session's registration and never from an argument; `ask release` is
//! an owner act (`Effect::Owner`), refused wherever owner acts are, `CASTER_ENGINE` included.
//!
//! The contexts are built in-process from explicit environment facts (`caster::context_in`), so the terminals and
//! markers are the test's, never the runner's. The MCP server runs in-process on byte buffers.

mod common;

use caster::registry;
use caster_contracts::ErrorCode;
use caster_contracts::engine::{StepKind, StepRecord, StepState};
use caster_contracts::ledger::Role;
use caster_hooks::files::{SessionsFile, StepToken};
use caster_op::{Ctx, Effect, EnvFacts, check_effect};
use caster_testkit::FixtureRepo;
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const STEP: &str = "20261120-0002-build-G1-S1";

/// The world's environment plus `extra`, with terminals on stdin and stdout when `tty`.
fn facts(w: &World, extra: &[(&str, &str)], tty: bool) -> EnvFacts {
    let mut vars: BTreeMap<String, String> = w
        .base_env()
        .into_iter()
        .map(|(k, v)| (k, v.to_string_lossy().into_owned()))
        .collect();
    for (k, v) in extra {
        vars.insert((*k).to_string(), (*v).to_string());
    }
    EnvFacts::from_vars(vars, tty, tty)
}

fn ctx(w: &World, extra: &[(&str, &str)], tty: bool) -> Ctx {
    caster::context_in(w.root(), facts(w, extra, tty)).unwrap()
}

fn adopted() -> World {
    let cfg = format!("schema = 1\n\n[project]\nid = \"{PROJECT}\"\n\n[gate]\nverify = \"{VERIFY}\"\n");
    let repo = FixtureRepo::new("main");
    repo.write("README.md", "# demo\n");
    repo.git(&["add", "--", "README.md"]);
    World::new(repo.commit("Add the README", &[]).config(&cfg).push())
}

/// The registration the SessionStart hook writes when a step token registers `session` for `step`.
fn register(w: &World, session: &str, step: &str, role: Role) {
    let now = ctx(w, &[], false).now();
    let path = w.ops().join("sessions.json");
    let mut file: SessionsFile = caster_io::opsfs::read_json(&path).unwrap_or_default();
    let token = StepToken::for_start(step, role, "G1-S1", &fwd(w.root()), session, now);
    assert!(file.register_step(session, &token, now));
    caster_io::opsfs::write_json(&path, &file).unwrap();
}

/// Serves MCP for `c` over `lines` (JSON-RPC requests); the responses by id.
fn mcp(c: Ctx, lines: &[Value]) -> BTreeMap<u64, Value> {
    let mut input = String::new();
    for l in lines {
        input.push_str(&l.to_string());
        input.push('\n');
    }
    let mut out: Vec<u8> = Vec::new();
    caster_mcp::serve(
        &registry(),
        c,
        caster_mcp::ServeOpts::default(),
        input.as_bytes(),
        &mut out,
    )
    .unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| Some((v["id"].as_u64()?, v)))
        .collect()
}

fn call(id: u64, tool: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": tool, "arguments": arguments}})
}

fn questions(w: &World) -> Vec<Value> {
    registry()
        .run_json(&ctx(w, &[], false), "ask.list", json!({}))
        .unwrap()
        .json["questions"]
        .as_array()
        .unwrap()
        .clone()
}

/// Engine §7: the question records the asking step from its session's registration. The MCP tool takes no `step`
/// argument; a session naming a step no token registered is refused; a session outside the engine records none.
#[test]
fn an_engine_step_question_records_its_step() {
    let w = adopted();
    register(&w, "headless-lane", STEP, Role::Lane);
    let ask = json!({
        "title": "Greeting", "question": "Which greeting?", "options": ["a=hello", "b=hi"], "default": "a",
        "blocks": ["G1-S2"]
    });

    // The MCP server of the step's session, which Claude Code started with the session's environment.
    let step_session = ctx(&w, &[("CASTER_ENGINE_STEP", STEP), ("CASTER_ROLE", "lane")], false);
    let mut forged = ask.clone();
    forged["step"] = json!("20261120-0009-review-G1-S9");
    let out = mcp(
        step_session,
        &[call(1, "ask_add", ask.clone()), call(2, "ask_add", forged)],
    );
    assert_eq!(out[&1]["result"]["isError"], false, "{:#}", out[&1]);
    assert_eq!(out[&1]["result"]["structuredContent"]["n"], 1);
    assert_eq!(
        out[&2]["error"]["code"], -32602,
        "no argument names the step: {:#}",
        out[&2]
    );
    assert!(
        out[&2]["error"]["message"].as_str().unwrap().contains("`step`"),
        "{:#}",
        out[&2]
    );

    let qs = questions(&w);
    assert_eq!(qs.len(), 1, "{qs:#?}");
    assert_eq!(qs[0]["step"], STEP);
    assert_eq!(qs[0]["blocks"], json!(["G1-S2"]));
    let path = out[&1]["result"]["structuredContent"]["path"]
        .as_str()
        .unwrap()
        .to_string();
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(file.contains(&format!("**Step:** {STEP}")), "{file}");
    let added: Vec<Value> = w.ledger().into_iter().filter(|l| l["kind"] == "ask.added").collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0]["step"], STEP);
    assert_eq!(added[0]["src"]["role"], "lane", "{:#}", added[0]);

    // A step no token registered: refused, nothing written.
    let unregistered = ctx(&w, &[("CASTER_ENGINE_STEP", "20261120-0007-build-G1-S7")], false);
    let err = registry().run_json(&unregistered, "ask.add", ask.clone()).unwrap_err();
    assert_eq!(err.code, ErrorCode::CapabilityDenied, "{}", err.message);
    assert_eq!(questions(&w).len(), 1);

    // Outside the engine: no step, as before.
    let plain = registry().run_json(&ctx(&w, &[], false), "ask.add", ask).unwrap();
    assert_eq!(plain.json["n"], 2);
    let qs = questions(&w);
    let second = qs.iter().find(|q| q["n"] == 2).unwrap();
    assert!(second.get("step").is_none(), "{second:#}");
}

/// A waiting step's record, as the engine writes it.
fn waiting_step(w: &World) {
    let mut rec = StepRecord::default();
    rec.step = STEP.into();
    rec.kind = StepKind::Build;
    rec.slice = Some("G1-S1".into());
    rec.attempt = 1;
    rec.state = StepState::WaitingOwner;
    rec.questions = vec!["Q1".into()];
    let path = caster_state::engine::step_path(&w.ops(), STEP);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    caster_io::opsfs::write_json(&path, &rec).unwrap();
}

/// Engine §7: `ask release` is an owner act. It is refused under `CASTER_ENGINE`, in an agent's shell and without
/// a terminal, its command line is one the hooks deny to agents, and the owner's terminal records
/// `owner.act {act: release}` with the waiting steps named.
#[test]
fn release_is_an_owner_act() {
    let w = adopted();
    waiting_step(&w);
    let reg = registry();
    let e = reg.get("ask.release").expect("ask release is registered");
    assert_eq!(e.effect, Effect::Owner);
    assert!(e.mcp.is_none(), "no MCP tool acts for the owner");
    assert_eq!(e.cli, ["ask", "release"]);
    // The PreToolUse hook denies the command line to agents too (R-OWN-01).
    assert!(caster_hooks::OWNER_COMMANDS.contains(&&["caster", "ask", "release"][..]));

    for (extra, tty) in [
        (vec![("CASTER_ENGINE", "1")], true),
        (vec![("CLAUDECODE", "1")], true),
        (vec![("CASTER_AGENT_SHELL", "1")], true),
        (vec![], false),
    ] {
        let c = ctx(&w, &extra, tty);
        assert!(!c.caps.owner_act, "{extra:?}");
        assert_eq!(
            check_effect(&c, e.cli, e.effect).unwrap_err().code,
            ErrorCode::OwnerOnly
        );
        let err = registry().run_json(&c, "ask.release", json!({})).unwrap_err();
        assert_eq!(err.code, ErrorCode::OwnerOnly, "{extra:?}: {}", err.message);
    }
    assert!(
        !w.kinds().iter().any(|k| k == "owner.act"),
        "a refused release records nothing"
    );

    let owner = ctx(&w, &[], true);
    assert!(owner.caps.owner_act);
    let out = registry().run_json(&owner, "ask.release", json!({})).unwrap();
    assert_eq!(out.json["recorded"], true);
    assert_eq!(out.json["act"]["act"], "release");
    assert_eq!(out.json["steps"], json!([STEP]));
    assert!(out.text.contains(STEP), "{}", out.text);
    let acts: Vec<Value> = w.ledger().into_iter().filter(|l| l["kind"] == "owner.act").collect();
    assert_eq!(acts.len(), 1);
    assert_eq!(acts[0]["act"], "release");
    assert!(acts[0]["provenance"]["tty"].is_object(), "{:#}", acts[0]);
}
