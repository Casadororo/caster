//! The StatusCard text (architecture §6.4): fact sentences only, never a `do` payload, at most 1,500 characters.

mod common;

use caster_contracts::input::{AskAddInput, NextInput, StatusInput};
use caster_contracts::ledger::{ActKind, CutEvent, Event, LaneStarted, MergeRefused};
use caster_contracts::state::{ActionDo, NextAction};
use caster_op::Op;
use caster_state::{AskAddOp, CARD_TEXT_MAX, NextOp, StatusOp, StatusOutput, card_text};
use caster_testkit::{FixtureRepo, lane_branch};
use common::{World, config};

/// A merge refusal of `id` for protected `paths`, as `merge stage` records it.
fn refused(w: &World, minutes: i64, id: &str, paths: &[&str]) {
    let mut r = MergeRefused::default();
    r.id = id.into();
    r.code = "PROTECTED_PATH_TOUCHED".into();
    r.paths = paths.iter().map(|p| (*p).to_string()).collect();
    w.event(minutes, Event::MergeRefused(r));
}

/// A busy project: one slice pushed, one merged and unpushed (its owner gate waits), one reviewed, one built, one
/// building, one cut, two briefed, two planned, an owner question, a hold and a merge refused for protected paths.
fn busy() -> World {
    let ids = [
        "G1-S1", "G1-S2", "G1-S3", "G1-S4", "G1-S5", "G1-S6", "G1-S7", "G1-S8", "G1-S9", "G2-S1",
    ];
    let r = FixtureRepo::new("main")
        .config(&config(
            "[[owner_gates]]\nname = \"first-light\"\ncovers = [\"G1-S1\", \"G1-S2\"]\n",
        ))
        .plan("G1", &ids)
        .brief("G1-S1")
        .lane("G1-S1", &[("src/g1-s1.txt", "one\n")]);
    let r = r.merge("G1-S1").push();
    let r = r
        .brief("G1-S2")
        .lane("G1-S2", &[("src/g1-s2.txt", "one\n")])
        .merge("G1-S2")
        .brief("G1-S3")
        .lane("G1-S3", &[("src/g1-s3.txt", "one\n")])
        .brief("G1-S4")
        .lane("G1-S4", &[("src/g1-s4.txt", "one\n")])
        .brief("G1-S5")
        .lane("G1-S5", &[("src/g1-s5.txt", "one\n")])
        .brief("G1-S6")
        .brief("G1-S7")
        .brief("G1-S8");
    let w = World::new(r);
    for id in ["G1-S3", "G1-S4"] {
        let head = w.repo.lane_head(id).unwrap().to_string();
        w.gate_pass(&head);
    }
    let head = w.repo.lane_head("G1-S3").unwrap().to_string();
    w.review("G1-S3", &head, 0);
    let mut s = LaneStarted::default();
    s.id = Some("G1-S6".into());
    s.agent_id = "a9f8e7d".into();
    s.agent_type = "caster:lane".into();
    s.branch = lane_branch("G1-S6");
    w.event(-50, Event::LaneStarted(s));
    let mut c = CutEvent::default();
    c.error = "usage limit".into();
    c.lanes = vec!["G1-S6".into()];
    w.event(-10, Event::Cut(c));
    let mut q = AskAddInput::default();
    q.title = "Which storage format".into();
    q.question = "Keep TOML or move to JSON for the plan file?".into();
    q.options = vec!["A=TOML".into(), "B=JSON".into()];
    q.default = Some("A".into());
    q.blocks = vec!["G1-S9".into()];
    AskAddOp::run(&w.ctx(), q).expect("the question is added");
    let mut hold = World::act(ActKind::Hold);
    hold.reason = Some("reviewing the plan".into());
    w.owner_act(-5, hold);
    refused(&w, -3, "G1-S3", &["caster.toml", ".caster/hooks/pre-commit"]);
    w
}

fn card_of(w: &World) -> caster_contracts::state::StatusCard {
    match StatusOp::run(&w.ctx(), StatusInput::default()).expect("status --card") {
        StatusOutput::Card(c) => c,
        other => panic!("not a card: {other:?}"),
    }
}

/// Every string a `do` payload carries.
fn payload_strings(d: &ActionDo) -> Vec<String> {
    let mut out: Vec<String> = [&d.agent, &d.prompt, &d.cmd].into_iter().flatten().cloned().collect();
    // A tool name that is a plain word (`questions`) may name a fact; snake_case tool names never appear.
    out.extend(d.tool.iter().filter(|t| t.contains('_')).cloned());
    if let Some(args) = &d.args {
        out.push(args.to_string());
    }
    out
}

fn assert_no_payload(text: &str, actions: &[NextAction]) {
    assert!(!actions.is_empty(), "the fixture ranks actions");
    for a in actions {
        for p in payload_strings(&a.do_) {
            assert!(!text.contains(&p), "the card text carries the payload {p:?}:\n{text}");
        }
    }
    for word in [
        "\"do\"",
        "caster:",
        "lane_plan",
        "review_packet",
        "review_digest",
        "caster push",
        "caster merge",
    ] {
        assert!(!text.contains(word), "the card text carries {word:?}:\n{text}");
    }
}

#[test]
fn card_under_1500_chars() {
    let w = busy();
    let card = card_of(&w);
    let text = card_text(&card);
    assert!(
        text.chars().count() <= CARD_TEXT_MAX,
        "{} characters",
        text.chars().count()
    );
    insta::assert_snapshot!("card_busy", text);
}

#[test]
fn card_text_has_no_do_payload() {
    let w = busy();
    let card = card_of(&w);
    let text = card_text(&card);
    assert_no_payload(&text, &card.next);
    let next = NextOp::run(&w.ctx(), NextInput::default()).expect("next").0;
    assert_no_payload(&text, &next.actions);
    // The JSON card keeps the payloads for agents; only the text drops them.
    assert!(card.next.iter().all(|a| !payload_strings(&a.do_).is_empty()));
}

#[test]
fn card_text_stays_under_the_limit_with_many_slices() {
    let ids: Vec<String> = (1..=60).map(|n| format!("G7-S{n}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut r = FixtureRepo::new("main").config(&config("")).plan("G7", &refs);
    for id in refs.iter().take(30) {
        r = r.brief(id);
    }
    let w = World::new(r);
    for n in 0..40 {
        let mut c = CutEvent::default();
        c.error = format!("usage limit number {n} with a long explanation of what happened to the session");
        c.lanes = vec![format!("G7-S{}", n + 1)];
        w.event(n, Event::Cut(c));
    }
    let card = card_of(&w);
    let text = card_text(&card);
    assert!(
        text.chars().count() <= CARD_TEXT_MAX,
        "{} characters:\n{text}",
        text.chars().count()
    );
    assert!(
        text.starts_with("Project fixture at "),
        "the head line survives trimming:\n{text}"
    );
}

#[test]
fn collector_snapshot_carries_the_same_card() {
    let w = std::sync::Arc::new(busy());
    let shared = w.clone();
    let mut c = caster_state::Collector::new(std::sync::Arc::new(move || Ok(shared.ctx())));
    let snap = c.snapshot();
    assert_eq!(card_text(&snap.card), card_text(&card_of(&w)));
    assert_eq!(snap.slices.len(), 10);
    assert!(snap.errors.is_empty(), "{:?}", snap.errors);
}

#[test]
fn card_counts_protected_requests_in_needs_owner() {
    let w = World::new(
        FixtureRepo::new("main")
            .config(&config(""))
            .plan("G1", &["G1-S1", "G1-S2"]),
    );
    let card = card_of(&w);
    assert!(card.owner.protected_waiting.is_empty());
    assert!(
        !card.owner.needs_owner,
        "nothing waits for the owner yet: {:?}",
        card.owner
    );

    refused(&w, 1, "G1-S2", &["caster.toml"]);
    let card = card_of(&w);
    assert_eq!(card.owner.protected_waiting, vec!["G1-S2".to_string()]);
    assert!(card.owner.needs_owner, "a protected request needs the owner");
    let text = card_text(&card);
    assert!(
        text.contains("Owner: 0 open questions; protected paths waiting for the owner: G1-S2."),
        "{text}"
    );

    // The owner's allow-protected for those paths answers the request.
    let mut allow = World::act(ActKind::AllowProtected);
    allow.id = Some("G1-S2".into());
    allow.paths = vec!["caster.toml".into()];
    w.owner_act(2, allow);
    let card = card_of(&w);
    assert!(card.owner.protected_waiting.is_empty(), "{:?}", card.owner);
    assert!(!card.owner.needs_owner);
    assert!(!card_text(&card).contains("protected paths"));
}
