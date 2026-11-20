//! The owner acts of docs/design/app.md §3.10, §4.1 to §4.3 and §6.1 (D5a): with a scripted confirm per button and
//! a recording hand-off, Cancel writes and hands over nothing, "act only" records one act with provenance `app`
//! and hands over nothing, "act and tell" records once and hands one `[app]` nudge over; every act is refused under
//! agent markers, an agent ancestor, a version skew, an invalid config or without a launch proof; a secret is
//! refused before the dialog opens; and no nudge is ever an owner act.

mod common;

use caster_app::acts::{self, Lang, Told, nudge};
use caster_app::confirm::{Buttons, Choice, FakeConfirm};
use caster_app::ipc::types::OwnerCheck;
use caster_app::launch::{self, LaunchProof, ParentFacts};
use caster_app::owner::OwnerFacts;
use caster_app::send::{PASTE_NOTE, RecordingDeliver};
use caster_app::state::AppCore;
use caster_app::worker::Emit;
use caster_contracts::config::OwnerSection;
use caster_contracts::ledger::{ActKind, Event, LedgerLine, MergeRefused, Provenance, Source};
use caster_contracts::{CasterError, ErrorCode};
use caster_testkit::worlds::StatusDemo;
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder};
use tauri::webview::InvokeRequest;

/// A world, the app over it with a scripted confirm, a recording hand-off and a live orchestrator session, and one
/// open question (Q1, options a and b, default a).
struct Acts {
    world: StatusDemo,
    core: Arc<AppCore>,
    confirm: Arc<FakeConfirm>,
    deliver: Arc<RecordingDeliver>,
}

impl Acts {
    fn new(choice: Choice) -> Self {
        Self::with(choice, &owner_facts(), true)
    }

    /// With the owner check's facts and whether an orchestrator session is live.
    fn with(choice: Choice, facts: &OwnerFacts, session: bool) -> Self {
        let world = acts_world();
        ask(&world);
        let core = Arc::new(act_core(&world, facts));
        let list = if session {
            vec![orchestrator(world.root())]
        } else {
            Vec::new()
        };
        core.sessions.set_source(Arc::new(FixedSessions(list)));
        let confirm = Arc::new(FakeConfirm::new(choice));
        let deliver = Arc::new(RecordingDeliver::default());
        core.set_confirm(confirm.clone());
        core.set_deliver(deliver.clone());
        Self {
            world,
            core,
            confirm,
            deliver,
        }
    }

    fn acts(&self) -> Vec<LedgerLine> {
        owner_acts(&self.world)
    }

    /// Nothing was asked, written or handed over.
    fn untouched(&self) {
        assert!(self.confirm.shown().is_empty(), "no dialog opened");
        assert!(self.acts().is_empty(), "no act recorded");
        assert!(self.deliver.copies().is_empty() && self.deliver.opened().is_empty());
    }
}

/// Adds Q1 to the world's questions, as the orchestrator would.
fn ask(world: &StatusDemo) {
    let mut opts = caster_op::GlobalOpts::default();
    opts.json = true;
    opts.project = Some(world.root().to_path_buf());
    let ctx = caster::app_context(&opts, world.env_facts()).expect("a CLI context");
    caster::registry()
        .run_json(
            &ctx,
            "ask.add",
            json!({
                "title": "Retry policy",
                "question": "How should the client retry failed calls?",
                "options": ["a=Fixed delay, 3 tries", "b=Exponential backoff, 5 tries"],
                "default": "a",
            }),
        )
        .expect("the question is added");
}

/// A merge refusal for protected paths, as `merge stage` appends it.
fn refuse_merge(world: &StatusDemo, id: &str, paths: &[&str]) {
    let mut r = MergeRefused::default();
    r.id = id.into();
    r.code = "PROTECTED_PATH_TOUCHED".into();
    r.paths = paths.iter().map(|p| (*p).to_string()).collect();
    caster_io::ledger::Ledger::open(&ops_dir(world))
        .unwrap()
        .append(Event::MergeRefused(r), Source::default())
        .unwrap();
}

/// The act of a ledger line, with its provenance and source checked: `{app:{}}` and `{app: true}`.
fn app_act(line: &LedgerLine) -> &caster_contracts::ledger::OwnerAct {
    let Event::OwnerAct(a) = &line.event else {
        panic!("not an owner act: {line:?}")
    };
    assert!(
        matches!(a.provenance, Some(Provenance::App(_))),
        "provenance app: {line:?}"
    );
    assert_eq!(line.src.app, Some(true), "source app: {line:?}");
    a
}

fn code(r: Result<impl std::fmt::Debug, CasterError>) -> ErrorCode {
    r.expect_err("refused").code
}

#[test]
fn app_act_cancel_writes_nothing() {
    let t = Acts::new(Choice::Cancel);
    let questions = std::fs::read_to_string(t.world.root().join("docs/process/questions.md")).ok();
    let out = acts::act_answer(&t.core, "demo", 1, "b (Exponential backoff, 5 tries)").unwrap();
    assert!(out.cancelled && out.recorded.is_none() && out.told.is_none(), "{out:?}");
    assert!(acts::act_hold(&t.core, "demo", Some("ci red")).unwrap().cancelled);
    assert!(acts::act_signoff(&t.core, "demo", "first", None).unwrap().cancelled);
    assert!(acts::queue_note(&t.core, "demo", "rerun the bench").unwrap().cancelled);
    assert_eq!(t.confirm.shown().len(), 4, "each act asked once");
    assert!(t.acts().is_empty(), "Cancel records nothing");
    assert!(
        t.deliver.copies().is_empty() && t.deliver.opened().is_empty(),
        "and hands nothing over"
    );
    assert_eq!(
        std::fs::read_to_string(t.world.root().join("docs/process/questions.md")).ok(),
        questions,
        "the questions file is unchanged"
    );
    let queue = ops_dir(&t.world).join("queue");
    assert!(
        std::fs::read_dir(&queue).map(|d| d.count() == 0).unwrap_or(true),
        "no queue note"
    );
    let open = acts::act_answer(&t.core, "demo", 1, "a").unwrap();
    assert!(open.cancelled, "Q1 is still open");
}

#[test]
fn app_act_only_records_and_sends_nothing() {
    let t = Acts::new(Choice::ActOnly);
    let out = acts::act_answer(&t.core, "demo", 1, "b (Exponential backoff, 5 tries)").unwrap();
    assert!(!out.cancelled && out.told.is_none(), "{out:?}");
    let rec = out.recorded.expect("the answer is recorded");
    assert!(rec.recorded && rec.n == 1);
    let lines = t.acts();
    assert_eq!(lines.len(), 1, "one act");
    let a = app_act(&lines[0]);
    assert_eq!(
        (a.act, a.question, a.answer.as_deref()),
        (ActKind::Answer, Some(1), Some("b (Exponential backoff, 5 tries)"))
    );
    assert!(
        t.deliver.copies().is_empty() && t.deliver.opened().is_empty(),
        "nothing handed over"
    );
    // The question is answered now: a second answer is refused before any dialog.
    assert_eq!(code(acts::act_answer(&t.core, "demo", 1, "a")), ErrorCode::Usage);
    assert_eq!(t.confirm.shown().len(), 1);
}

#[test]
fn app_act_and_tell_records_once_and_hands_off_once() {
    let t = Acts::new(Choice::ActAndTell);
    let out = acts::act_answer(&t.core, "demo", 1, "b (Exponential backoff, 5 tries)").unwrap();
    assert_eq!(t.acts().len(), 1, "recorded once");
    app_act(&t.acts()[0]);
    let told = out.told.expect("told");
    assert!(told.copied && told.terminal_opened && !told.entered, "{told:?}");
    assert_eq!((told.session.as_str(), told.note.as_str()), ("a3f9c2", PASTE_NOTE));
    let line = "[app] Q1 answered: b (Exponential backoff, 5 tries)";
    assert_eq!(t.deliver.copies(), [line], "one nudge copied");
    assert_eq!(
        t.deliver.opened(),
        [vec!["caster-test-no-claude", "attach", "a3f9c2"]],
        "one terminal: the CLI of the user config, attached to the orchestrator"
    );

    // The dialog said what is written and what is handed over, with three buttons.
    let shown = t.confirm.shown();
    let req = &shown[0];
    assert_eq!(req.title, "Answer question 1 · demo");
    assert!(
        req.message
            .contains("Q1 Retry policy\nAnswer: b (Exponential backoff, 5 tries)"),
        "{}",
        req.message
    );
    assert!(req.message.contains("(provenance: app)") && req.message.contains("main (a3f9c2)"));
    assert!(req.message.contains(line), "{}", req.message);
    assert!(matches!(&req.buttons, Buttons::Three { first, second, .. }
        if first.0 == "Answer and tell" && second.0 == "Answer only"));

    // The hold, told: the nudge carries the reason.
    acts::act_hold(&t.core, "demo", Some("ci red")).unwrap();
    assert_eq!(t.acts().len(), 2);
    assert_eq!(t.deliver.copies()[1], "[app] hold recorded: ci red");
}

#[test]
fn app_act_tell_refuses_a_session_changed_during_confirm() {
    struct ChangingSessions {
        calls: std::sync::atomic::AtomicUsize,
        first: caster_contracts::session::SessionInfo,
        second: caster_contracts::session::SessionInfo,
    }

    impl caster_op::SessionSource for ChangingSessions {
        fn sessions(&self, _all: bool) -> Result<Vec<caster_contracts::session::SessionInfo>, CasterError> {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(vec![if n == 0 {
                self.first.clone()
            } else {
                self.second.clone()
            }])
        }

        fn subagents(&self, _session_id: &str) -> Result<Vec<caster_contracts::session::SubagentInfo>, CasterError> {
            Ok(Vec::new())
        }
    }

    let t = Acts::new(Choice::ActAndTell);
    let first = orchestrator(t.world.root());
    let mut second = first.clone();
    second.session_id = "b4e5d6aa-0000-4000-8000-000000000002".into();
    second.short_id = "b4e5d6".into();
    second.name = "replacement".into();
    let source = Arc::new(ChangingSessions {
        calls: std::sync::atomic::AtomicUsize::new(0),
        first,
        second,
    });
    t.core.sessions.set_source(source.clone());

    let out = acts::act_go(&t.core, "demo", None).unwrap();
    assert_eq!(t.acts().len(), 1, "the confirmed act stays recorded");
    let told = out.told.expect("the attempted hand-off");
    assert!(!told.copied && !told.terminal_opened, "{told:?}");
    assert!(told.note.contains("the orchestrator session changed"), "{told:?}");
    assert!(t.deliver.copies().is_empty() && t.deliver.opened().is_empty());
    assert_eq!(source.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[test]
fn app_act_without_a_session_offers_no_tell() {
    let t = Acts::with(Choice::ActAndTell, &owner_facts(), false);
    let out = acts::act_go(&t.core, "demo", None).unwrap();
    assert!(out.cancelled, "the tell button is absent, so it cannot be pressed");
    let req = &t.confirm.shown()[0];
    assert!(
        matches!(&req.buttons, Buttons::Two { ok, .. } if ok.0 == "Go"),
        "{req:?}"
    );
    assert!(
        req.message
            .contains("No session can be told: no orchestrator session was found"),
        "{}",
        req.message
    );
    assert!(t.acts().is_empty() && t.deliver.copies().is_empty());
}

#[test]
fn app_act_records_app_provenance() {
    let t = Acts::new(Choice::ActOnly);
    refuse_merge(&t.world, "G1-S2", &["caster.toml", "docs/process/plan.toml"]);
    acts::act_hold(&t.core, "demo", Some("waiting for CI")).unwrap();
    let state = caster_app::reads::owner_state(&t.core, "demo").unwrap();
    assert_eq!(state["hold"]["active"], json!(true), "an app hold holds: {state}");
    acts::act_go(&t.core, "demo", None).unwrap();
    acts::act_signoff(&t.core, "demo", "first", Some("looks right")).unwrap();
    acts::act_answer(&t.core, "demo", 1, "a (Fixed delay, 3 tries)").unwrap();
    let allowed = acts::act_allow_protected(&t.core, "demo", "G1-S2").unwrap();
    assert_eq!(
        allowed.recorded.unwrap().act.paths,
        ["caster.toml", "docs/process/plan.toml"],
        "exactly the refused paths"
    );
    let lines = t.acts();
    let kinds: Vec<ActKind> = lines.iter().map(|l| app_act(l).act).collect();
    assert_eq!(
        kinds,
        [
            ActKind::Hold,
            ActKind::Go,
            ActKind::Signoff,
            ActKind::Answer,
            ActKind::AllowProtected
        ],
        "one act each, every one with provenance app"
    );
    let state = caster_app::reads::owner_state(&t.core, "demo").unwrap();
    assert_eq!(state["hold"]["active"], json!(false));
    assert!(state.get("protected").is_none(), "the request is answered: {state}");
    let first = state["gates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["name"] == "first")
        .unwrap();
    assert_eq!(first["signed_off"], json!(true));

    // The queue note (Add, Cancel) writes today's queue and no ledger act.
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Add)));
    let note = acts::queue_note(&t.core, "demo", "rerun the bench")
        .unwrap()
        .recorded
        .unwrap();
    assert!(note.line.ends_with("rerun the bench"), "{note:?}");
    assert_eq!(t.acts().len(), 5);
    assert!(t.deliver.copies().is_empty(), "act only: nothing handed over");
}

#[test]
fn app_act_inputs_are_checked_before_the_dialog() {
    let t = Acts::new(Choice::ActOnly);
    assert_eq!(code(acts::act_answer(&t.core, "nope", 1, "a")), ErrorCode::Usage);
    assert_eq!(
        code(acts::act_answer(&t.core, "demo", 7, "a")),
        ErrorCode::Usage,
        "no Q7"
    );
    assert_eq!(code(acts::act_answer(&t.core, "demo", 0, "a")), ErrorCode::Usage);
    assert_eq!(code(acts::act_answer(&t.core, "demo", 1, "  ")), ErrorCode::Usage);
    assert_eq!(
        code(acts::act_answer(&t.core, "demo", 1, &"x".repeat(2001))),
        ErrorCode::Usage
    );
    assert_eq!(
        code(acts::act_hold(&t.core, "demo", Some(&"x".repeat(201)))),
        ErrorCode::Usage
    );
    assert_eq!(
        code(acts::queue_note(&t.core, "demo", &"x".repeat(501))),
        ErrorCode::Usage
    );
    assert_eq!(
        code(acts::act_signoff(&t.core, "demo", "release-1", None)),
        ErrorCode::Usage,
        "waits on G1-S2, G1-S3"
    );
    assert_eq!(code(acts::act_signoff(&t.core, "demo", "nope", None)), ErrorCode::Usage);
    assert_eq!(
        code(acts::act_allow_protected(&t.core, "demo", "G1-S2")),
        ErrorCode::Usage,
        "no request"
    );
    assert_eq!(
        code(acts::act_allow_protected(&t.core, "demo", "../G1-S2")),
        ErrorCode::Usage
    );
    t.untouched();
}

#[test]
fn app_act_refuses_secrets() {
    let t = Acts::new(Choice::ActAndTell);
    // Assembled at run time, so this file holds no value the lint would refuse.
    let secret = format!("{}{}", "gsk_", "abcdefghijklmnopqrstuvwxyz012345");
    assert_eq!(
        code(acts::act_answer(&t.core, "demo", 1, &format!("b, key {secret}"))),
        ErrorCode::SecretDetected
    );
    assert_eq!(
        code(acts::act_hold(&t.core, "demo", Some(&secret))),
        ErrorCode::SecretDetected
    );
    assert_eq!(
        code(acts::act_go(&t.core, "demo", Some(&secret))),
        ErrorCode::SecretDetected
    );
    assert_eq!(
        code(acts::act_signoff(&t.core, "demo", "first", Some(&secret))),
        ErrorCode::SecretDetected
    );
    assert_eq!(
        code(acts::queue_note(&t.core, "demo", &secret)),
        ErrorCode::SecretDetected
    );
    let e = acts::queue_note(&t.core, "demo", &secret).unwrap_err();
    assert!(
        !e.message.contains(&secret),
        "the error names the pattern class only: {}",
        e.message
    );
    t.untouched();
}

/// Every act, each expected to be refused with `OWNER_ONLY` before any dialog.
fn all_refused(t: &Acts) {
    refuse_merge(&t.world, "G1-S2", &["caster.toml"]);
    let refused: Vec<Result<(), CasterError>> = vec![
        acts::act_hold(&t.core, "demo", None).map(drop),
        acts::act_go(&t.core, "demo", None).map(drop),
        acts::act_signoff(&t.core, "demo", "first", None).map(drop),
        acts::act_answer(&t.core, "demo", 1, "a").map(drop),
        acts::act_allow_protected(&t.core, "demo", "G1-S2").map(drop),
        acts::queue_note(&t.core, "demo", "x").map(drop),
    ];
    for r in refused {
        let e = r.expect_err("refused");
        assert_eq!(e.code, ErrorCode::OwnerOnly, "{e:?}");
        assert!(
            e.message.starts_with("owner acts are off in this app: "),
            "{}",
            e.message
        );
    }
    t.untouched();
}

#[test]
fn app_owner_acts_refused_under_agent_markers() {
    let world = acts_world();
    let mut vars: BTreeMap<String, String> = world.env_facts().vars;
    vars.insert("CLAUDECODE".into(), "1".into());
    let env = caster_op::EnvFacts::from_vars(vars, false, false).with_ancestry(None);
    let user = caster_contracts::config::UserConfig::default();
    let facts = OwnerFacts::gather(&env, world.root(), &user, None, LaunchProof::Caster { owner: true });
    assert_eq!(facts.agent_markers, ["CLAUDECODE"]);
    let t = Acts::with(Choice::ActAndTell, &facts, true);
    all_refused(&t);
    assert!(t.core.owner().reasons[0].contains("CLAUDECODE"));

    // The context's own check refuses too: an app whose start check passed, on an environment with a marker.
    ensure_listed(&world);
    let paths = caster_app::paths::AppPaths::at(world.scratch().join("app-data"));
    let core = AppCore::new(launch_c(&world), env, paths, &owner_facts()).unwrap();
    core.set_confirm(Arc::new(FakeConfirm::new(Choice::ActOnly)));
    let e = acts::act_go(&core, "demo", None).unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly);
    assert!(e.message.contains("CLAUDECODE"), "{}", e.message);
    assert!(owner_acts(&world).is_empty());
}

#[test]
fn app_owner_acts_refused_with_an_agent_ancestor() {
    let mut facts = owner_facts();
    facts.agent_ancestor = Some("claude".into());
    all_refused(&Acts::with(Choice::ActOnly, &facts, true));
}

#[test]
fn app_owner_acts_refused_on_version_skew() {
    let mut facts = owner_facts();
    facts.cli_version = Some("9.9.0".into());
    all_refused(&Acts::with(Choice::ActOnly, &facts, true));

    // A CLI updated while the app runs: read again before the act, refused, and the change announced.
    let t = Acts::new(Choice::ActOnly);
    let seen = Arc::new(Recorder::default());
    t.core.set_emit(seen.clone());
    assert!(t.core.owner().acts);
    t.core.set_cli_probe(Box::new(|| Some("9.9.0".into())));
    let e = acts::act_go(&t.core, "demo", None).unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly);
    assert!(e.message.contains("9.9.0"), "{}", e.message);
    let changed = seen.owner.lock().unwrap().clone();
    assert_eq!(changed.len(), 1, "owner:changed once");
    assert!(!changed[0].acts && !t.core.owner().acts);
    t.untouched();
}

#[test]
fn app_owner_acts_refused_on_an_invalid_config() {
    let world = acts_world();
    let bad = world.scratch().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("caster.toml"), "[[[ not toml").unwrap();
    let text = std::fs::read_to_string(&world.user_file).unwrap();
    let fwd = bad.to_string_lossy().replace('\\', "/");
    std::fs::write(&world.user_file, format!("{text}\n[projects.bad]\nrepo = '{fwd}'\n")).unwrap();
    let mut launch = launch_c(&world);
    launch.project_dir = Some(bad);
    let paths = caster_app::paths::AppPaths::at(world.scratch().join("app-data"));
    let core = AppCore::new(launch, world.env_facts().with_ancestry(None), paths, &owner_facts()).unwrap();
    core.set_confirm(Arc::new(FakeConfirm::new(Choice::ActOnly)));
    // A project whose config does not load never opens (docs/design/app.md §11.4): no slot, so no act can name it.
    assert!(core.slots().is_empty(), "a config error never opens");
    let mode = caster_app::launcher::app_mode(&core);
    assert!(mode.note.contains("caster.toml"), "{}", mode.note);
    let e = acts::act_hold(&core, "bad", None).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    assert!(owner_acts(&world).is_empty());
}

#[test]
fn app_refuses_acts_without_launch_proof() {
    let tmp = tempfile::tempdir().unwrap();
    let caster = tmp.path().join("caster.exe");
    let shell = tmp.path().join("powershell.exe");
    std::fs::write(&caster, b"").unwrap();
    std::fs::write(&shell, b"").unwrap();
    let parent = |exe: &std::path::Path, name: &str| ParentFacts {
        pid: Some(42),
        alive: true,
        exe: Some(exe.to_path_buf()),
        name: name.into(),
    };
    let line = launch::parse_line(r#"{"launch":"caster","owner":true,"nonce":"n1"}"#).unwrap();
    let mut refused_line = line.clone();
    refused_line.owner = false;
    // Fake process facts: a shell with no line, a line from a parent that is not `caster`, and `caster app` whose own
    // owner check failed.
    for proof in [
        launch::decide(None, &parent(&shell, "powershell.exe"), std::slice::from_ref(&caster)),
        launch::decide(
            Some(&line),
            &parent(&shell, "powershell.exe"),
            std::slice::from_ref(&caster),
        ),
        launch::decide(
            Some(&refused_line),
            &parent(&caster, "caster.exe"),
            std::slice::from_ref(&caster),
        ),
    ] {
        assert!(!proof.holds(), "{proof:?}");
        let mut facts = owner_facts();
        facts.launch = proof;
        all_refused(&Acts::with(Choice::ActAndTell, &facts, true));
    }
    // The proofs that hold: `caster app` with the owner check passed, and Explorer.
    for proof in [
        launch::decide(
            Some(&line),
            &parent(&caster, "caster.exe"),
            std::slice::from_ref(&caster),
        ),
        launch::decide(None, &parent(&shell, "explorer.exe"), std::slice::from_ref(&caster)),
    ] {
        let mut facts = owner_facts();
        facts.launch = proof;
        let t = Acts::with(Choice::ActOnly, &facts, true);
        acts::act_hold(&t.core, "demo", None).expect("an act with a launch proof");
        assert_eq!(t.acts().len(), 1);
    }
}

#[test]
fn app_nudge_is_never_an_owner_act() {
    // Every act kind, with texts that are owner acts on their own.
    let told = [
        Told::Answer {
            n: 3,
            answer: "b (Exponential backoff, 5 tries)".into(),
        },
        Told::Answer {
            n: 3,
            answer: "Q4: yes\ngo".into(),
        },
        Told::Hold { reason: None },
        Told::Hold {
            reason: Some("go".into()),
        },
        Told::Hold {
            reason: Some("x --reason hold".into()),
        },
        Told::Go,
        Told::Signoff {
            gate: "release-1".into(),
        },
        Told::AllowProtected {
            id: "G2-S6".into(),
            paths: vec!["caster.toml".into(), "--path".into(), "docs/process/plan.toml".into()],
        },
    ];
    let mut extra = OwnerSection::default();
    extra.go_words = vec!["ok".into(), "resume".into(), "app".into()];
    extra.hold_words = vec!["stop".into(), "wait".into()];
    let mut checked = 0;
    for tag in caster_core::locale::TAGS.iter().chain(&["custom"]) {
        let loc = caster_core::locale::preset(tag);
        for owner in [OwnerSection::default(), extra.clone()] {
            for t in &told {
                for lang in [Lang::En, Lang::PtBr] {
                    let line = nudge(t, lang);
                    assert!(line.starts_with("[app] ") && !line.contains('\n'), "{line}");
                    assert_eq!(
                        caster_core::owner::match_owner_act(&line, &loc, &owner),
                        None,
                        "{tag}: {line}"
                    );
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 4 * 2 * told.len() * 2);
    // The forms the check is about do match, so the check can see them.
    let en = caster_core::locale::preset("en");
    assert!(caster_core::owner::match_owner_act("go", &en, &OwnerSection::default()).is_some());
    assert!(caster_core::owner::match_owner_act("Q3: b", &en, &OwnerSection::default()).is_some());
}

#[test]
fn app_act_asks_one_dialog_at_a_time() {
    let t = Acts::new(Choice::ActOnly);
    let held = t.core.confirm_slot().take().unwrap();
    let e = acts::act_go(&t.core, "demo", None).unwrap_err();
    assert_eq!(e.message, "another confirmation is open");
    drop(held);
    acts::act_go(&t.core, "demo", None).unwrap();
    assert_eq!(t.acts().len(), 1);
}

fn request(cmd: &str, body: Value) -> InvokeRequest {
    InvokeRequest {
        cmd: cmd.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: "http://tauri.localhost".parse().unwrap(),
        body: InvokeBody::Json(body),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    }
}

#[test]
fn app_act_answer_through_the_ipc_records_once_or_not_at_all() {
    let t = Acts::new(Choice::Cancel);
    let app = caster_app::builder(t.core.clone(), mock_builder())
        .build(tauri::generate_context!())
        .expect("the mock app builds with the real context");
    let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .expect("the main window");
    let call = |cmd: &str, body: Value| -> Result<Value, Value> {
        get_ipc_response(&webview, request(cmd, body)).map(|b| b.deserialize::<Value>().unwrap())
    };
    let answer = json!({"project": "demo", "n": 1, "answer": "b (Exponential backoff, 5 tries)"});

    // Cancel: nothing recorded.
    let out = call("act_answer", answer.clone()).expect("act_answer answers");
    assert_eq!(out["cancelled"], json!(true), "{out}");
    assert!(t.acts().is_empty());

    // Act only: one ledger act with provenance app.
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::ActOnly)));
    let out = call("act_answer", answer.clone()).expect("act_answer answers");
    assert_eq!(
        (out["cancelled"].clone(), out["recorded"]["recorded"].clone()),
        (json!(false), json!(true)),
        "{out}"
    );
    let lines = t.acts();
    assert_eq!(lines.len(), 1, "one act");
    app_act(&lines[0]);
    let raw = std::fs::read_to_string(ops_dir(&t.world).join("ledger.jsonl")).unwrap();
    assert!(raw.contains(r#""provenance":{"app":{}}"#), "{raw}");

    // Arguments are checked: a question number is a number, the texts are capped.
    for body in [
        json!({"project": "demo", "n": "1", "answer": "a"}),
        json!({"project": "demo", "n": -1, "answer": "a"}),
        json!({"project": "demo", "answer": "a"}),
        json!({"project": "demo", "n": 1, "answer": "x".repeat(2001)}),
    ] {
        assert!(call("act_answer", body.clone()).is_err(), "{body}");
    }
    assert_eq!(t.acts().len(), 1);

    // The other acts answer through the IPC too.
    let out = call("act_go", json!({"project": "demo"})).expect("act_go");
    assert_eq!(out["recorded"]["act"]["act"], json!("go"), "{out}");
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Add)));
    let out = call("queue_note", json!({"project": "demo", "text": "rerun the bench"})).expect("queue_note");
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::ActOnly)));
    assert!(
        out["recorded"]["line"].as_str().unwrap().ends_with("rerun the bench"),
        "{out}"
    );
    for (cmd, body) in [
        ("act_hold", json!({"project": "demo", "reason": "ci red"})),
        ("act_signoff", json!({"project": "demo", "gate": "first"})),
    ] {
        call(cmd, body).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    }
    let e = call("act_allow_protected", json!({"project": "demo", "id": "G1-S2"})).unwrap_err();
    assert_eq!(e["code"], "USAGE", "no open request: {e}");
    assert_eq!(t.acts().len(), 4);
}

/// Records the owner check changes.
#[derive(Default)]
struct Recorder {
    owner: Mutex<Vec<OwnerCheck>>,
}

impl Emit for Recorder {
    fn projects_changed(&self, _: &AppCore) {}
    fn status_changed(&self, _: &caster_app::ipc::types::StatusChanged) {}
    fn notice(&self, _: &caster_app::ipc::types::Notice) {}
    fn owner_changed(&self, c: &OwnerCheck) {
        self.owner.lock().unwrap().push(c.clone());
    }
}

#[test]
fn app_act_outcomes_snapshot() {
    // The acts' world as the frontend tests see it (§6.3): a ready gate, an open question, a protected request.
    let t = Acts::new(Choice::ActAndTell);
    refuse_merge(&t.world, "G1-S2", &["caster.toml", "docs/process/plan.toml"]);
    let scratch = t.world.scratch().to_path_buf();
    let snap = |name: &str, v: &Value| insta::assert_json_snapshot!(name, redact(v, &scratch));
    snap("owner_state", &caster_app::reads::owner_state(&t.core, "demo").unwrap());
    snap("questions", &caster_app::reads::questions(&t.core, "demo").unwrap());

    let told = acts::act_answer(&t.core, "demo", 1, "b (Exponential backoff, 5 tries)").unwrap();
    snap("act_answer_told", &json(&told));
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Cancel)));
    snap("act_cancelled", &json(&acts::act_go(&t.core, "demo", None).unwrap()));
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Add)));
    let mut note = json(&acts::queue_note(&t.core, "demo", "rerun the bench").unwrap());
    // The owner's local date and time of the note.
    note["recorded"]["date"] = json!("[date]");
    note["recorded"]["line"] = json!("- [time] rerun the bench");
    let path = note["recorded"]["path"].as_str().unwrap().to_string();
    note["recorded"]["path"] = json!(
        path.rsplit_once('/')
            .map(|(d, _)| format!("{d}/[date].md"))
            .unwrap_or(path)
    );
    snap("queue_note", &note);
}
