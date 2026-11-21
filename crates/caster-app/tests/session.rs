//! The Session screen's Rust side (D5b): feed pages and deltas, the orchestrator's terminal on a click, and drafts
//! whose caps and secret guard are enforced by Rust rather than by the webview. The app hands no text to a session
//! (brief E2, docs/design/engine.md §7).

mod common;

use caster_app::acts;
use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::feed;
use caster_app::ipc::types::FeedAppended;
use caster_app::projects::LaunchOpts;
use caster_app::reads;
use caster_app::send::RecordingDeliver;
use caster_app::state::AppCore;
use caster_app::worker::Emit;
use caster_contracts::ErrorCode;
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
fn app_open_terminal_needs_a_click_and_copies_nothing() {
    let t = Sessions::new(Choice::Cancel);
    acts::session_open_terminal(&t.core, "demo").unwrap();
    assert_eq!(t.deliver.opened(), [vec!["caster-test-no-claude", "attach", "a3f9c2"]]);
    assert!(t.confirm.shown().is_empty(), "a click, no confirm and no text");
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
