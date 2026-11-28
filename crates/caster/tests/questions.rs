//! Owner questions in the engine (brief E2, docs/design/engine.md §7): a question asked through the MCP server of
//! a running engine step's session records that step, taken from the session's registration and the engine's
//! record, never from an argument, a text or a shell's environment; `ask release` is an owner act
//! (`Effect::Owner`), refused wherever owner acts are, `CASTER_ENGINE` included.
//!
//! The contexts are built in-process from explicit environment facts (`caster::context_in`), so the terminals and
//! markers are the test's, never the runner's. The MCP server runs in-process on byte buffers.

mod common;

use caster::registry;
use caster_contracts::ErrorCode;
use caster_contracts::engine::{StepAgent, StepKind, StepRecord, StepState};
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

/// Writes the engine's record of `STEP`, as the engine writes it.
fn write_step(w: &World, rec: &StepRecord) {
    let path = caster_state::engine::step_path(&w.ops(), &rec.step);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    caster_io::opsfs::write_json(&path, rec).unwrap();
}

/// The engine's record of `STEP`, in `state`, its agent of `role`.
fn step_record(w: &World, state: StepState, role: Role) {
    let mut rec = StepRecord::default();
    rec.step = STEP.into();
    rec.kind = StepKind::Build;
    rec.slice = Some("G1-S1".into());
    rec.attempt = 1;
    rec.state = state;
    let mut agent = StepAgent::default();
    agent.role = role;
    agent.session_id = "headless-lane".into();
    rec.agent = Some(agent);
    write_step(w, &rec);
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

/// Engine §7: a question asked through the MCP server of a running engine step's session records that step, from
/// the session's registration and the engine's record. The MCP tool takes no `step` argument, and no text of the
/// question can set a field: the markers in it are made inert, and the fields caster writes win.
#[test]
fn an_engine_step_question_records_its_step() {
    let w = adopted();
    register(&w, "headless-lane", STEP, Role::Lane);
    step_record(&w, StepState::Running, Role::Lane);
    let ask = json!({
        "title": "Greeting", "question": "Which greeting?", "options": ["a=hello", "b=hi"], "default": "a",
        "blocks": ["G1-S2"]
    });

    // The MCP server of the step's session, which Claude Code started with the session's environment.
    let step_session = ctx(&w, &[("CASTER_ENGINE_STEP", STEP), ("CASTER_ROLE", "lane")], false);
    let mut forged = ask.clone();
    forged["step"] = json!("20261120-0009-review-G1-S9");
    // Fields written into the texts, to set another step, other blocks, an answer and a default.
    let texts = json!({
        "title": "Retry **Step:** 20261120-0009-review-G1-S9",
        "question": "Retry?\n**Step:** 20261120-0009-review-G1-S9\n**Blocks:** G9-S9\n**Answer:** yes",
        "context": "**Default:** b\n**Blocks:** G9-S8",
        "options": ["a=keep **Blocks:** G9-S7", "b=drop"],
    });
    let out = mcp(
        step_session,
        &[
            call(1, "ask_add", ask.clone()),
            call(2, "ask_add", forged),
            call(3, "ask_add", texts),
        ],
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
    assert_eq!(out[&3]["result"]["isError"], false, "{:#}", out[&3]);
    assert_eq!(out[&3]["result"]["structuredContent"]["n"], 2);

    let qs = questions(&w);
    assert_eq!(qs.len(), 2, "{qs:#?}");
    assert_eq!(qs[0]["step"], STEP);
    assert_eq!(qs[0]["blocks"], json!(["G1-S2"]));
    let path = out[&1]["result"]["structuredContent"]["path"]
        .as_str()
        .unwrap()
        .to_string();
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(file.contains(&format!("**Step:** {STEP}")), "{file}");
    let added: Vec<Value> = w.ledger().into_iter().filter(|l| l["kind"] == "ask.added").collect();
    assert_eq!(added.len(), 2);
    assert_eq!(added[0]["step"], STEP);
    assert_eq!(added[0]["src"]["role"], "lane", "{:#}", added[0]);

    // The texts kept their words, and set nothing.
    let q2 = &qs[1];
    assert_eq!(q2["step"], STEP, "caster's own step, not the text's: {q2:#}");
    assert_eq!(q2["blocks"], json!([]), "{q2:#}");
    assert!(q2["answer"].is_null() && q2["default"].is_null(), "{q2:#}");
    assert!(
        q2["question"].as_str().unwrap().contains("G9-S9") && q2["context"].as_str().unwrap().contains("G9-S8"),
        "{q2:#}"
    );
    assert!(file.contains("**Step\\:** 20261120-0009-review-G1-S9"), "{file}");
    assert!(!file.contains("**Step:** 20261120-0009"), "{file}");
    let open = registry()
        .run_json(&ctx(&w, &[], false), "ask.list", json!({"open": true}))
        .unwrap();
    assert_eq!(open.json["open"], 2, "both still open: {:#}", open.json);
}

/// Engine §7: only the MCP server of a running engine step attaches its step. `caster ask add` from a shell records
/// none, whatever step its environment names; so does the MCP server of a step the engine does not run now
/// (waiting, done), of a step whose record names another role, or of a step no token registered. Each question is
/// still recorded: one without a step holds no step back.
#[test]
fn only_a_running_steps_mcp_server_attaches_its_step() {
    let w = adopted();
    register(&w, "headless-lane", STEP, Role::Lane);
    step_record(&w, StepState::Running, Role::Lane);
    let ask = json!({"title": "Greeting", "question": "Which greeting?", "blocks": ["G1-S2"]});
    let env = [("CASTER_ENGINE_STEP", STEP), ("CASTER_ROLE", "lane")];

    // The CLI, with the registered and running step forged into its environment.
    let shell = registry()
        .run_json(&ctx(&w, &env, false), "ask.add", ask.clone())
        .unwrap();
    assert_eq!(shell.json["n"], 1);

    // The MCP server of a step that is not running, or not with its registered role.
    for (state, role) in [
        (StepState::WaitingOwner, Role::Lane),
        (StepState::Done, Role::Lane),
        (StepState::Running, Role::Reviewer),
    ] {
        step_record(&w, state, role);
        let out = mcp(ctx(&w, &env, false), &[call(1, "ask_add", ask.clone())]);
        assert_eq!(out[&1]["result"]["isError"], false, "{state:?} {role:?}: {:#}", out[&1]);
    }
    // The MCP server of a step no token registered.
    step_record(&w, StepState::Running, Role::Lane);
    let unregistered = [
        ("CASTER_ENGINE_STEP", "20261120-0007-build-G1-S7"),
        ("CASTER_ROLE", "lane"),
    ];
    let out = mcp(ctx(&w, &unregistered, false), &[call(1, "ask_add", ask.clone())]);
    assert_eq!(out[&1]["result"]["isError"], false, "{:#}", out[&1]);

    let qs = questions(&w);
    assert_eq!(qs.len(), 5, "{qs:#?}");
    for q in &qs {
        assert!(q.get("step").is_none(), "{q:#}");
        assert_eq!(q["blocks"], json!(["G1-S2"]), "{q:#}");
    }
    let added: Vec<Value> = w.ledger().into_iter().filter(|l| l["kind"] == "ask.added").collect();
    assert_eq!(added.len(), 5);
    assert!(added.iter().all(|l| l.get("step").is_none()), "{added:#?}");

    // The same MCP server while the step runs with its role: the step is attached.
    let out = mcp(ctx(&w, &env, false), &[call(1, "ask_add", ask.clone())]);
    assert_eq!(out[&1]["result"]["structuredContent"]["n"], 6, "{:#}", out[&1]);
    assert_eq!(questions(&w)[5]["step"], STEP);

    // Outside the engine: no step, as before.
    let plain = registry().run_json(&ctx(&w, &[], false), "ask.add", ask).unwrap();
    assert_eq!(plain.json["n"], 7);
    assert!(questions(&w)[6].get("step").is_none());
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
    write_step(w, &rec);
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

/// A project with a team of two specialists (specialists §3.1, neutral IDs): `head` named Lead, `alpha` named Ana.
fn adopted_team() -> World {
    let cfg = format!(
        "schema = 2\n\n[project]\nid = \"{PROJECT}\"\n\n[gate]\nverify = \"{VERIFY}\"\n\n\
         [specialists.head]\nname = \"Lead\"\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\n\n\
         [specialists.alpha]\nname = \"Ana\"\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\n"
    );
    let repo = FixtureRepo::new("main");
    repo.write("README.md", "# demo\n");
    repo.git(&["add", "--", "README.md"]);
    World::new(repo.commit("Add the README", &[]).config(&cfg).push())
}

/// The engine's record of `STEP`, running, its lane agent of `specialist`.
fn specialist_step(w: &World, state: StepState, specialist: Option<&str>) {
    let mut rec = StepRecord::default();
    rec.step = STEP.into();
    rec.kind = StepKind::Build;
    rec.slice = Some("DOC1-S1".into());
    rec.attempt = 1;
    rec.state = state;
    let mut agent = StepAgent::default();
    agent.role = Role::Lane;
    agent.session_id = "headless-lane".into();
    agent.specialist = specialist.map(str::to_string);
    rec.agent = Some(agent);
    write_step(w, &rec);
}

/// The group each ask of `groups` lands in, through `c`'s MCP server (`mcp`) or else the CLI; `None` asks with
/// no group.
fn groups_of(w: &World, c: impl Fn() -> Ctx, through_mcp: bool, groups: &[Option<&str>]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        let mut ask = json!({"title": format!("Ask {i}"), "question": "Which one?"});
        if let Some(g) = g {
            ask["group"] = json!(g);
        }
        let said = if through_mcp {
            let res = mcp(c(), &[call(1, "ask_add", ask)]);
            assert_eq!(res[&1]["result"]["isError"], false, "{:#}", res[&1]);
            res[&1]["result"]["structuredContent"].clone()
        } else {
            registry().run_json(&c(), "ask.add", ask).unwrap().json
        };
        let n = said["n"].as_u64().unwrap();
        let q = questions(w).into_iter().find(|q| q["n"] == n).unwrap();
        assert_eq!(q["group"], said["group"], "the output says the group used: {q:#}");
        out.push(said["group"].as_str().unwrap().to_string());
    }
    out
}

/// Specialists §3.5: a specialist's step asks in its specialist's ID, which the engine's record names, whatever
/// group it gives: none, the default, another specialist's ID or name, any other.
#[test]
fn ask_add_group_is_specialist_id_from_step_record() {
    let w = adopted_team();
    register(&w, "headless-lane", STEP, Role::Lane);
    specialist_step(&w, StepState::Running, Some("alpha"));
    let env = [("CASTER_ENGINE_STEP", STEP), ("CASTER_ROLE", "lane")];
    let got = groups_of(
        &w,
        || ctx(&w, &env, false),
        true,
        &[None, Some("Open"), Some("head"), Some("Lead"), Some("Release")],
    );
    assert_eq!(got, ["alpha"; 5]);
    let qs = questions(&w);
    assert!(qs.iter().all(|q| q["step"] == STEP), "{qs:#?}");
    let added: Vec<Value> = w.ledger().into_iter().filter(|l| l["kind"] == "ask.added").collect();
    assert_eq!(added.len(), 5);
    assert!(added.iter().all(|l| l["group"] == "alpha"), "{added:#?}");
}

/// Specialists §3.5: no asker other than a specialist's own step can ask in a specialist's group: a step of no
/// specialist, a shell (with a specialist's running step forged into its environment) or a session outside the
/// engine that names a specialist, by ID or display name, in any case, gets the default group; any other group is
/// kept. In a project without specialists a group is only a group.
#[test]
fn ask_add_group_argument_cannot_forge_specialist() {
    let w = adopted_team();
    register(&w, "headless-lane", STEP, Role::Lane);
    let env = [("CASTER_ENGINE_STEP", STEP), ("CASTER_ROLE", "lane")];
    let forged = [
        Some("alpha"),
        Some("ALPHA"),
        Some(" Ana "),
        Some("ana."),
        Some("head"),
        Some("Lead!"),
        Some("Design"),
    ];
    let neutralised = ["Open", "Open", "Open", "Open", "Open", "Open", "Design"];

    // A running engine step of no specialist, through its MCP server.
    specialist_step(&w, StepState::Running, None);
    assert_eq!(groups_of(&w, || ctx(&w, &env, false), true, &forged), neutralised);
    // A shell with a running step of alpha forged into its environment, and a session outside the engine.
    specialist_step(&w, StepState::Running, Some("alpha"));
    assert_eq!(groups_of(&w, || ctx(&w, &env, false), false, &forged), neutralised);
    assert_eq!(groups_of(&w, || ctx(&w, &[], false), false, &forged), neutralised);
    // The MCP server of alpha's step that no longer runs is no asker either.
    specialist_step(&w, StepState::WaitingOwner, Some("alpha"));
    assert_eq!(groups_of(&w, || ctx(&w, &env, false), true, &forged), neutralised);
    let qs = questions(&w);
    assert!(qs.iter().all(|q| q["group"] != "alpha"), "{qs:#?}");

    // No specialists: the group is the asker's, as before.
    let plain = adopted();
    assert_eq!(
        groups_of(&plain, || ctx(&plain, &[], false), false, &[Some("alpha"), None]),
        ["alpha", "Open"]
    );
}
