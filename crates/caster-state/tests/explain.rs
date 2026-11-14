//! `slice explain` goldens: the evidence chain, matched and missing, from a fixture repository with fixed SHAs.

mod common;

use caster_contracts::ledger::{CutEvent, Event, LaneStarted};
use caster_testkit::lane_branch;
use common::{World, repo};

/// G1-S1 merged and pushed after a gated, reviewed lane; G1-S2 building with no gate; G1-S3 planned only; G1-S4
/// briefed, started and cut.
fn world() -> World {
    let r = repo()
        .plan("G1", &["G1-S1", "G1-S2", "G1-S3", "G1-S4"])
        .brief("G1-S1")
        .lane("G1-S1", &[("src/g1-s1.txt", "one line\n")]);
    let w = World::new(r);
    let head = w.repo.lane_head("G1-S1").unwrap().to_string();
    w.gate_pass(&head);
    w.review("G1-S1", &head, 0);
    let r = w
        .repo
        .merge("G1-S1")
        .push()
        .brief("G1-S2")
        .lane("G1-S2", &[("src/g1-s2.txt", "one line\n")])
        .brief("G1-S4");
    let w = World::new(r);
    let mut s = LaneStarted::default();
    s.id = Some("G1-S4".into());
    s.agent_id = "a9f8e7d".into();
    s.agent_type = "caster:lane".into();
    s.branch = lane_branch("G1-S4");
    w.event(3, Event::LaneStarted(s));
    let mut c = CutEvent::default();
    c.error = "usage limit".into();
    c.lanes = vec!["G1-S4".into()];
    w.event(9, Event::Cut(c));
    w
}

#[test]
fn explain_goldens() {
    let w = world();
    insta::assert_snapshot!("explain_pushed", w.explain_text("G1-S1"));
    insta::assert_snapshot!("explain_building_gate_missing", w.explain_text("G1-S2"));
    insta::assert_snapshot!("explain_planned", w.explain_text("G1-S3"));
    insta::assert_snapshot!("explain_cut", w.explain_text("G1-S4"));
}

#[test]
fn explain_resolves_a_short_id_and_refuses_an_unknown_one() {
    let w = World::new(repo().plan("G1", &["G1-S1"]));
    assert_eq!(w.explain("S1").id, "G1-S1", "a unique step resolves to its slice");
    let mut i = caster_contracts::input::SliceExplainInput::default();
    i.id = "G9-S9".into();
    let err = <caster_state::SliceExplainOp as caster_op::Op>::run(&w.ctx(), i).unwrap_err();
    assert_eq!(err.code, caster_contracts::ErrorCode::NotFound);
}
