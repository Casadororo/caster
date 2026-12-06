//! Every op of this crate, run through the registry's JSON path, returns data that validates against its output
//! schema and renders a text.

mod common;

use caster_contracts::ledger::{CutEvent, Event};
use caster_op::Registry;
use common::{World, repo};
use serde_json::{Value, json};

/// G1-S1 pushed after a gated, reviewed lane; G1-S2 built and reviewed with a finding; G1-S3 cut; G1-S4 planned.
fn world() -> World {
    let r = repo()
        .plan("G1", &["G1-S1", "G1-S2", "G1-S3", "G1-S4"])
        .brief("G1-S1")
        .lane("G1-S1", &[("src/g1-s1.txt", "one\n")]);
    let w = World::new(r);
    let head = w.repo.lane_head("G1-S1").unwrap().to_string();
    w.gate_pass(&head);
    w.review("G1-S1", &head, 0);
    let r = w
        .repo
        .merge("G1-S1")
        .push()
        .brief("G1-S2")
        .lane("G1-S2", &[("src/g1-s2.txt", "one\n")])
        .brief("G1-S3")
        .lane("G1-S3", &[("src/g1-s3.txt", "one\n")]);
    let w = World::new(r);
    let head = w.repo.lane_head("G1-S2").unwrap().to_string();
    w.gate_pass(&head);
    w.review("G1-S2", &head, 1);
    let mut c = CutEvent::default();
    c.error = "usage limit".into();
    c.lanes = vec!["G1-S3".into()];
    w.event(-10, Event::Cut(c));
    w
}

fn check(r: &Registry, w: &World, name: &str, input: Value) -> Value {
    let entry = r.get(name).unwrap_or_else(|| panic!("{name} is registered"));
    let out = r
        .run_json(&w.ctx(), name, input)
        .unwrap_or_else(|e| panic!("{name}: {} {}", e.code.as_str(), e.message));
    let schema = (entry.output_schema)().to_value();
    let validator = jsonschema::validator_for(&schema).expect("the output schema compiles");
    let errors: Vec<String> = validator.iter_errors(&out.json).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "{name}: {errors:?}\n{}", out.json);
    assert!(!out.text.trim().is_empty(), "{name}: an empty text");
    out.json
}

#[test]
fn every_op_output_matches_its_schema() {
    let w = world();
    let mut r = Registry::new();
    caster_state::register(&mut r);
    let mut ran = Vec::new();
    let calls: Vec<(&str, Value)> = vec![
        (
            "ask.add",
            json!({"title": "Storage", "question": "TOML or JSON?", "options": ["A=TOML", "B=JSON"]}),
        ),
        ("ask.list", json!({})),
        ("ask.board", json!({})),
        ("ask.answer", json!({"n": 1, "text": "A"})),
        ("ask.release", json!({})),
        ("decision.add", json!({"from_question": 1})),
        ("decision.add", json!({"text": "Keep the plan in TOML."})),
        ("decision.list", json!({})),
        ("queue.note", json!({"text": "look at the parser after G1-S2"})),
        ("queue.show", json!({})),
        ("hold", json!({"reason": "pause"})),
        ("owner.state", json!({})),
        ("go", json!({})),
        ("allow-protected", json!({"id": "G1-S2", "paths": ["Cargo.lock"]})),
        ("request", json!({"to": ["head"], "text": "plan the next milestone"})),
        ("cancel", json!({"request": "R1"})),
        ("machine", json!({})),
        ("status", json!({})),
        ("status", json!({"full": true})),
        ("next", json!({})),
        ("slice.list", json!({})),
        ("slice.show", json!({"id": "G1-S2"})),
        ("slice.explain", json!({"id": "G1-S3"})),
        (
            "slice.new",
            json!({"id": "G1-S5", "title": "The writer", "depends": ["G1-S4"]}),
        ),
        ("session.list", json!({})),
        ("budget", json!({})),
        ("quota", json!({})),
        ("recover", json!({})),
        ("specialist.list", json!({})),
        ("proof.show", json!({"id": "G1-S2"})),
    ];
    for (name, input) in calls {
        check(&r, &w, name, input);
        ran.push(name);
    }
    // `specialist show` and `charter open` need a team, `evidence file` a receipt and its evidence, and `baseline
    // accept` a `REBASELINE_PENDING` refusal, which tests/specialists.rs and tests/owner.rs build and validate the
    // output of.
    for e in r.iter() {
        if ![
            "signoff",
            "attest-private",
            "specialist.show",
            "charter.open",
            "evidence.file",
            "baseline.accept",
        ]
        .contains(&e.name)
        {
            assert!(ran.contains(&e.name), "{} is not exercised", e.name);
        }
    }
    let list = check(&r, &w, "slice.list", json!({}));
    let ids: Vec<&str> = list["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["G1-S1", "G1-S2", "G1-S3", "G1-S4", "G1-S5"]);
}

#[test]
fn slice_new_records_class_request_and_route() {
    let w = world();
    let mut r = Registry::new();
    caster_state::register(&mut r);
    let input = json!({
        "id": "G1-S5", "title": "The writer", "depends": ["G1-S4"],
        "touches": ["src/writer/**"], "lenses": ["safety"],
        "class": "ui", "request": "R3",
        "route_rule": "named", "route_why": "the owner named it"
    });
    check(&r, &w, "slice.new", input);
    let rel = w.repo.project_config().paths.plan.clone();
    let text = std::fs::read_to_string(w.root().join(rel)).unwrap();
    let plan = caster_formats::plan::parse(&text).unwrap();
    let s = plan.slice.iter().find(|s| s.id == "G1-S5").unwrap();
    assert_eq!((s.class.as_str(), s.request.as_str()), ("ui", "R3"));
    assert_eq!(s.touches, ["src/writer/**"]);
    assert_eq!(s.lenses, ["safety"]);
    let route = s.route.as_ref().unwrap();
    assert_eq!(
        (route.rule.as_str(), route.why.as_str()),
        ("named", "the owner named it")
    );
    // A malformed request or a route with a why and no rule is a usage error, and writes nothing.
    for bad in [
        json!({"id": "G1-S6", "request": "three"}),
        json!({"id": "G1-S6", "route_why": "no rule"}),
    ] {
        let e = r.run_json(&w.ctx(), "slice.new", bad).unwrap_err();
        assert_eq!(e.code.as_str(), "USAGE", "{}", e.message);
    }
}

#[test]
fn slice_new_records_rebaseline_items() {
    let w = world();
    let mut r = Registry::new();
    caster_state::register(&mut r);
    let rel = w.repo.project_config().paths.plan.clone();
    let read = || std::fs::read_to_string(w.root().join(&rel)).unwrap();
    // The items, trimmed, each once, in the order given (specialists §6.5); which exam defines them is the engine's
    // `check_plan`'s.
    let input = json!({
        "id": "G1-S5", "title": "Move the reference", "depends": ["G1-S4"],
        "rebaseline": [" alpha.range", "alpha.replay", "", "alpha.range"]
    });
    check(&r, &w, "slice.new", input);
    let plan = caster_formats::plan::parse(&read()).unwrap();
    let s = plan.slice.iter().find(|s| s.id == "G1-S5").unwrap();
    assert_eq!(s.rebaseline, ["alpha.range", "alpha.replay"]);
    // A slice with none has no `rebaseline` key in the file.
    check(&r, &w, "slice.new", json!({"id": "G1-S6", "title": "Plain"}));
    let text = read();
    assert_eq!(text.matches("rebaseline").count(), 1, "{text}");
    // A name that is no exam item is a usage error, and writes nothing.
    for bad in ["range", "alpha.", "Alpha.range", "alpha.Range", "alpha.a b"] {
        let e = r
            .run_json(&w.ctx(), "slice.new", json!({"id": "G1-S7", "rebaseline": [bad]}))
            .unwrap_err();
        assert_eq!(e.code.as_str(), "USAGE", "{bad}: {}", e.message);
        assert!(e.message.contains("--rebaseline"), "{}", e.message);
    }
    assert_eq!(read(), text);
}
