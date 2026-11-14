//! Owner acts (architecture §7.2): refused under an agent marker and without a terminal, through the registry's
//! wrappers and in the op bodies; recorded with a TTY provenance otherwise.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::input::{GoInput, HoldInput};
use caster_contracts::ledger::{Event, Provenance};
use caster_op::{EnvFacts, Op, Registry};
use caster_state::{GoOp, HoldOp};
use common::{World, config};
use serde_json::{Value, json};

/// Every owner act with an input it would otherwise accept.
fn owner_calls() -> Vec<(&'static str, Value)> {
    vec![
        ("hold", json!({"reason": "pause"})),
        ("go", json!({})),
        ("signoff", json!({"gate": "first-light"})),
        ("ask.answer", json!({"n": 1, "text": "A"})),
        ("allow-protected", json!({"id": "G1-S1", "paths": ["Cargo.lock"]})),
        ("attest-private", json!({})),
    ]
}

fn world() -> World {
    let r = caster_testkit::FixtureRepo::new("main")
        .config(&config(
            "[[owner_gates]]\nname = \"first-light\"\ncovers = [\"G1-*\"]\n",
        ))
        .plan("G1", &["G1-S1"]);
    World::new(r)
}

fn owner_acts(w: &World) -> usize {
    w.ledger()
        .iter()
        .filter(|l| matches!(l.event, Event::OwnerAct(_)))
        .count()
}

fn refused_everywhere(w: &World, env: EnvFacts, why: &str) {
    let ctx = w.ctx_for(env);
    assert!(!ctx.caps.owner_act, "{why}: no owner_act capability");
    let mut r = Registry::new();
    caster_state::register(&mut r);
    for (name, input) in owner_calls() {
        let err = r.run_json(&ctx, name, input).expect_err(name);
        assert_eq!(err.code, ErrorCode::OwnerOnly, "{why}: {name}: {}", err.message);
    }
    // The bodies refuse too, for a caller that skips the wrappers.
    let err = HoldOp::run(&ctx, HoldInput::default()).unwrap_err();
    assert_eq!(err.code, ErrorCode::OwnerOnly, "{why}: hold body");
    let err = GoOp::run(&ctx, GoInput::default()).unwrap_err();
    assert_eq!(err.code, ErrorCode::OwnerOnly, "{why}: go body");
    assert_eq!(owner_acts(w), 0, "{why}: nothing recorded");
}

#[test]
fn owner_ops_refuse_agent_env() {
    let w = world();
    refused_everywhere(&w, w.env(&[("CLAUDECODE", "1")], true), "the CLAUDECODE marker");
    refused_everywhere(
        &w,
        w.env(&[("CASTER_AGENT_SHELL", "1")], true),
        "the agent shell marker",
    );
    refused_everywhere(&w, w.env(&[], false), "no terminal");
}

#[test]
fn owner_ops_record_from_the_owner_terminal() {
    let w = world();
    let ctx = w.ctx_for(w.env(&[("USERNAME", "owner")], true));
    assert!(ctx.caps.owner_act);
    let mut r = Registry::new();
    caster_state::register(&mut r);
    r.run_json(&ctx, "hold", json!({"reason": "pause"})).expect("hold");
    r.run_json(&ctx, "signoff", json!({"gate": "first-light"}))
        .expect("signoff");
    let err = r
        .run_json(&ctx, "signoff", json!({"gate": "no-such-gate"}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    r.run_json(&ctx, "go", json!({})).expect("go");
    let acts: Vec<_> = w
        .ledger()
        .into_iter()
        .filter_map(|l| match l.event {
            Event::OwnerAct(a) => Some(a),
            _ => None,
        })
        .collect();
    assert_eq!(acts.len(), 3);
    for a in &acts {
        match &a.provenance {
            Some(Provenance::Tty(t)) => assert_eq!(t.user, "owner"),
            other => panic!("not a TTY provenance: {other:?}"),
        }
    }
    assert_eq!(acts[0].reason.as_deref(), Some("pause"));
    assert_eq!(acts[1].gate.as_deref(), Some("first-light"));
}
