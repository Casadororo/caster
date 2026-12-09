//! Owner acts (architecture §7.2): refused under an agent marker and without a terminal, through the registry's
//! wrappers and in the op bodies; recorded with a TTY provenance otherwise. From the desktop app's surface they
//! are recorded with the `app` provenance and take effect everywhere (app.md §3.10, §4.2), and `owner state`
//! lists the protected requests that wait for the owner.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::input::{AskAddInput, GoInput, HoldInput, OwnerStateInput};
use caster_contracts::ledger::{
    ActKind, AppProvenance, CharterOpened, Event, LedgerLine, MergeRefused, MergedEvent, OwnerAct, Provenance, Source,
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
        ("request", json!({"to": ["head"], "text": "plan the next milestone"})),
        ("cancel", json!({"request": "R1"})),
        (
            "charter.open",
            json!({"specialist": "alpha", "goal": "tighten the canon", "commit": true}),
        ),
        ("baseline.accept", json!({"id": "G1-S1", "sha": "0a1b2c3d"})),
        ("machine", json!({})),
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
    // Specialists §8: the machine act takes no argument and records nothing but itself.
    let out = r.run_json(&ctx, "machine", json!({})).expect("machine");
    assert_eq!(out.json["act"]["act"], "machine", "{}", out.json);
    assert_eq!(out.json["recorded"], true);
    let acts: Vec<_> = w
        .ledger()
        .into_iter()
        .filter_map(|l| match l.event {
            Event::OwnerAct(a) => Some(a),
            _ => None,
        })
        .collect();
    assert_eq!(acts.len(), 4);
    assert_eq!(acts[3].act, ActKind::Machine);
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
    let scope = caster_core::config::CharterScope::of(&caster_contracts::config::ProjectConfig::default()).unwrap();
    assert!(caster_core::owner::allowed_protected(
        &w.ledger(),
        "G1-S1",
        &["caster.toml".to_string()],
        &scope,
        ""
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

/// A proof job's step record whose worker is this test process, by its pid and start time.
fn proof_job_running(w: &World) {
    use caster_contracts::engine::{StepJob, StepKind, StepRecord, StepState};
    let me = std::process::id();
    let mut job = StepJob::default();
    job.pid = Some(me);
    job.pid_started = Some(caster_io::proc::process_started(me).expect("this process runs"));
    let mut r = StepRecord::default();
    r.step = "20261101-2-proof-G1-S1".into();
    r.kind = StepKind::Proof;
    r.slice = Some("G1-S1".into());
    r.state = StepState::Running;
    r.job = Some(job);
    let path = caster_io::opsfs::steps_dir(&w.ops).join(format!("{}.json", r.step));
    caster_io::opsfs::write_json(&path, &r).unwrap();
}

/// The op itself refuses an Allow from the app while a proof job runs (`RUN_ACTIVE`, nothing recorded), right
/// before it writes the line; the terminal's Allow and the app's other acts do not wait (specialists §7.9).
#[test]
fn allow_protected_op_waits_for_a_proof_job_from_the_app_only() {
    let w = world();
    proof_job_running(&w);
    let r = registry();
    let allow = json!({"id": "G1-S1", "paths": ["caster.toml"]});
    let err = r
        .run_json(&app_ctx(&w, &[]), "allow-protected", allow.clone())
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::RunActive, "{}", err.message);
    assert!(err.message.contains("a proof job is running"), "{}", err.message);
    assert_eq!(owner_acts(&w), 0, "nothing recorded");
    r.run_json(&app_ctx(&w, &[]), "hold", json!({}))
        .expect("a hold from the app does not wait");
    r.run_json(&owner_terminal(&w), "allow-protected", allow)
        .expect("the terminal's Allow does not wait");
    let kinds: Vec<ActKind> = act_lines(&w).into_iter().map(|(_, a)| a.act).collect();
    assert_eq!(kinds, [ActKind::Hold, ActKind::AllowProtected]);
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

// ---------------------------------------------------------------------------------------------------------------
// Requests (specialists §5.1): `request` and `cancel` are owner acts with the ledger as their only record.

/// A fixture team: the Head and two specialists, one of them retired (schema 2).
fn team_world() -> World {
    World::new(caster_testkit::FixtureRepo::new("main").config(&team_config()))
}

/// The config of [`team_world`].
fn team_config() -> String {
    let team = r#"[specialists.head]
name = "Lead"
slices = ["CORE*"]
charter = "CORE0"
owns = ["src/core/**"]

[specialists.alpha]
name = "Ana Maria"
slices = ["DOC*"]
charter = "DOC0"
owns = ["docs/**"]

[specialists.beta]
name = "Bruno"
slices = ["UI*"]
charter = "UI0"
owns = ["ui/**"]
paused = true
"#;
    config(team).replacen("schema = 1", "schema = 2", 1)
}

fn owner_terminal(w: &World) -> Ctx {
    let ctx = w.ctx_for(w.env(&[("USERNAME", "owner")], true));
    assert!(ctx.caps.owner_act);
    ctx
}

fn open_ids(w: &World) -> Vec<String> {
    caster_core::owner::open_requests(&w.ledger())
        .iter()
        .filter_map(|a| a.request.clone())
        .collect()
}

#[test]
fn request_records_act_with_tty_provenance() {
    let w = team_world();
    let ctx = owner_terminal(&w);
    let r = registry();
    // Names resolve by ID or display name (case and spaces aside), each once, in the order given.
    let out = r
        .run_json(
            &ctx,
            "request",
            json!({"to": ["ana  maria", "Lead", "alpha"], "text": "  split the guide\ninto two chapters  "}),
        )
        .expect("request");
    assert_eq!(out.json["recorded"], true, "{}", out.json);
    assert_eq!(out.json["act"]["request"], "R1", "{}", out.json);
    // The Head answers to `head` too; the next request takes the next ID.
    let out = r
        .run_json(
            &ctx,
            "request",
            json!({"to": ["HEAD"], "text": "plan the next milestone"}),
        )
        .expect("request to the Head");
    assert_eq!(out.json["act"]["request"], "R2");
    // Under --plan the ID is shown and nothing is written.
    let mut plan = owner_terminal(&w);
    plan.opts.plan = true;
    let out = r
        .run_json(&plan, "request", json!({"to": ["head"], "text": "x"}))
        .expect("planned request");
    assert_eq!(out.json["recorded"], false);
    assert_eq!(out.json["act"]["request"], "R3");

    let acts = act_lines(&w);
    assert_eq!(acts.len(), 2);
    let (line, a) = &acts[0];
    assert_eq!(a.act, ActKind::Request);
    assert_eq!(a.request.as_deref(), Some("R1"));
    assert_eq!(a.to, ["alpha", "head"]);
    assert_eq!(a.text.as_deref(), Some("split the guide\ninto two chapters"));
    assert!(matches!(&a.provenance, Some(Provenance::Tty(t)) if t.user == "owner"));
    assert_eq!(line.src.cli.as_deref(), Some("request"));
    let v = serde_json::to_value(line).unwrap();
    assert_eq!(v["kind"], "owner.act", "{v}");
    assert_eq!(v["act"], "request", "{v}");
    assert_eq!(acts[1].1.to, ["head"]);
    assert_eq!(open_ids(&w), ["R1", "R2"]);

    // The app records the same act with its own provenance.
    let out = r
        .run_json(
            &app_ctx(&w, &[]),
            "request",
            json!({"to": ["alpha"], "text": "a glossary"}),
        )
        .expect("request from the app");
    assert_eq!(out.json["act"]["request"], "R3");
    assert_eq!(
        act_lines(&w)[2].1.provenance,
        Some(Provenance::App(AppProvenance::default()))
    );

    // A project with no specialists has the Head alone.
    let w = world();
    let out = r
        .run_json(
            &owner_terminal(&w),
            "request",
            json!({"to": ["head"], "text": "plan the next milestone"}),
        )
        .expect("request to the Head alone");
    assert_eq!(out.json["act"]["to"], json!(["head"]));
}

#[test]
fn request_text_with_secret_refused() {
    let w = team_world();
    let ctx = owner_terminal(&w);
    // Assembled at run time, so this file holds no value the lint would refuse.
    let secret = format!("{}{}", "gsk_", "abcdefghijklmnopqrstuvwxyz012345");
    let err = registry()
        .run_json(
            &ctx,
            "request",
            json!({"to": ["alpha"], "text": format!("use the key {secret}")}),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::SecretDetected, "{}", err.message);
    // A text over one ledger line is refused before anything is written, never cut.
    let err = registry()
        .run_json(&ctx, "request", json!({"to": ["alpha"], "text": "word ".repeat(1000)}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage, "{}", err.message);
    assert!(err.message.contains("over the 4096-byte limit"), "{}", err.message);
    let err = registry()
        .run_json(&ctx, "request", json!({"to": ["alpha"], "text": "  \n "}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage, "{}", err.message);
    assert_eq!(owner_acts(&w), 0, "nothing recorded");
}

#[test]
fn request_to_unknown_name_is_not_found() {
    let w = team_world();
    let ctx = owner_terminal(&w);
    let r = registry();
    // One unknown name refuses the whole request; the error points at a forgotten quote.
    let err = r
        .run_json(&ctx, "request", json!({"to": ["alpha", "split"], "text": "the guide"}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound, "{}", err.message);
    assert!(
        err.message.contains("\"split\"") && err.message.contains("quote"),
        "{}",
        err.message
    );
    // Without specialists only the Head answers.
    let err = r
        .run_json(
            &owner_terminal(&world()),
            "request",
            json!({"to": ["alpha"], "text": "x"}),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound, "{}", err.message);
    // A retired specialist starts nothing, so it takes no request.
    for name in ["beta", "Bruno"] {
        let err = r
            .run_json(&ctx, "request", json!({"to": [name], "text": "x"}))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage, "{name}: {}", err.message);
        assert!(err.message.contains("retired"), "{}", err.message);
    }
    let err = r.run_json(&ctx, "request", json!({"to": [], "text": "x"})).unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage, "{}", err.message);
    assert_eq!(owner_acts(&w), 0, "nothing recorded");
}

#[test]
fn cancel_names_an_open_request() {
    let w = team_world();
    let ctx = owner_terminal(&w);
    let r = registry();
    for text in ["one", "two"] {
        r.run_json(&ctx, "request", json!({"to": ["head"], "text": text}))
            .expect("request");
    }
    // Under --plan the cancel is shown and nothing is written.
    let mut plan = owner_terminal(&w);
    plan.opts.plan = true;
    let out = r
        .run_json(&plan, "cancel", json!({"request": "R2"}))
        .expect("planned cancel");
    assert_eq!(out.json["recorded"], false);
    assert_eq!(open_ids(&w), ["R1", "R2"]);
    // Any written form of the ID; the act records the canonical one.
    let out = r.run_json(&ctx, "cancel", json!({"request": "r002"})).expect("cancel");
    assert_eq!(out.json["act"]["request"], "R2", "{}", out.json);
    let (line, a) = act_lines(&w).pop().unwrap();
    assert_eq!((a.act, a.request.as_deref()), (ActKind::Cancel, Some("R2")));
    assert!(a.to.is_empty() && a.text.is_none());
    assert_eq!(line.src.cli.as_deref(), Some("cancel"));
    assert_eq!(open_ids(&w), ["R1"]);

    // A second cancel, an unknown request and a malformed ID are refused, and record nothing.
    for (id, code, says) in [
        ("R2", ErrorCode::NotFound, "cancelled already"),
        ("R3", ErrorCode::NotFound, "no request R3"),
        ("Q1", ErrorCode::Usage, "not a request ID"),
        ("R0", ErrorCode::Usage, "not a request ID"),
    ] {
        let err = r.run_json(&ctx, "cancel", json!({"request": id})).unwrap_err();
        assert_eq!(err.code, code, "{id}: {}", err.message);
        assert!(err.message.contains(says), "{id}: {}", err.message);
    }
    // A request line without a provenance is no request: it cannot be cancelled, and its ID is not given again.
    let mut forged = World::act(ActKind::Request);
    forged.request = Some("R3".into());
    w.event(1, Event::OwnerAct(forged));
    let err = r.run_json(&ctx, "cancel", json!({"request": "R3"})).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound, "{}", err.message);
    let out = r
        .run_json(&ctx, "request", json!({"to": ["head"], "text": "three"}))
        .expect("request");
    assert_eq!(out.json["act"]["request"], "R4");
    assert_eq!(
        act_lines(&w).len(),
        5,
        "two requests, one cancel, the forged line, one request"
    );
}

/// The team of [`team_world`] holding a quote over 2 tasks for the owner's go.
fn quote_world() -> World {
    let cfg = format!("{}\n[owner]\nquote_hold_over = 2\n", team_config());
    World::new(caster_testkit::FixtureRepo::new("main").config(&cfg))
}

/// Intake's outcome for `request`, as the engine records it: the `request.planned` line of `step` naming `slices`, and
/// the plan waiting in `@ops/engine/plan.json`.
fn intake_planned(w: &World, request: &str, step: &str, slices: &[&str]) {
    let mut p = caster_contracts::ledger::RequestPlanned::default();
    p.request = request.into();
    p.step = step.into();
    p.slices = slices.iter().map(|s| s.to_string()).collect();
    caster_io::ledger::Ledger::open(&w.ops)
        .unwrap()
        .append_at(w.now(), Event::RequestPlanned(p), Source::engine())
        .unwrap();
    let mut plan = caster_contracts::engine::EnginePlan::default();
    plan.v = 1;
    plan.step = step.into();
    plan.slices = slices
        .iter()
        .map(|id| {
            let mut e = caster_contracts::engine::PlanEntry::new(*id, "a slice", Vec::new());
            e.request = request.into();
            e
        })
        .collect();
    caster_io::opsfs::write_json(&caster_state::engine::plan_path(&w.ops), &plan).unwrap();
}

fn plan_waits(w: &World) -> bool {
    caster_state::engine::plan_path(&w.ops).exists()
}

/// Specialists §5.1 (GAP.b): the owner cancels a request whose quote waits for the go. Owner state lists it with its
/// quote beside the open requests. The cancel is refused while one of its slices is in the plan, and under `--plan`
/// it writes nothing; recorded, it removes the plan file, the request leaves the list, and neither a second cancel,
/// a go nor a `slice new` of it goes through. A quote whose slice has started, or that a go let on, is not cancelled.
#[test]
fn cancel_drops_a_held_quote_until_its_slices_start() {
    let w = quote_world();
    let ctx = owner_terminal(&w);
    let r = registry();
    for text in ["the guide and the hook", "a page", "a test"] {
        r.run_json(&ctx, "request", json!({"to": ["head"], "text": text}))
            .expect("request");
    }
    intake_planned(&w, "R1", "20260101-0001-plan", &["CORE1-S1", "CORE1-S2", "CORE1-S3"]);
    let state = owner_state(&w);
    let rows: Vec<(&str, Option<u32>)> = state
        .requests
        .iter()
        .map(|q| (q.id.as_str(), q.quote.as_ref().map(|q| q.tasks)))
        .collect();
    assert_eq!(rows, [("R1", Some(3)), ("R2", None), ("R3", None)]);
    let q = state.requests[0].quote.as_ref().unwrap();
    assert!(q.go && q.hold_over == 2 && q.eta_min.is_none(), "{q:?}");
    let mut text = String::new();
    let out = OwnerStateOp::run(&w.ctx(), OwnerStateInput::default()).unwrap();
    caster_op::RenderText::render_text(&out, &mut text, &caster_op::RenderOpts::default());
    for says in [
        "request R1 to head, its quote of 3 tasks waits for your go: the guide and the hook\n",
        "request R2 to head, open: a page\n",
    ] {
        assert!(text.contains(says), "{says}{text}");
    }
    // The card names the quote that waits, for the app to read owner state by.
    let card = caster_state::card(&w.ctx()).unwrap();
    assert_eq!((card.owner.quote_waiting.as_str(), card.owner.open_requests), ("R1", 2));
    assert!(
        caster_state::card_text(&card).contains("Quote: R1's slices wait for the owner's go."),
        "{}",
        caster_state::card_text(&card)
    );
    assert_eq!(
        (state.requests[0].text.as_str(), state.requests[0].to.as_slice()),
        ("the guide and the hook", ["head".to_string()].as_slice())
    );

    // One of its slices in the plan: refused, nothing written, the plan file kept.
    w.plan_file("[[slice]]\nid = \"CORE1-S2\"\ntitle = \"a slice\"\n");
    let err = r.run_json(&ctx, "cancel", json!({"request": "R1"})).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound, "{}", err.message);
    assert!(
        err.message.contains("its slice CORE1-S2 is in the plan or has started"),
        "{}",
        err.message
    );
    assert!(plan_waits(&w));
    w.plan_file("");
    let mut plan = owner_terminal(&w);
    plan.opts.plan = true;
    let out = r
        .run_json(&plan, "cancel", json!({"request": "R1"}))
        .expect("planned cancel");
    assert_eq!(out.json["recorded"], false);
    assert!(plan_waits(&w), "--plan removes nothing");
    assert_eq!(act_lines(&w).len(), 3, "the three requests only");

    let out = r.run_json(&ctx, "cancel", json!({"request": "r1"})).expect("cancel");
    assert_eq!(out.json["recorded"], true);
    let (_, a) = act_lines(&w).pop().unwrap();
    assert_eq!((a.act, a.request.as_deref()), (ActKind::Cancel, Some("R1")));
    assert!(!plan_waits(&w), "the held plan is dropped");
    let ids: Vec<String> = owner_state(&w).requests.into_iter().map(|q| q.id).collect();
    assert_eq!(ids, ["R2", "R3"]);
    assert_eq!(caster_state::card(&w.ctx()).unwrap().owner.quote_waiting, "");
    for (op, input, says) in [
        ("cancel", json!({"request": "R1"}), "cancelled already"),
        ("go", json!({"request": "R1"}), "R1 was cancelled"),
    ] {
        let err = r.run_json(&ctx, op, input).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound, "{op}: {}", err.message);
        assert!(err.message.contains(says), "{op}: {}", err.message);
    }
    let err = r
        .run_json(
            &ctx,
            "slice.new",
            json!({"id": "CORE1-S1", "title": "a slice", "request": "R1"}),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::TxnConflict, "{}", err.message);
    assert!(err.message.contains("the owner cancelled R1"), "{}", err.message);

    // R2's quote with a step started for one of its slices: refused.
    intake_planned(&w, "R2", "20260101-0002-plan", &["CORE2-S1", "CORE2-S2", "CORE2-S3"]);
    let mut started = caster_contracts::ledger::StepStarted::default();
    started.slice = Some("CORE2-S3".into());
    w.event(1, Event::StepStarted(started));
    let err = r.run_json(&ctx, "cancel", json!({"request": "R2"})).unwrap_err();
    assert!(
        err.message.contains("its slice CORE2-S3 is in the plan or has started"),
        "{}",
        err.message
    );
    assert!(plan_waits(&w));
    // Once a go lets it on, it waits for no go: refused, and no longer listed.
    r.run_json(&ctx, "go", json!({"request": "R2"})).expect("go");
    let err = r.run_json(&ctx, "cancel", json!({"request": "R2"})).unwrap_err();
    assert!(
        err.message
            .contains("intake has taken it in, and its quote waits for no go"),
        "{}",
        err.message
    );
    let ids: Vec<String> = owner_state(&w).requests.into_iter().map(|q| q.id).collect();
    assert_eq!(ids, ["R3"]);
    assert!(plan_waits(&w));
}

// Charter slices (specialists §9.3): opened only by the owner's `charter open`, never by `slice new` or a plan.

/// The team of [`team_world`] with `DOC0-S1` and `DOC0-S2` planned and committed, and a `charter.opened` record of
/// `DOC0-S3`, whose plan entry is gone.
fn charter_world() -> World {
    let r = caster_testkit::FixtureRepo::new("main")
        .config(&team_config())
        .plan("DOC0", &["DOC0-S1", "DOC0-S2"]);
    let w = World::new(r);
    let mut c = CharterOpened::default();
    c.id = "DOC0-S3".into();
    c.specialist = "alpha".into();
    c.act = "2026-01-01T00:00:00Z".into();
    w.event(-5, Event::CharterOpened(c));
    w
}

fn plan_of(w: &World) -> caster_contracts::flow::Plan {
    let rel = w.repo.project_config().paths.plan.clone();
    let text = std::fs::read_to_string(w.root().join(rel)).unwrap_or_default();
    caster_formats::plan::parse(&text).unwrap()
}

fn opened(w: &World) -> Vec<(LedgerLine, CharterOpened)> {
    w.ledger()
        .into_iter()
        .filter_map(|l| match l.event.clone() {
            Event::CharterOpened(c) => Some((l, c)),
            _ => None,
        })
        .collect()
}

#[test]
fn charter_open_records_act_and_adds_next_slice() {
    let w = charter_world();
    let ctx = owner_terminal(&w);
    let r = registry();
    let entry = r.get("charter.open").expect("registered");
    let schema = (entry.output_schema)().to_value();
    let validator = jsonschema::validator_for(&schema).expect("the output schema compiles");

    // Under --plan the next ID is shown and nothing is written.
    let mut plan = owner_terminal(&w);
    plan.opts.plan = true;
    let out = r
        .run_json(&plan, "charter.open", json!({"specialist": "alpha", "goal": "x"}))
        .expect("planned charter open");
    assert_eq!(
        (out.json["recorded"].clone(), out.json["slice"]["id"].clone()),
        (json!(false), json!("DOC0-S4"))
    );
    assert_eq!(
        (owner_acts(&w), opened(&w).len()),
        (0, 1),
        "nothing written under --plan"
    );

    // By display name; the next step past the plan's and the ledger's, the goal on one line as the title.
    let out = r
        .run_json(
            &ctx,
            "charter.open",
            json!({"specialist": "ana  maria", "goal": "  tighten\nthe canon  "}),
        )
        .expect("charter open");
    let errors: Vec<String> = validator.iter_errors(&out.json).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "{errors:?}\n{}", out.json);
    assert!(
        out.text.contains("act charter alpha tighten the canon (tty) recorded"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("DOC0-S4") && out.text.contains(" in docs/process/plan.toml"),
        "{}",
        out.text
    );
    assert_eq!(out.json["recorded"], true, "{}", out.json);
    assert_eq!(out.json["slice"]["id"], "DOC0-S4");
    assert_eq!(out.json["slice"]["title"], "tighten the canon");
    assert_eq!(
        out.json["slice"]["goal"], "tighten the canon",
        "the goal, for the brief"
    );
    assert_eq!(out.json["plan_path"], "docs/process/plan.toml");
    assert!(out.json.get("sha").is_none(), "no commit asked for: {}", out.json);

    let (line, a) = act_lines(&w).pop().unwrap();
    assert_eq!(a.act, ActKind::Charter);
    assert_eq!(a.specialist.as_deref(), Some("alpha"), "the ID, not the name typed");
    assert_eq!(
        a.reason.as_deref(),
        Some("tighten the canon"),
        "on one line, as the title"
    );
    assert!(matches!(&a.provenance, Some(Provenance::Tty(t)) if t.user == "owner"));
    assert_eq!(line.src.cli.as_deref(), Some("charter.open"));
    let records = opened(&w);
    let (rec_line, rec) = records.last().unwrap();
    assert_eq!((rec.id.as_str(), rec.specialist.as_str()), ("DOC0-S4", "alpha"));
    let act_ts = serde_json::to_value(line.ts).unwrap();
    assert_eq!(json!(rec.act), act_ts, "the record names its act by the act line's ts");
    assert_eq!(rec_line.src.cli.as_deref(), Some("charter.open"));
    let all = w.ledger();
    let at = |kind: &str| all.iter().rposition(|l| l.event.kind() == kind).unwrap();
    assert!(at("owner.act") < at("charter.opened"), "the act comes first");
    let planned = plan_of(&w);
    let s = planned.slice.iter().find(|s| s.id == "DOC0-S4").expect("planned");
    assert_eq!(s.title, "tighten the canon");
    assert_eq!(s.goal, "tighten the canon", "the brief step quotes it");
    assert!(s.depends.is_empty());
    assert_eq!(s.executor, caster_core::conventions::PRIMARY_EXECUTOR);

    // The Head's charter, and a retired specialist's (its slice starts nothing while it is paused).
    let out = r
        .run_json(
            &ctx,
            "charter.open",
            json!({"specialist": "head", "goal": "add an instrument"}),
        )
        .expect("the Head's charter");
    assert_eq!(out.json["slice"]["id"], "CORE0-S1");
    let out = r
        .run_json(
            &ctx,
            "charter.open",
            json!({"specialist": "beta", "goal": "fix the exam"}),
        )
        .expect("a retired specialist's charter");
    assert_eq!(out.json["slice"]["id"], "UI0-S1");
    // A second opening takes the next step again.
    let out = r
        .run_json(
            &ctx,
            "charter.open",
            json!({"specialist": "alpha", "goal": "and the notes"}),
        )
        .expect("again");
    assert_eq!(out.json["slice"]["id"], "DOC0-S5");

    // From the app, with its provenance; with --commit, the plan commit names the slice.
    let out = r
        .run_json(
            &app_ctx(&w, &[]),
            "charter.open",
            json!({"specialist": "alpha", "goal": "split the standards", "commit": true}),
        )
        .expect("charter open from the app, committed");
    assert_eq!(out.json["slice"]["id"], "DOC0-S6");
    assert_eq!(
        act_lines(&w).last().unwrap().1.provenance,
        Some(Provenance::App(AppProvenance::default()))
    );
    let sha = out.json["sha"].as_str().expect("a commit").to_string();
    assert_eq!(sha, w.repo.head());
    assert_eq!(out.json["subject"], "Plan DOC0: split the standards");
    let body = w.repo.git(&["log", "-1", "--format=%B"]);
    assert!(body.contains("Caster-Plan: DOC0-S6"), "{body}");
    let ids: Vec<String> = opened(&w).into_iter().map(|(_, c)| c.id).collect();
    assert_eq!(ids, ["DOC0-S3", "DOC0-S4", "CORE0-S1", "UI0-S1", "DOC0-S5", "DOC0-S6"]);
}

#[test]
fn charter_open_refuses_what_it_cannot_open() {
    let r = registry();
    let w = charter_world();
    let ctx = owner_terminal(&w);
    let long = "x".repeat(201);
    for (input, code, says) in [
        (
            json!({"specialist": "nobody", "goal": "x"}),
            ErrorCode::NotFound,
            "no specialist",
        ),
        (
            json!({"specialist": "alpha", "goal": "  \n "}),
            ErrorCode::Usage,
            "goal is required",
        ),
        (
            json!({"specialist": "alpha", "goal": long}),
            ErrorCode::Usage,
            "at most 200",
        ),
    ] {
        let err = r.run_json(&ctx, "charter.open", input.clone()).unwrap_err();
        assert_eq!(err.code, code, "{input}: {}", err.message);
        assert!(err.message.contains(says), "{input}: {}", err.message);
    }
    // Assembled at run time, so this file holds no value the lint would refuse.
    let secret = format!("{}{}", "gsk_", "abcdefghijklmnopqrstuvwxyz012345");
    let goal = format!("use the key {secret}");
    assert!(
        r.run_json(&ctx, "charter.open", json!({"specialist": "alpha", "goal": goal}))
            .is_err(),
        "a secret in the goal"
    );
    assert_eq!((owner_acts(&w), opened(&w).len()), (0, 1), "nothing recorded");
    assert_eq!(plan_of(&w).slice.len(), 2, "nothing planned");

    // A project with no specialists has no charter to open, not even the Head's.
    let w = world();
    let err = r
        .run_json(
            &owner_terminal(&w),
            "charter.open",
            json!({"specialist": "head", "goal": "x"}),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound, "{}", err.message);
    assert_eq!(owner_acts(&w), 0);
}

#[test]
fn slice_new_refuses_charter_track_id() {
    let w = charter_world();
    let ctx = owner_terminal(&w);
    let r = registry();
    // Every charter ID by its shape: a chartered track's step or the track itself, and a track no one charters.
    for id in ["DOC0-S9", "DOC0", "CORE0-S1", "ZED0-S1"] {
        for commit in [false, true] {
            let err = r
                .run_json(&ctx, "slice.new", json!({"id": id, "title": "sneak", "commit": commit}))
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::Usage, "{id}: {}", err.message);
            assert!(err.message.contains("caster charter open"), "{id}: {}", err.message);
        }
    }
    assert_eq!(plan_of(&w).slice.len(), 2, "nothing planned");
    // Other steps of a charter track, and other tracks, are slice new's as before.
    for id in ["DOC1-S1", "DOC0-W1", "DOC10-S1"] {
        r.run_json(&ctx, "slice.new", json!({"id": id, "title": "work"}))
            .unwrap_or_else(|e| panic!("{id}: {}", e.message));
    }
    assert_eq!(plan_of(&w).slice.len(), 5);
}

/// The opening path refuses by itself, for a caller that skips the op (the hire will call it): without the owner
/// capability, and in an agent's environment even when that capability holds (a role hint is no agent marker).
#[test]
fn charter_opening_refuses_without_the_owner_capability() {
    use caster_state::charter::CharterOpening;
    let w = charter_world();
    let act = || {
        let mut a = World::act(ActKind::Charter);
        a.specialist = Some("alpha".into());
        a
    };
    let marked = w.ctx_for(w.env(&[("CLAUDECODE", "1")], true));
    let err = CharterOpening::begin(&marked, "charter.open", act())
        .err()
        .expect("refused");
    assert_eq!(err.code, ErrorCode::OwnerOnly, "{}", err.message);
    let lane = w.ctx_for(w.env(&[("CASTER_ROLE", "lane")], true));
    assert!(lane.caps.owner_act);
    let err = CharterOpening::begin(&lane, "charter.open", act())
        .err()
        .expect("refused");
    assert_eq!(err.code, ErrorCode::PolicyDenied, "{}", err.message);
    assert_eq!((owner_acts(&w), opened(&w).len()), (0, 1), "nothing recorded");
}

/// The charter path the hire uses (`StateCharter`): one act for the list, each slice the next step of its track, the
/// `after` entries resolved to this opening's IDs; and an act that names a commit opens once, checked under the lock.
#[test]
fn charter_path_opens_a_list_once_per_act_commit() {
    use caster_op::{CharterPath, CharterSlice};
    use caster_state::charter::StateCharter;
    let w = charter_world();
    let ctx = owner_terminal(&w);
    let hire = || {
        let mut a = World::act(ActKind::Hire);
        a.specialist = Some("alpha".into());
        a.sha = Some("0123456789abcdef0123456789abcdef01234567".into());
        a
    };
    let slice = |specialist: &str, title: &str, goal: &str, after: Vec<usize>| {
        let mut s = CharterSlice::default();
        s.specialist = specialist.into();
        s.title = title.into();
        s.goal = goal.into();
        s.after = after;
        s
    };
    let before = owner_acts(&w);
    // A goal over the limit is refused, whichever slice holds it, before anything is written.
    let long = "x".repeat(caster_state::charter::GOAL_MAX + 1);
    let err = StateCharter
        .open(
            &ctx,
            "specialist.hire",
            hire(),
            &[
                slice("alpha", "first", "", vec![]),
                slice("alpha", "second", &long, vec![0]),
            ],
            false,
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage, "{}", err.message);
    assert!(err.message.contains("goal"), "{}", err.message);
    assert_eq!(
        (owner_acts(&w), plan_of(&w).slice.len()),
        (before, 2),
        "nothing written"
    );
    let list = [
        slice("head", "an instrument", "Measures one thing.", vec![]),
        slice(
            "alpha",
            "first",
            "\r\n  Read the dossier.\r\nWrite\u{200B} the \u{202E}canon.\u{1b}[0m\u{E0041}  \n\n",
            vec![],
        ),
        slice("alpha", "second", "", vec![1, 0]),
    ];
    let done = StateCharter
        .open(&ctx, "specialist.hire", hire(), &list, false)
        .expect("opens");
    assert!(done.recorded);
    let got: Vec<(String, Vec<String>)> = done.slices.iter().map(|s| (s.id.clone(), s.depends.clone())).collect();
    assert_eq!(
        got,
        [
            ("CORE0-S1".to_string(), vec![]),
            ("DOC0-S4".to_string(), vec![]),
            (
                "DOC0-S5".to_string(),
                vec!["DOC0-S4".to_string(), "CORE0-S1".to_string()]
            ),
        ],
        "DOC0-S3 has a record already"
    );
    // Each slice keeps its own goal in its plan entry, as a plan holds one: `\n` breaks, no control, invisible or
    // bidi character, no blank line first or last, no trailing blanks.
    let goals: Vec<(String, String)> = plan_of(&w).slice.into_iter().skip(2).map(|s| (s.id, s.goal)).collect();
    let want: Vec<(String, String)> = [
        ("CORE0-S1", "Measures one thing."),
        ("DOC0-S4", "  Read the dossier.\nWrite the canon.[0m"),
        ("DOC0-S5", ""),
    ]
    .into_iter()
    .map(|(id, g)| (id.to_string(), g.to_string()))
    .collect();
    assert_eq!(goals, want, "the goals, each with its own slice");
    assert_eq!(owner_acts(&w), before + 1);
    let records = opened(&w);
    let act_at = records.last().expect("a record").1.act.clone();
    assert!(records.iter().rev().take(3).all(|(_, c)| c.act == act_at));
    // The same act of the same commit again, even under --plan, is refused before anything is written.
    let mut plan = owner_terminal(&w);
    plan.opts.plan = true;
    for c in [&ctx, &plan] {
        let err = StateCharter
            .open(c, "specialist.hire", hire(), &list[1..2], false)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::TxnConflict, "{}", err.message);
    }
    assert_eq!((owner_acts(&w), opened(&w).len()), (before + 1, records.len()));
}

/// A config the validation would refuse (CFG031) opens nothing: a charter that makes no charter ID, and a track two
/// specialists charter, whose slices the merge and the hooks give to neither.
#[test]
fn charter_open_refuses_a_charter_that_is_not_the_specialists_alone() {
    let w = charter_world();
    let r = registry();
    for (charter, says) in [
        ("DOC1", "makes no charter slice ID"),
        ("DOC0", "two specialists charter"),
    ] {
        let mut ctx = owner_terminal(&w);
        let p = ctx.project.as_mut().unwrap();
        p.config.specialists.get_mut("beta").unwrap().charter = charter.into();
        let err = r
            .run_json(&ctx, "charter.open", json!({"specialist": "beta", "goal": "x"}))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::ConfigInvalid, "{charter}: {}", err.message);
        assert!(err.message.contains(says), "{charter}: {}", err.message);
    }
    // A step number at the end of the range ends the track, with the entry to remove named.
    w.plan_file(&format!("[[slice]]\nid = \"DOC0-S{}\"\ntitle = \"last\"\n", u64::MAX));
    let err = r
        .run_json(
            &owner_terminal(&w),
            "charter.open",
            json!({"specialist": "alpha", "goal": "x"}),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage, "{}", err.message);
    assert!(err.message.contains("DOC0 has no next charter step"), "{}", err.message);
    assert_eq!((owner_acts(&w), opened(&w).len()), (0, 1), "nothing recorded");
}

// ---------------------------------------------------------------------------------------------------------------
// The commit-bound Allow (specialists §9.3): `allow-protected --sha` names the refused commit, `--loosen` is recorded.

/// A protected refusal of `id` at commit `sha`, as `merge stage` records it.
fn refusal_at(w: &World, minutes: i64, id: &str, paths: &[&str], sha: &str) {
    let mut r = MergeRefused::default();
    r.id = id.into();
    r.code = "PROTECTED_PATH_TOUCHED".into();
    r.paths = paths.iter().map(|p| (*p).to_string()).collect();
    r.sha = sha.into();
    w.event(minutes, Event::MergeRefused(r));
}

/// The commits of a refused lane, as git names them.
const OLD: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
const NEW: &str = "9f8e7d6c5b4a39281706f5e4d3c2b1a098765432";

#[test]
fn allow_protected_op_refuses_unknown_sha() {
    let w = world();
    let ctx = owner_terminal(&w);
    let r = registry();
    let allow = |input: Value| r.run_json(&ctx, "allow-protected", input);

    // No refusal of the slice yet: no commit to bind.
    let e = allow(json!({"id": "G1-S1", "sha": &OLD[..8], "paths": ["specialists/alpha/**"]})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.message.contains("no open protected refusal"), "{}", e.message);

    refusal_at(&w, 1, "G1-S1", &["specialists/alpha/canon/a.md"], OLD);
    refusal_at(&w, 2, "G1-S1", &["specialists/alpha/canon/a.md"], NEW);
    refusal_at(&w, 3, "G1-S2", &["caster.toml"], OLD);
    // Too short, not hex, an older refusal's commit, another slice's commit: refused, nothing recorded.
    for (sha, why) in [
        (&NEW[..7], "is not a commit"),
        ("9f8e7d6g", "is not a commit"),
        (&OLD[..8], "which is 9f8e7d6c"),
    ] {
        let e = allow(json!({"id": "G1-S1", "sha": sha, "paths": ["specialists/alpha/**"]})).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{sha}");
        assert!(e.message.contains(why), "{sha}: {}", e.message);
    }
    let e = allow(json!({"id": "G1-S2", "sha": &NEW[..8], "paths": ["caster.toml"]})).unwrap_err();
    assert!(e.message.contains("which is 0a1b2c3d"), "{}", e.message);
    // A bound act without paths would cover no scoped path, and a blank --sha is no 0.2 act.
    let e = allow(json!({"id": "G1-S1", "sha": &NEW[..8]})).unwrap_err();
    assert!(
        e.message.contains("give each refused path with --path"),
        "{}",
        e.message
    );
    let e = allow(json!({"id": "G1-S1", "sha": " ", "paths": ["caster.toml"]})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.message.contains("--sha is empty"), "{}", e.message);
    assert_eq!(owner_acts(&w), 0, "nothing recorded");

    // The latest refusal's sha8, in any case, records its full commit.
    let out = allow(json!({"id": "G1-S1", "sha": NEW[..8].to_uppercase(), "paths": ["specialists/alpha/**"]}))
        .expect("the refused commit");
    assert_eq!(out.json["act"]["sha"], json!(NEW), "{}", out.json);
    let (_, act) = act_lines(&w).pop().unwrap();
    assert_eq!(act.sha.as_deref(), Some(NEW));
    assert_eq!(act.paths, ["specialists/alpha/**"]);

    // A merge of the slice closes its refusal.
    let mut m = MergedEvent::default();
    m.id = "G1-S1".into();
    w.event(4, Event::Merged(m));
    let e = allow(json!({"id": "G1-S1", "sha": &NEW[..8], "paths": ["specialists/alpha/**"]})).unwrap_err();
    assert!(e.message.contains("no open protected refusal"), "{}", e.message);

    // Without --sha the 0.2 form still records, as before.
    allow(json!({"id": "G1-S2", "paths": ["caster.toml"]})).expect("the 0.2 form");
    let (_, act) = act_lines(&w).pop().unwrap();
    assert_eq!((act.sha, act.loosen.len()), (None, 0));
}

#[test]
fn loosen_value_shape_is_checked() {
    let w = world();
    let ctx = owner_terminal(&w);
    let r = registry();
    refusal_at(&w, 1, "G1-S1", &["specialists/alpha/proof/exam.toml"], OLD);
    let sha = &OLD[..8];
    for bad in ["threshold=0.08", "item.=1", "item.field=", "item field.x=1", "a..b=1"] {
        let e = r
            .run_json(
                &ctx,
                "allow-protected",
                json!({"id": "G1-S1", "sha": sha, "loosen": [bad]}),
            )
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{bad}");
        assert!(
            e.message.contains("is not <item>.<field>=<value>"),
            "{bad}: {}",
            e.message
        );
    }
    // A loosening names an exam change of one commit: --sha is required.
    let e = r
        .run_json(
            &ctx,
            "allow-protected",
            json!({"id": "G1-S1", "loosen": ["exam.item.threshold=0.08"]}),
        )
        .unwrap_err();
    assert!(e.message.contains("--loosen needs --sha"), "{}", e.message);
    // A secret in a loosening is refused like any text of an act; assembled at run time, so this file holds no
    // value the lint would refuse.
    let secret = format!("{}{}", "gsk_", "abcdefghijklmnopqrstuvwxyz012345");
    let e = r
        .run_json(
            &ctx,
            "allow-protected",
            json!({"id": "G1-S1", "sha": sha, "paths": ["specialists/alpha/proof/**"],
                "loosen": [format!("exam.item.args={secret}")]}),
        )
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::SecretDetected, "{}", e.message);
    assert_eq!(owner_acts(&w), 0, "nothing recorded");

    // Well-formed: recorded as given, trimmed; under --plan nothing is written.
    let mut plan = owner_terminal(&w);
    plan.opts.plan = true;
    let input = json!({"id": "G1-S1", "sha": sha, "paths": ["specialists/alpha/proof/**"],
        "loosen": [" exam.capture.threshold=0.08 ", "exam.capture.args=--scene lookdev"]});
    let out = r.run_json(&plan, "allow-protected", input.clone()).expect("--plan");
    assert_eq!(out.json["recorded"], json!(false), "{}", out.json);
    assert_eq!(owner_acts(&w), 0);
    r.run_json(&ctx, "allow-protected", input).expect("recorded");
    let (_, act) = act_lines(&w).pop().unwrap();
    assert_eq!(
        act.loosen,
        ["exam.capture.threshold=0.08", "exam.capture.args=--scene lookdev"]
    );
    assert_eq!(act.sha.as_deref(), Some(OLD));
}

/// `owner state` carries each request's refused commit, and a specialist's path waits for an Allow bound to it.
#[test]
fn protected_request_carries_refusal_sha() {
    let w = world();
    refusal_at(
        &w,
        1,
        "G1-S1",
        &["caster.toml", "specialists/alpha/canon/charter.md"],
        OLD,
    );
    refusal_at(&w, 2, "G1-S2", &["AGENTS.md"], NEW);
    let state = owner_state(&w);
    let shas: Vec<(&str, &str)> = state
        .protected
        .iter()
        .map(|r| (r.id.as_str(), r.sha.as_str()))
        .collect();
    assert_eq!(shas, [("G1-S1", OLD), ("G1-S2", NEW)]);
    let v = serde_json::to_value(&state).unwrap();
    assert_eq!(v["protected"][0]["sha"], json!(OLD));

    // 0.2's Allow answers the ordinary request whatever the commit; the specialist's path still waits.
    allow(&w, 3, "G1-S2", &[]);
    allow(&w, 4, "G1-S1", &[]);
    assert_eq!(
        protected(&w),
        [req("G1-S1", &["caster.toml", "specialists/alpha/canon/charter.md"])]
    );
    // An Allow bound to another commit, or without its paths, leaves it open; one bound to it, with them, answers it.
    let bound = |minutes: i64, sha: &str, paths: &[&str]| {
        let mut a = World::act(ActKind::AllowProtected);
        a.id = Some("G1-S1".into());
        a.sha = Some(sha.into());
        a.paths = paths.iter().map(|p| (*p).to_string()).collect();
        w.owner_act(minutes, a);
    };
    bound(5, NEW, &["specialists/alpha/**"]);
    bound(6, OLD, &[]);
    assert_eq!(protected(&w).len(), 1);
    bound(7, OLD, &["specialists/alpha/canon/*"]);
    assert!(protected(&w).is_empty());
    // A refusal at a new commit opens a new request with that commit.
    let third = "c".repeat(40);
    refusal_at(&w, 8, "G1-S1", &["specialists/alpha/canon/charter.md"], &third);
    assert_eq!(owner_state(&w).protected[0].sha, third);
    // An act bound to a commit counts once a refusal of that commit is the latest, whenever it was recorded, as the
    // merge reads it: the act at minute 5 names NEW, the one at minute 7 OLD (the lane back at an older commit).
    refusal_at(&w, 9, "G1-S1", &["specialists/alpha/canon/charter.md"], NEW);
    assert!(protected(&w).is_empty());
    refusal_at(&w, 10, "G1-S1", &["specialists/alpha/canon/charter.md"], OLD);
    assert!(protected(&w).is_empty());
    // Ordinary paths keep 0.2's rule: only acts after the refusal answer it.
    refusal_at(&w, 11, "G1-S1", &["caster.toml"], OLD);
    assert_eq!(protected(&w), [req("G1-S1", &["caster.toml"])]);
}

/// A `REBASELINE_PENDING` refusal of `id` at commit `sha`, as `merge stage` records it.
fn rebaseline_refusal_at(w: &World, minutes: i64, id: &str, sha: &str) {
    let mut r = MergeRefused::default();
    r.id = id.into();
    r.code = "REBASELINE_PENDING".into();
    r.paths = vec!["specialists/alpha/proof/exam.toml".into()];
    r.sha = sha.into();
    w.event(minutes, Event::MergeRefused(r));
}

/// Specialists §6.5: `caster baseline accept <ID> <SHA>` records the commit of the slice's open `REBASELINE_PENDING`
/// refusal in full, with the terminal's provenance; any other digits, a protected refusal's commit or a slice with no
/// such refusal are refused with nothing recorded. From the app it waits while a proof job runs (`RUN_ACTIVE`); the
/// terminal's does not.
#[test]
fn baseline_accept_op_binds_the_rebaseline_refusal() {
    let w = world();
    let ctx = owner_terminal(&w);
    let r = registry();
    let accept = |ctx: &Ctx, sha: &str| r.run_json(ctx, "baseline.accept", json!({"id": "G1-S1", "sha": sha}));
    refusal_at(&w, 1, "G1-S1", &["specialists/alpha/canon/a.md"], OLD);
    let e = accept(&ctx, &OLD[..8]).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.message.contains("no open rebaseline refusal"), "{}", e.message);
    rebaseline_refusal_at(&w, 2, "G1-S1", NEW);
    // Another slice's refused commit shares the sha8: those digits bind neither.
    refusal_at(
        &w,
        3,
        "G1-S2",
        &["caster.toml"],
        &format!("{}{}", &NEW[..8], "1".repeat(32)),
    );
    for (sha, why) in [
        (&NEW[..7], "is not a commit"),
        (&OLD[..8], "which is 9f8e7d6c"),
        (&NEW[..8], "begins more than one refused commit"),
    ] {
        let e = accept(&ctx, sha).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{sha}");
        assert!(e.message.contains(why), "{sha}: {}", e.message);
    }
    let e = r
        .run_json(&ctx, "baseline.accept", json!({"id": "not an id", "sha": &NEW[..8]}))
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{}", e.message);
    assert_eq!(owner_acts(&w), 0, "nothing recorded");

    proof_job_running(&w);
    let e = accept(&app_ctx(&w, &[]), &NEW[..12]).unwrap_err();
    assert_eq!(e.code, ErrorCode::RunActive, "{}", e.message);
    assert!(
        e.message
            .ends_with("`caster baseline accept` in a terminal does not wait"),
        "{}",
        e.message
    );
    assert_eq!(owner_acts(&w), 0, "nothing recorded from the app");
    let out = accept(&ctx, &NEW[..12].to_uppercase()).expect("the terminal's accept does not wait");
    assert_eq!(out.json["act"]["sha"], json!(NEW), "{}", out.json);
    let schema = (r.get("baseline.accept").expect("registered").output_schema)().to_value();
    let validator = jsonschema::validator_for(&schema).expect("the output schema compiles");
    assert!(validator.is_valid(&out.json), "{}", out.json);
    let (_, act) = act_lines(&w).pop().unwrap();
    assert_eq!(
        (act.act, act.id.as_deref(), act.sha.as_deref()),
        (ActKind::Accept, Some("G1-S1"), Some(NEW))
    );
    assert!(
        matches!(act.provenance, Some(Provenance::Tty(_))),
        "{:?}",
        act.provenance
    );
}

/// The engine's re-measure step `n`, in `state`, measured on `head`.
fn remeasure_step(w: &World, n: u32, state: caster_contracts::engine::StepState, head: &str) {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord};
    let mut r = StepRecord::default();
    r.step = format!("20261101-{n}-proof-remeasure");
    r.kind = StepKind::Proof;
    r.slice = Some("remeasure".into());
    r.state = state;
    let mut pair = StepProof::default();
    pair.lane_head = head.into();
    pair.integration = head.into();
    r.proof = Some(pair);
    let path = caster_io::opsfs::steps_dir(&w.ops).join(format!("{}.json", r.step));
    caster_io::opsfs::write_json(&path, &r).unwrap();
}

/// Specialists §6.5: `caster baseline accept --env <SHA>` records the integration head a done re-measure step measured,
/// in full, with no slice; digits no done re-measure's head begins, or that begin two, are refused, and so is a slice
/// beside `--env`, with nothing recorded.
#[test]
fn baseline_accept_env_names_the_remeasured_head() {
    use caster_contracts::engine::StepState;
    let w = world();
    let ctx = owner_terminal(&w);
    let r = registry();
    let accept = |sha: &str| r.run_json(&ctx, "baseline.accept", json!({"env": sha}));
    let e = accept(&NEW[..8]).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.message.contains("no re-measure the engine ran"), "{}", e.message);
    // One still running counts for nothing; one done does.
    remeasure_step(&w, 1, StepState::Running, NEW);
    assert!(accept(&NEW[..8]).is_err());
    remeasure_step(&w, 2, StepState::Done, NEW);
    remeasure_step(&w, 3, StepState::Done, &format!("{}{}", &NEW[..8], "1".repeat(32)));
    for (sha, why) in [
        (&NEW[..7], "is not a commit"),
        ("zz8e7d6c", "is not a commit"),
        (&OLD[..8], "no re-measure the engine ran"),
        (&NEW[..8], "begins more than one re-measured head"),
    ] {
        let e = accept(sha).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{sha}");
        assert!(e.message.contains(why), "{sha}: {}", e.message);
    }
    let e = r
        .run_json(&ctx, "baseline.accept", json!({"id": "G1-S1", "env": &NEW[..12]}))
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{}", e.message);
    assert!(e.message.contains("not both"), "{}", e.message);
    assert_eq!(owner_acts(&w), 0, "nothing recorded");
    let out = accept(&NEW[..12]).expect("the re-measured head");
    assert_eq!(out.json["act"]["sha"], json!(NEW), "{}", out.json);
    let (_, act) = act_lines(&w).pop().unwrap();
    assert_eq!(
        (act.act, act.id.as_deref(), act.sha.as_deref()),
        (ActKind::Accept, None, Some(NEW))
    );
    assert!(
        matches!(act.provenance, Some(Provenance::Tty(_))),
        "{:?}",
        act.provenance
    );
}
