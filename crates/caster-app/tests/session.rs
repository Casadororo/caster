//! The Session screen's Rust side (D5b): feed pages and deltas, the confirmed hand-off and its transcript
//! acknowledgement, and drafts whose caps and secret guard are enforced by Rust rather than by the webview.

mod common;

use caster_app::acts;
use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::feed;
use caster_app::ipc::types::FeedAppended;
use caster_app::launch::LaunchProof;
use caster_app::owner::OwnerFacts;
use caster_app::projects::LaunchOpts;
use caster_app::reads;
use caster_app::send::RecordingDeliver;
use caster_app::state::AppCore;
use caster_app::worker::Emit;
use caster_contracts::{CasterError, ErrorCode};
use caster_testkit::worlds::StatusDemo;
use common::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct Sessions {
    world: StatusDemo,
    core: Arc<AppCore>,
    confirm: Arc<FakeConfirm>,
    deliver: Arc<RecordingDeliver>,
    transcript: PathBuf,
}

impl Sessions {
    fn new(choice: Choice) -> Self {
        let world = acts_world();
        let transcript = world.scratch().join("orchestrator.jsonl");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/transcripts/orchestrator.jsonl"),
            &transcript,
        )
        .unwrap();
        let core = Arc::new(act_core(&world, &owner_facts()));
        let mut session = orchestrator(world.root());
        session.transcript = Some(transcript.to_string_lossy().into_owned());
        core.sessions.set_source(Arc::new(FixedSessions(vec![session])));
        core.slot("demo").unwrap().round(false).unwrap();
        let confirm = Arc::new(FakeConfirm::new(choice));
        let deliver = Arc::new(RecordingDeliver::default());
        core.set_confirm(confirm.clone());
        core.set_deliver(deliver.clone());
        Self {
            world,
            core,
            confirm,
            deliver,
            transcript,
        }
    }

    fn write_transcript(&self, text: &str) {
        assert!(self.world.scratch().is_dir(), "the fixture world stays alive");
        std::fs::write(&self.transcript, text).unwrap();
    }
}

fn owner_message(text: &str, at: &str) -> String {
    format!(
        "{{\"type\":\"user\",\"uuid\":\"sent\",\"parentUuid\":null,\"timestamp\":\"{at}\",\"message\":{{\"role\":\"user\",\"content\":{}}}}}\n",
        serde_json::to_string(text).unwrap()
    )
}

#[test]
fn app_send_two_line_message_hands_off_once_and_reads_seen_at() {
    let t = Sessions::new(Choice::Send);
    let text = "Review G2-S1 now.\nKeep the evidence with the decision.";
    t.write_transcript(&owner_message(text, "2026-11-15T15:03:00Z"));
    let out = acts::session_send(&t.core, "demo", text).unwrap();
    assert!(out.copied && out.terminal_opened && !out.entered, "{out:?}");
    assert_eq!(out.chars, text.chars().count() as u32);
    assert_eq!(
        out.seen_at.map(|at| at.to_rfc3339()),
        Some("2026-11-15T15:03:00+00:00".into())
    );
    assert_eq!(t.deliver.copies(), [text], "the two lines stay in one clipboard write");
    assert_eq!(t.deliver.opened().len(), 1, "one terminal, no keystrokes");
    let shown = t.confirm.shown();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].message.contains(text) && shown[0].message.contains("main (a3f9c2)"));
}

#[test]
fn app_send_cancel_delivers_nothing() {
    let t = Sessions::new(Choice::Cancel);
    let out = acts::session_send(&t.core, "demo", "first line\nsecond line").unwrap();
    assert!(
        !out.copied && !out.terminal_opened && !out.entered && out.seen_at.is_none(),
        "{out:?}"
    );
    assert_eq!(t.confirm.shown().len(), 1, "the owner was asked");
    assert!(t.deliver.copies().is_empty() && t.deliver.opened().is_empty());
}

#[test]
fn app_send_refuses_secrets() {
    let t = Sessions::new(Choice::Send);
    let secret = format!("{}{}", "gsk_", "abcdefghijklmnopqrstuvwxyz012345");
    let e = acts::session_send(&t.core, "demo", &format!("use {secret}")).unwrap_err();
    assert_eq!(e.code, ErrorCode::SecretDetected);
    assert!(!e.message.contains(&secret));
    assert!(t.confirm.shown().is_empty(), "refused before the native confirm");
    assert!(t.deliver.copies().is_empty() && t.deliver.opened().is_empty());
}

#[test]
fn app_open_terminal_needs_a_click_and_copies_nothing() {
    let t = Sessions::new(Choice::Cancel);
    acts::session_open_terminal(&t.core, "demo").unwrap();
    assert_eq!(t.deliver.opened().len(), 1);
    assert!(t.deliver.copies().is_empty() && t.confirm.shown().is_empty());
}

#[test]
fn app_settings_never_persist_secret_drafts() {
    let t = Sessions::new(Choice::Cancel);
    let secret = format!("{}{}", "gsk_", "abcdefghijklmnopqrstuvwxyz012345");
    let out = reads::settings_set(
        &t.core,
        &json!({"drafts": {"demo": format!("ordinary text\n{secret}")}}),
    )
    .unwrap();
    assert!(out.drafts["demo"].contains(&secret), "the draft stays in memory");
    let file = std::fs::read_to_string(t.core.paths.settings()).unwrap();
    assert!(!file.contains(&secret) && !file.contains("ordinary text"), "{file}");
    assert!(reads::settings_get(&t.core).drafts["demo"].contains(&secret));

    let before = t.core.settings();
    let too_long = "x".repeat(8_001);
    let e = reads::settings_set(&t.core, &json!({"drafts": {"demo": too_long}})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert_eq!(
        t.core.settings().drafts,
        before.drafts,
        "an over-cap patch changes nothing"
    );
    let e = reads::settings_set(&t.core, &json!({"drafts": {"unknown": "text"}})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
}

#[derive(Default)]
struct FeedEvents(Mutex<Vec<FeedAppended>>);

impl Emit for FeedEvents {
    fn projects_changed(&self, _: &AppCore) {}
    fn status_changed(&self, _: &caster_app::ipc::types::StatusChanged) {}
    fn notice(&self, _: &caster_app::ipc::types::Notice) {}
    fn feed_appended(&self, ev: &FeedAppended) {
        self.0.lock().unwrap().push(ev.clone());
    }
}

#[test]
fn app_feed_pages_appends_and_replaces() {
    let t = Sessions::new(Choice::Cancel);
    let first = feed::page(&t.core, "demo", None).unwrap();
    assert!(first.session.live && first.items.len() > 10, "{first:?}");
    assert!(first.items.iter().any(|i| i.text.contains("G1-S4 review")));
    let before = feed::page(&t.core, "demo", Some(first.items[2].seq)).unwrap();
    assert!(!before.items.is_empty());
    assert!(before.items.iter().all(|i| i.seq < first.items[2].seq));

    let appended = "{\"type\":\"assistant\",\"uuid\":\"new\",\"timestamp\":\"2026-11-15T15:04:00Z\",\"message\":{\"model\":\"claude-opus-5-5\",\"content\":[{\"type\":\"text\",\"text\":\"One new answer.\"}]}}\n";
    std::fs::OpenOptions::new()
        .append(true)
        .open(&t.transcript)
        .and_then(|mut f| std::io::Write::write_all(&mut f, appended.as_bytes()))
        .unwrap();
    let events = Arc::new(FeedEvents::default());
    t.core.set_emit(events.clone());
    feed::poll(&t.core, "demo");
    assert_eq!(events.0.lock().unwrap().len(), 1);
    assert_eq!(events.0.lock().unwrap()[0].feed.items[0].text, "One new answer.");

    t.write_transcript(&owner_message("A replacement transcript.", "2026-11-15T15:05:00Z"));
    feed::poll(&t.core, "demo");
    let events = events.0.lock().unwrap();
    let last = events.last().unwrap();
    assert!(last.replaced && last.feed.items.len() == 1, "{last:?}");
}

#[test]
fn app_dump_fixture_feed_snapshot() {
    let world = acts_world();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/transcripts/orchestrator.jsonl");
    let launch = LaunchOpts {
        feed_from: Some(fixture),
        ..launch_c(&world)
    };
    let core = core_for(&world, launch);
    let value = json(&feed::page(&core, "demo", None).unwrap());
    insta::assert_json_snapshot!("feed", redact(&value, world.scratch()));
}

#[test]
fn app_owner_act_hint_appears_in_the_send_confirm() {
    let t = Sessions::new(Choice::Cancel);
    acts::session_send(&t.core, "demo", "go").unwrap();
    assert!(t.confirm.shown()[0].message.contains("owner act (user prompt)"));
}

#[test]
fn app_send_owner_gate_still_applies() {
    let world = acts_world();
    let mut facts = OwnerFacts {
        agent_markers: vec!["KIMI_CODE".into()],
        ..owner_facts()
    };
    facts.launch = LaunchProof::None("test");
    let core = act_core(&world, &facts);
    let e: CasterError = acts::session_send(&core, "demo", "text").unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly);
}
