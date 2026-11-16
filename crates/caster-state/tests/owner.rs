//! Owner acts (architecture §7.2): refused under an agent marker and without a terminal, through the registry's
//! wrappers and in the op bodies; recorded with a TTY provenance otherwise. From the desktop app's surface they
//! are recorded with the `app` provenance and take effect everywhere (app.md §3.10, §4.2), and `owner state`
//! lists the protected requests that wait for the owner.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::input::{AskAddInput, GoInput, HoldInput, OwnerStateInput};
use caster_contracts::ledger::{
    ActKind, AppProvenance, Event, LedgerLine, MergeRefused, MergedEvent, OwnerAct, Provenance, Source,
};
use caster_contracts::state::OwnerState;
use caster_op::{Ctx, EnvFacts, Op, Registry, Surface};
use caster_state::{AskAddOp, GoOp, HoldOp, OwnerStateOp};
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

/// A context of the desktop app: no terminal, the ancestor walk ran and found no agent host, the app surface.
fn app_ctx(w: &World, extra: &[(&str, &str)]) -> Ctx {
    let env = w.env(extra, false).with_ancestry(None);
    let mut ctx = w.ctx_for(env);
    ctx.set_surface(Surface::App);
    ctx
}

fn registry() -> Registry {
    let mut r = Registry::new();
    caster_state::register(&mut r);
    r
}

/// The owner-act lines of the ledger, with their lines.
fn act_lines(w: &World) -> Vec<(LedgerLine, OwnerAct)> {
    w.ledger()
        .into_iter()
        .filter_map(|l| match l.event.clone() {
            Event::OwnerAct(a) => Some((l, a)),
            _ => None,
        })
        .collect()
}

fn owner_state(w: &World) -> OwnerState {
    OwnerStateOp::run(&w.ctx(), OwnerStateInput::default())
        .expect("owner state")
        .0
}

#[test]
fn hold_state_counts_app_acts() {
    let w = world();
    let ctx = app_ctx(&w, &[("USERNAME", "owner")]);
    assert!(ctx.caps.owner_act, "the owner's app may act");
    let r = registry();

    r.run_json(&ctx, "hold", json!({"reason": "lunch"}))
        .expect("hold from the app");
    let ledger = w.ledger();
    let hold = caster_core::owner::hold_state(&ledger);
    assert!(hold.active, "an app hold holds");
    assert_eq!(hold.reason.as_deref(), Some("lunch"));
    let state = owner_state(&w);
    assert!(state.hold.active, "owner state reads it");
    assert_eq!(
        state.recent.last().and_then(|a| a.provenance.clone()),
        Some(Provenance::App(AppProvenance::default()))
    );

    r.run_json(&ctx, "go", json!({})).expect("go from the app");
    assert!(
        !caster_core::owner::hold_state(&w.ledger()).active,
        "an app go lifts it"
    );

    r.run_json(&ctx, "signoff", json!({"gate": "first-light"}))
        .expect("signoff from the app");
    assert!(caster_core::owner::signed_off(&w.ledger(), "first-light"));
    assert!(owner_state(&w).gates[0].signed_off);

    r.run_json(
        &ctx,
        "allow-protected",
        json!({"id": "G1-S1", "paths": ["caster.toml"]}),
    )
    .expect("allow-protected from the app");
    assert!(caster_core::owner::allowed_protected(
        &w.ledger(),
        "G1-S1",
        &["caster.toml".to_string()]
    ));

    let acts = act_lines(&w);
    assert_eq!(acts.len(), 4);
    for (line, act) in &acts {
        assert_eq!(line.src, Source::app(), "{:?}: the app's source", act.act);
        assert_eq!(line.src.cli, None, "no CLI source");
        assert_eq!(act.provenance, Some(Provenance::App(AppProvenance::default())));
        let v = serde_json::to_value(line).unwrap();
        assert_eq!(v["provenance"], json!({"app": {}}));
        assert_eq!(v["src"], json!({"app": true}));
    }
}

#[test]
fn ask_answer_from_the_app_records_app_provenance() {
    let w = world();
    let mut q = AskAddInput::default();
    q.title = "Which parser".into();
    q.question = "Keep the old parser?".into();
    q.options = vec!["A=keep".into(), "B=replace".into()];
    AskAddOp::run(&w.ctx(), q).expect("a question");
    let ctx = app_ctx(&w, &[]);
    let out = registry()
        .run_json(&ctx, "ask.answer", json!({"n": 1, "text": "B"}))
        .expect("answer from the app");
    assert_eq!(out.json["act"]["provenance"], json!({"app": {}}), "{}", out.json);
    let (line, act) = act_lines(&w).pop().expect("the answer act");
    assert_eq!(act.act, ActKind::Answer);
    assert_eq!(act.question, Some(1));
    assert_eq!(line.src, Source::app());
    assert!(owner_state(&w).open_questions.is_empty(), "the question is answered");

    // The CLI surface keeps the terminal provenance and its source.
    let w = world();
    let mut q = AskAddInput::default();
    q.title = "Which parser".into();
    q.question = "Keep the old parser?".into();
    AskAddOp::run(&w.ctx(), q).expect("a question");
    let cli = w.ctx_for(w.env(&[("USERNAME", "owner")], true));
    registry()
        .run_json(&cli, "ask.answer", json!({"n": 1, "text": "keep it"}))
        .expect("answer from the terminal");
    let (line, act) = act_lines(&w).pop().unwrap();
    assert!(matches!(act.provenance, Some(Provenance::Tty(ref t)) if t.user == "owner"));
    assert_eq!(line.src.cli.as_deref(), Some("ask.answer"));
    assert_eq!(line.src.app, None);
}

#[test]
fn app_owner_ops_refuse_agent_env_and_a_missing_ancestor_walk() {
    let w = world();
    let r = registry();
    let marked = app_ctx(&w, &[("CLAUDECODE", "1")]);
    let mut unchecked = w.ctx_for(w.env(&[], false));
    unchecked.set_surface(Surface::App);
    let mut agent_child = w.ctx_for(w.env(&[], false).with_ancestry(Some("claude".into())));
    agent_child.set_surface(Surface::App);
    for (ctx, why) in [
        (&marked, "an agent marker"),
        (&unchecked, "no ancestor walk"),
        (&agent_child, "an agent host among the ancestors"),
    ] {
        assert!(!ctx.caps.owner_act, "{why}");
        for (name, input) in owner_calls() {
            let err = r.run_json(ctx, name, input).expect_err(name);
            assert_eq!(err.code, ErrorCode::OwnerOnly, "{why}: {name}: {}", err.message);
        }
        let err = HoldOp::run(ctx, HoldInput::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::OwnerOnly, "{why}: hold body");
    }
    assert_eq!(owner_acts(&w), 0, "nothing recorded");
}

fn refusal(w: &World, minutes: i64, id: &str, code: &str, paths: &[&str]) {
    let mut r = MergeRefused::default();
    r.id = id.into();
    r.code = code.into();
    r.paths = paths.iter().map(|p| (*p).to_string()).collect();
    w.event(minutes, Event::MergeRefused(r));
}

fn allow(w: &World, minutes: i64, id: &str, paths: &[&str]) {
    let mut a = World::act(ActKind::AllowProtected);
    a.id = Some(id.into());
    a.paths = paths.iter().map(|p| (*p).to_string()).collect();
    w.owner_act(minutes, a);
}

fn protected(w: &World) -> Vec<(String, Vec<String>)> {
    owner_state(w)
        .protected
        .into_iter()
        .map(|r| {
            assert_eq!(r.code, "PROTECTED_PATH_TOUCHED");
            (r.id, r.paths)
        })
        .collect()
}

fn req(id: &str, paths: &[&str]) -> (String, Vec<String>) {
    (id.to_string(), paths.iter().map(|p| (*p).to_string()).collect())
}

#[test]
fn owner_state_derives_protected_requests() {
    let w = world();
    assert!(protected(&w).is_empty());
    assert!(
        serde_json::to_value(owner_state(&w))
            .unwrap()
            .get("protected")
            .is_none()
    );

    refusal(
        &w,
        1,
        "G1-S1",
        "PROTECTED_PATH_TOUCHED",
        &["caster.toml", ".caster/hooks/pre-commit"],
    );
    refusal(&w, 2, "G1-S2", "PROTECTED_PATH_TOUCHED", &["AGENTS.md"]);
    // Another refusal code is no protected request.
    refusal(&w, 3, "G1-S3", "REVIEW_STALE", &[]);
    let state = owner_state(&w);
    assert_eq!(state.protected[0].at, w.now() + chrono::Duration::minutes(1));
    assert_eq!(
        protected(&w),
        [
            req("G1-S1", &["caster.toml", ".caster/hooks/pre-commit"]),
            req("G1-S2", &["AGENTS.md"])
        ]
    );

    // An act that covers only part of the paths, or names another slice, leaves the request open.
    allow(&w, 4, "G1-S1", &["caster.toml"]);
    allow(&w, 5, "G1-S9", &["**"]);
    // An act without provenance is no owner act.
    let mut forged = World::act(ActKind::AllowProtected);
    forged.id = Some("G1-S1".into());
    w.event(6, Event::OwnerAct(forged));
    assert_eq!(protected(&w).len(), 2);

    // An act covering the rest answers it.
    allow(&w, 7, "G1-S1", &[".caster/**"]);
    assert_eq!(protected(&w), [req("G1-S2", &["AGENTS.md"])]);

    // A merge of the slice ends its request.
    let mut m = MergedEvent::default();
    m.id = "G1-S2".into();
    w.event(8, Event::Merged(m));
    assert!(protected(&w).is_empty());

    // A later refusal opens a new request; only acts after it count, and the latest refusal per slice wins.
    refusal(&w, 9, "G1-S1", "PROTECTED_PATH_TOUCHED", &["docs/process/plan.toml"]);
    refusal(&w, 10, "G1-S1", "PROTECTED_PATH_TOUCHED", &["caster.toml"]);
    assert_eq!(protected(&w), [req("G1-S1", &["caster.toml"])]);
    let mut text = String::new();
    let out = OwnerStateOp::run(&w.ctx(), OwnerStateInput::default()).unwrap();
    caster_op::RenderText::render_text(&out, &mut text, &caster_op::RenderOpts::default());
    assert!(
        text.contains("protected request G1-S1: caster.toml (refused "),
        "{text}"
    );

    // An app allow-protected answers it like a terminal one.
    let ctx = app_ctx(&w, &[]);
    registry()
        .run_json(
            &ctx,
            "allow-protected",
            json!({"id": "G1-S1", "paths": ["caster.toml"]}),
        )
        .expect("allow-protected from the app");
    assert!(protected(&w).is_empty());
}

#[test]
fn queue_uses_the_local_date_and_still_reads_utc_named_files() {
    use caster_contracts::input::{QueueNoteInput, QueueShowInput};
    use caster_state::{QueueNoteOp, QueueShowOp};
    let w = world();
    let ctx = w.ctx();
    // The wiring through the ops: the date and time of the test clock in this machine's zone. That the zone is
    // applied at all is proven with fixed offsets by the unit test `queue_note_and_show_use_the_owner_zone`.
    let local = w.now().with_timezone(&chrono::Local);
    let date = local.format("%Y-%m-%d").to_string();

    let mut i = QueueNoteInput::default();
    i.text = "look at the parser".into();
    let note = QueueNoteOp::run(&ctx, i).expect("queue note").0;
    assert_eq!(note.date, date);
    assert_eq!(note.line, format!("- {} look at the parser", local.format("%H:%M")));
    assert!(note.path.ends_with(&format!("{date}.md")), "{}", note.path);

    let shown = QueueShowOp::run(&ctx, QueueShowInput::default()).expect("queue show").0;
    assert_eq!(
        (shown.date.as_str(), shown.notes.clone()),
        (date.as_str(), vec![note.line.clone()])
    );

    // A file written before, named by its UTC date, still reads by that date.
    std::fs::write(w.ops.join("queue").join("2026-11-16.md"), "- 01:11 written in UTC\n").expect("write");
    let mut i = QueueShowInput::default();
    i.date = Some("2026-11-16".into());
    let old = QueueShowOp::run(&ctx, i).expect("queue show --date").0;
    assert_eq!(old.notes, ["- 01:11 written in UTC"]);
}
