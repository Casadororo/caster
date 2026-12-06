//! The read commands of the screens D2 adds (docs/design/app.md §3.4, D2 rows) over the golden demo world,
//! seeded through the CLI's registry with a question, a decision and a queue note: each command's JSON is
//! snapshotted with insta (the frontend's test IPC answers from these snapshots, §6.3), equals the CLI's data, and
//! checks its inputs before anything else.

mod common;

use caster_app::ipc::types::HistorySpan;
use caster_app::reads;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::GlobalOpts;
use common::*;
use serde_json::{Value, json};
use std::path::Path;

/// Snapshots under the `reads__` prefix, beside D1a's, so the frontend fixtures find them all in one place.
fn snap(name: &str, v: &Value, scratch: &Path) {
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        // Timestamps first (whole), then the day the queue and the decisions name.
        insta::assert_json_snapshot!(format!("reads__{name}"), redact_today(redact(v, scratch)));
    });
}

/// The CLI's context on the world: `caster -C <repo> --json` with the world's environment.
fn cli_ctx(app: &App) -> caster_op::Ctx {
    let mut opts = GlobalOpts::default();
    opts.json = true;
    opts.project = Some(app.world.root().to_path_buf());
    caster::app_context(&opts, app.world.env_facts()).expect("a CLI context")
}

/// Adds what the read screens show to the world, through the CLI's registry as an orchestrator would: an open
/// question with two options and a default that blocks a slice, a recorded decision and a queue note.
fn seed(app: &App) {
    // The owner's terminal: `decision add` is an owner act.
    let vars = app
        .world
        .vars()
        .into_iter()
        .map(|(k, v)| (k, v.to_string_lossy().into_owned()))
        .collect();
    let mut opts = GlobalOpts::default();
    opts.json = true;
    opts.project = Some(app.world.root().to_path_buf());
    let ctx = caster::app_context(&opts, caster_op::EnvFacts::from_vars(vars, true, true)).expect("a CLI context");
    let registry = caster::registry();
    registry
        .run_json(
            &ctx,
            "ask.add",
            json!({
                "title": "Retry policy",
                "question": "How should the client retry failed calls?",
                "context": "The provider times out under load.",
                "options": ["a=Fixed delay, 3 tries", "b=Exponential backoff, 5 tries"],
                "default": "a",
                "blocks": ["G1-S2"],
            }),
        )
        .expect("ask.add");
    registry
        .run_json(&ctx, "decision.add", json!({"text": "Logs are JSON lines."}))
        .expect("decision.add");
    registry
        .run_json(&ctx, "queue.note", json!({"text": "rerun the bench after G1-S2"}))
        .expect("queue.note");
}

/// Today's date (UTC and local) replaced with `[date]`: the queue and the decisions name the day.
fn redact_today(v: Value) -> Value {
    let mut text = serde_json::to_string(&v).unwrap();
    for day in [
        chrono::Utc::now().format("%Y-%m-%d").to_string(),
        chrono::Local::now().format("%Y-%m-%d").to_string(),
    ] {
        text = text.replace(&day, "[date]");
    }
    serde_json::from_str(&text).unwrap()
}

/// A read's JSON (or its error) for a snapshot.
fn answer(r: Result<Value, CasterError>) -> Value {
    r.unwrap_or_else(|e| json!({ "error": e }))
}

#[test]
fn app_read_screens_answer_on_the_demo_world() {
    let app = App::new();
    seed(&app);
    let core = &app.core;
    let s = app.world.scratch();
    snap("owner_state", &answer(reads::owner_state(core, "demo")), s);
    let q = reads::questions(core, "demo").unwrap();
    assert_eq!(q["questions"].as_array().map(Vec::len), Some(1), "{q}");
    snap("questions", &answer(Ok(q)), s);
    snap("slice_show", &answer(reads::slice_show(core, "demo", "G1-S1")), s);
    snap("slice_explain", &answer(reads::slice_explain(core, "demo", "G1-S1")), s);
    snap("review_show", &answer(reads::review_show(core, "demo", "G1-S1")), s);
    snap("budget", &answer(reads::budget(core, "demo")), s);
    snap("quota", &answer(reads::quota(core, "demo", HistorySpan::Day)), s);
    let d = reads::decisions(core, "demo").unwrap();
    assert!(d.to_string().contains("Logs are JSON lines"), "{d}");
    snap("decisions", &answer(Ok(d)), s);
    let mut queue = reads::queue_show(core, "demo", None).unwrap();
    assert!(queue.to_string().contains("rerun the bench"), "{queue}");
    // A note starts with the local time it was added (`- 14:05 …`), fixed here as 14:05.
    for n in queue["notes"].as_array_mut().into_iter().flatten() {
        let text = n.as_str().unwrap_or_default();
        let fixed = match text.get(..8) {
            Some(head) if head.starts_with("- ") && head.as_bytes()[4] == b':' => format!("- 14:05{}", &text[7..]),
            _ => text.to_string(),
        };
        *n = Value::String(fixed);
    }
    snap("queue_show", &answer(Ok(queue)), s);
    snap("next_actions", &answer(reads::next_actions(core, "demo")), s);
    // The status these answers go with: the seeded question shows in the card.
    let status = reads::project_status(core, "demo").unwrap();
    assert_eq!(status.card.owner.open_questions, 1);
    snap("project_status_seeded", &json(&status), s);
}

#[test]
fn app_d2_reads_match_cli_data() {
    let app = App::new();
    seed(&app);
    let core = &app.core;
    let ctx = cli_ctx(&app);
    let registry = caster::registry();
    let cli = |op: &str, input: Value| registry.run_json(&ctx, op, input).map(|r| r.json);
    let same = |what: &str, a: Result<Value, CasterError>, b: Result<Value, CasterError>| {
        assert_eq!(a.map_err(|e| e.code), b.map_err(|e| e.code), "{what}");
    };
    same(
        "owner_state",
        reads::owner_state(core, "demo"),
        cli("owner.state", json!({})),
    );
    same(
        "questions",
        reads::questions(core, "demo"),
        cli("ask.list", json!({"open": true, "limit": 200})),
    );
    for id in ["G1-S1", "G1-S2", "G2-S1"] {
        same(
            "slice_show",
            reads::slice_show(core, "demo", id),
            cli(
                "slice.show",
                json!({"id": id, "include": ["evidence", "review", "brief"]}),
            ),
        );
        same(
            "slice_explain",
            reads::slice_explain(core, "demo", id),
            cli("slice.explain", json!({"id": id})),
        );
        same(
            "review_show",
            reads::review_show(core, "demo", id),
            cli("review.show", json!({"id": id})),
        );
    }
    same("budget", reads::budget(core, "demo"), cli("budget", json!({})));
    for span in [HistorySpan::Recent, HistorySpan::Day, HistorySpan::Week] {
        same(
            "quota",
            reads::quota(core, "demo", span),
            cli("quota", json!({"history": span.as_str()})),
        );
    }
    same(
        "decisions",
        reads::decisions(core, "demo"),
        cli("decision.list", json!({})),
    );
    same(
        "queue_show",
        reads::queue_show(core, "demo", None),
        cli("queue.show", json!({})),
    );
    same(
        "queue_show on a date",
        reads::queue_show(core, "demo", Some("2026-01-02")),
        cli("queue.show", json!({"date": "2026-01-02"})),
    );
    same(
        "next_actions",
        reads::next_actions(core, "demo"),
        cli("next", json!({"limit": 10})),
    );
}

#[test]
fn app_d2_inputs_are_checked_before_anything_else() {
    let app = App::new();
    let core = &app.core;
    let usage = |r: Result<Value, CasterError>, what: &str| {
        let e = r.expect_err(what);
        assert_eq!(e.code, ErrorCode::Usage, "{what}: {e:?}");
        assert!(e.message.len() < 160, "the echoed input is clipped: {}", e.message);
    };
    let long = format!("G1-S{}", "1".repeat(500));
    for bad in ["", "../demo", "nope", "C:/Windows", long.as_str()] {
        usage(reads::owner_state(core, bad), "owner_state project");
        usage(reads::questions(core, bad), "questions project");
        usage(reads::budget(core, bad), "budget project");
        usage(reads::quota(core, bad, HistorySpan::Day), "quota project");
        usage(reads::decisions(core, bad), "decisions project");
        usage(reads::queue_show(core, bad, None), "queue_show project");
        usage(reads::next_actions(core, bad), "next_actions project");
        usage(reads::slice_show(core, bad, "G1-S1"), "slice_show project");
    }
    // A slice ID parses with the project's grammar and is a known ID; nothing else reaches the registry.
    for bad in [
        "",
        "G9-S9",
        "../G1-S1",
        "G1-S1/../x",
        "C:/x",
        "*",
        "G1-S*",
        "G1-S1 --all",
        long.as_str(),
    ] {
        usage(reads::slice_show(core, "demo", bad), bad);
        usage(reads::slice_explain(core, "demo", bad), bad);
        usage(reads::review_show(core, "demo", bad), bad);
    }
    for bad in ["today", "2026-13-01", "2026-1-2", "../2026-01-02", "2026-01-02x", ""] {
        usage(reads::queue_show(core, "demo", Some(bad)), bad);
    }
    assert!(reads::queue_show(core, "demo", Some("2026-01-02")).is_ok());
    assert!(reads::slice_show(core, "demo", "G1-S1").is_ok());
}

#[test]
fn app_dump_holds_every_d2_read() {
    let app = App::new();
    seed(&app);
    let d = reads::dump(&app.core);
    for key in [
        "owner_state",
        "questions",
        "budget",
        "quota",
        "decisions",
        "queue_show",
        "next_actions",
    ] {
        assert!(d[key]["demo"].is_object(), "{key}: {}", d[key]);
        assert!(d[key]["demo"].get("error").is_none(), "{key}: {}", d[key]["demo"]);
    }
    for key in ["slice_show", "slice_explain", "review_show", "proof_show"] {
        let by_id = d[key]["demo"].as_object().unwrap_or_else(|| panic!("{key}"));
        for id in ["G1-S1", "G1-S2", "G2-S1"] {
            assert!(by_id.contains_key(id), "{key} {id}");
        }
    }
    assert!(d["slice_show"]["demo"]["G1-S1"]["row"].is_object());
    assert!(d["project_status"]["demo"]["card"].is_object());
}
