//! The stage table (build plan §3, A2): one fixture repository per stage and per flag, derived from git, the
//! ledger, the gate log, reviews and run files only.

mod common;

use caster_contracts::ledger::{ActKind, CutEvent, Event, LaneReported, LaneStalled, LaneStarted};
use caster_contracts::report::{Accepted, LaneReport};
use caster_contracts::state::{Flag, Stage};
use caster_testkit::{FixtureRepo, lane_branch};
use common::{World, config, dead_pid, repo};

const ID: &str = "G1-S1";

fn lane_files() -> Vec<(&'static str, &'static str)> {
    vec![("src/g1-s1.txt", "one line\n")]
}

fn planned() -> FixtureRepo {
    repo().plan("G1", &[ID])
}

fn briefed() -> FixtureRepo {
    planned().brief(ID)
}

fn building() -> FixtureRepo {
    briefed().lane(ID, &lane_files())
}

/// A lane commit with a gate pass for its tree.
fn built() -> World {
    let w = World::new(building());
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.gate_pass(&head);
    w
}

fn reviewed() -> World {
    let w = built();
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.review(ID, &head, 0);
    w
}

fn started(w: &World, minutes: i64) {
    let mut s = LaneStarted::default();
    s.id = Some(ID.into());
    s.agent_id = "a1b2c3d".into();
    s.agent_type = "caster:lane".into();
    s.branch = lane_branch(ID);
    s.worktree = ".claude/worktrees/agent-a1b2c3d".into();
    w.event(minutes, Event::LaneStarted(s));
}

fn reported(w: &World, minutes: i64, accepted: Accepted) {
    let mut report = LaneReport::default();
    report.sha = w.repo.lane_head(ID).unwrap_or_default().to_string();
    report.accepted = accepted;
    let mut r = LaneReported::default();
    r.id = ID.into();
    r.agent_id = Some("a1b2c3d".into());
    r.report = report;
    w.event(minutes, Event::LaneReported(r));
}

#[test]
fn stage_table_one_fixture_per_stage() {
    let cases: Vec<(Stage, World)> = vec![
        (Stage::Planned, World::new(planned())),
        (Stage::Briefed, World::new(briefed())),
        (Stage::Building, World::new(building())),
        (Stage::Built, built()),
        (Stage::Reviewed, reviewed()),
        (Stage::Merged, {
            let w = reviewed();
            World::new(w.repo.merge(ID))
        }),
        (Stage::Pushed, {
            let w = reviewed();
            World::new(w.repo.merge(ID).push())
        }),
        (Stage::SignedOff, {
            let r = FixtureRepo::new("main")
                .config(&config(
                    "[[owner_gates]]\nname = \"first-light\"\ncovers = [\"G1-*\"]\n",
                ))
                .plan("G1", &[ID])
                .brief(ID)
                .lane(ID, &lane_files())
                .merge(ID)
                .push();
            let w = World::new(r);
            let mut act = World::act(ActKind::Signoff);
            act.gate = Some("first-light".into());
            w.owner_act(5, act);
            w
        }),
    ];
    for (want, w) in &cases {
        assert_eq!(w.stage(ID), *want, "{want:?}: {}", w.explain_text(ID));
    }
}

#[test]
fn stage_table_built_also_from_an_accepted_report() {
    let w = World::new(briefed());
    started(&w, 1);
    assert_eq!(
        w.stage(ID),
        Stage::Building,
        "a started lane with no report is building"
    );
    reported(&w, 2, Accepted::Yes);
    assert_eq!(w.stage(ID), Stage::Built);
}

#[test]
fn stage_table_a_signoff_needs_a_merge() {
    let r = FixtureRepo::new("main")
        .config(&config(
            "[[owner_gates]]\nname = \"first-light\"\ncovers = [\"G1-*\"]\n",
        ))
        .plan("G1", &[ID])
        .brief(ID);
    let w = World::new(r);
    let mut act = World::act(ActKind::Signoff);
    act.gate = Some("first-light".into());
    w.owner_act(5, act);
    assert_eq!(w.stage(ID), Stage::Briefed);
}

#[test]
fn flag_held() {
    let w = World::new(briefed());
    w.owner_act(1, World::act(ActKind::Hold));
    assert!(w.flags(ID).contains(&Flag::Held));
    w.owner_act(2, World::act(ActKind::Go));
    assert!(!w.flags(ID).contains(&Flag::Held), "go lifts the hold");
}

#[test]
fn flag_rejected() {
    let w = World::new(building());
    reported(&w, 1, Accepted::No);
    let flags = w.flags(ID);
    assert!(flags.contains(&Flag::Rejected), "{flags:?}");
    assert!(!flags.contains(&Flag::Diagnose), "no diagnosis slice planned");
    assert_eq!(w.stage(ID), Stage::Building, "a rejected report builds nothing");
}

#[test]
fn flag_diagnose() {
    let w = World::new(building());
    w.plan_file(
        "[[slice]]\nid = \"G1-S1\"\ntitle = \"The parser\"\n\n\
         [[slice]]\nid = \"G1-S2\"\ntitle = \"Diagnose the parser failure\"\ndepends = [\"G1-S1\"]\n",
    );
    reported(&w, 1, Accepted::No);
    let flags = w.flags(ID);
    assert!(
        flags.contains(&Flag::Rejected) && flags.contains(&Flag::Diagnose),
        "{flags:?}"
    );
}

#[test]
fn flag_stalled() {
    let w = World::new(building());
    started(&w, 1);
    let mut s = LaneStalled::default();
    s.id = ID.into();
    s.agent_id = "a1b2c3d".into();
    s.idle_min = 31.0;
    w.event(40, Event::LaneStalled(s));
    assert!(w.flags(ID).contains(&Flag::Stalled));
}

#[test]
fn flag_cut() {
    let w = World::new(building());
    started(&w, 1);
    let mut c = CutEvent::default();
    c.error = "usage limit".into();
    c.lanes = vec![ID.into()];
    w.event(10, Event::Cut(c));
    assert!(w.flags(ID).contains(&Flag::Cut));
    reported(&w, 20, Accepted::Yes);
    assert!(!w.flags(ID).contains(&Flag::Cut), "a report after the cut clears it");
}

#[test]
fn flag_undecided() {
    let w = built();
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.review(ID, &head, 2);
    assert_eq!(w.stage(ID), Stage::Reviewed);
    assert!(w.flags(ID).contains(&Flag::Undecided));
}

#[test]
fn flag_stale_review() {
    let w = reviewed();
    assert!(!w.flags(ID).contains(&Flag::StaleReview));
    let r = w.repo.lane(ID, &[("src/g1-s1.txt", "two lines\nnow\n")]);
    let w = World::new(r);
    let flags = w.flags(ID);
    assert!(flags.contains(&Flag::StaleReview), "{flags:?}");
    assert_eq!(w.stage(ID), Stage::Reviewed, "the old review still counts as evidence");
}

/// Rewrites the review of [`ID`] in the world's ops dir through `edit`.
fn edit_review(w: &World, edit: impl FnOnce(&mut serde_json::Value)) {
    let path = w.ops.join("reviews").join("g1-s1.json");
    let mut review: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    edit(&mut review);
    std::fs::write(&path, review.to_string()).unwrap();
}

/// E3: a review whose fix the engine recorded at the lane's head covers that head: it is not stale. A commit after
/// the fix makes it stale again.
#[test]
fn flag_stale_review_honours_a_recorded_fix() {
    let w = reviewed();
    let r = w.repo.lane(ID, &[("src/g1-s1.txt", "two lines\nnow\n")]);
    let w = World::new(r);
    assert!(w.flags(ID).contains(&Flag::StaleReview));
    let head = w.repo.lane_head(ID).unwrap().to_string();
    edit_review(&w, |r| {
        r["fixed"] = serde_json::json!({"sha": head, "step": "20261120-0003-fix-G1-S1"});
    });
    let flags = w.flags(ID);
    assert!(!flags.contains(&Flag::StaleReview), "{flags:?}");
    assert_eq!(w.stage(ID), Stage::Reviewed);
    let r = w.repo.lane(ID, &[("src/g1-s1.txt", "three\n")]);
    let w = World::new(r);
    assert!(w.flags(ID).contains(&Flag::StaleReview), "a commit after the fix");
}

/// E3: the engine's view of a tick names an empty plan, and the slices whose FIX items wait for a fix.
#[test]
fn tick_view_names_an_empty_plan_and_the_slices_to_fix() {
    let w = World::new(repo());
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert!(view.plan_empty && !view.plan_pending, "{view:?}");
    let w = built();
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.review(ID, &head, 1);
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert!(!view.plan_empty && view.to_fix.is_empty(), "undecided: {view:?}");
    edit_review(&w, |r| {
        r["findings"][0]["decision"] = serde_json::json!({"value": "fix", "reason": "Fix it."});
    });
    assert_eq!(caster_state::tick_view(&w.ctx()).unwrap().to_fix, [ID]);
    edit_review(&w, |r| {
        r["fixed"] = serde_json::json!({"sha": head, "step": "20261120-0003-fix-G1-S1"});
    });
    assert!(caster_state::tick_view(&w.ctx()).unwrap().to_fix.is_empty(), "fixed");
}

#[test]
fn flag_gate_missing() {
    let w = World::new(building());
    assert!(w.flags(ID).contains(&Flag::GateMissing));
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.gate_pass(&head);
    assert!(!w.flags(ID).contains(&Flag::GateMissing));
}

#[test]
fn flag_run_dead() {
    let w = World::new(briefed());
    let pid = dead_pid(&w.repo);
    w.run_lock("helper", ID, pid);
    let flags = w.flags(ID);
    assert!(flags.contains(&Flag::RunDead), "{flags:?}");
}
