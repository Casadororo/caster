mod common;

use caster_app::ipc::types::TraceEntry;
use caster_app::send::RecordingDeliver;
use caster_app::{diagnostics, reads, trace};
use common::*;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder};
use tauri::webview::InvokeRequest;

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
fn trace_records_every_command_with_redacted_args() {
    let app = App::new();
    let core = Arc::new(app.core);
    let tauri_app = caster_app::builder(core.clone(), mock_builder())
        .build(tauri::generate_context!())
        .expect("the mock app builds");
    let webview = tauri::WebviewWindowBuilder::new(&tauri_app, "main", Default::default())
        .build()
        .expect("the main window");
    let call = |cmd: &str, body: Value| get_ipc_response(&webview, request(cmd, body));

    let token = format!("ghp_{}", "Ab3".repeat(12));
    let answer = format!("private answer {token} and more");
    assert!(call("app_info", json!({})).is_ok());
    assert!(
        call(
            "act_answer",
            json!({"project": "demo", "n": 1, "answer": answer.clone()})
        )
        .is_err()
    );
    assert!(call("queue_note", json!({"project": "demo", "text": answer.clone()})).is_err());
    assert!(call("settings_set", json!({"patch": {"drafts": {"demo": answer.clone()}}})).is_ok());
    let long = "x".repeat(250);
    assert!(call("project_status", json!({"project": format!("{long}{token}")})).is_err());

    core.flush_trace();
    let log = std::fs::read_to_string(core.paths.ipc_log()).unwrap();
    assert!(!log.contains(&token), "the secret reached ipc.log: {log}");
    assert!(!log.contains("private answer"), "owner text reached ipc.log: {log}");
    assert!(!log.contains(&"x".repeat(201)), "a long argument was not cut");
    assert!(log.matches("chars").count() >= 3, "{log}");
    let entries = core.recent_trace(500);
    assert_eq!(entries.len(), 5, "{entries:?}");
    assert!(entries.iter().any(|e| e.command == "app_info" && e.ok));
    assert!(entries.iter().any(|e| e.command == "project_status" && !e.ok));
    let diagnostics = call("diagnostics_get", json!({}))
        .unwrap()
        .deserialize::<Value>()
        .unwrap();
    assert_eq!(diagnostics["versions"]["app"], caster_app::version::APP_VERSION);
}

#[test]
fn argument_parse_failure_is_traced_once() {
    let app = App::new();
    let core = Arc::new(app.core);
    let tauri_app = caster_app::builder(core.clone(), mock_builder())
        .build(tauri::generate_context!())
        .expect("the mock app builds");
    let webview = tauri::WebviewWindowBuilder::new(&tauri_app, "main", Default::default())
        .build()
        .expect("the main window");

    assert!(get_ipc_response(&webview, request("project_status", json!({"project": 42}))).is_err());
    let entries = core.recent_trace(500);
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(!entries[0].ok && entries[0].error.as_deref() == Some("IPC"));
    core.flush_trace();
    let log = std::fs::read_to_string(core.paths.ipc_log()).unwrap();
    assert_eq!(log.lines().count(), 1, "{log}");
    let entry: Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(entry["command"], "project_status");
    assert_eq!(entry["error"], "IPC");
}

#[test]
fn diagnostics_reports_owner_facts_and_recent_errors() {
    let app = App::new();
    let core = app.core;
    for _ in 0..505 {
        core.trace_event("projects:changed");
    }
    assert_eq!(core.recent_trace(500).len(), 500, "the ring keeps 500 records");
    let _ = trace::run(&core, "project_status", json!({"project": "nope"}), || {
        reads::project_status(&core, "nope")
    });
    std::fs::create_dir_all(&core.paths.root).unwrap();
    std::fs::write(
        core.paths.log(),
        (1..=60).map(|n| format!("line {n}\n")).collect::<String>(),
    )
    .unwrap();

    let d = diagnostics::get(&core);
    assert_eq!(d.versions.app, caster_app::version::APP_VERSION);
    assert!(!d.versions.plugin_tree.is_empty());
    assert_eq!(d.paths.data_dir, core.paths.root.display().to_string());
    assert!(d.paths.user_config.is_some() && d.paths.ops_dir.is_some());
    assert_eq!(d.owner_facts.len(), 5);
    assert!(d.owner_facts.iter().any(|f| f.name == "launch" && f.ok));
    assert!(d.owner_facts.iter().any(|f| f.name == "cli_version" && !f.ok));
    assert_eq!(d.trace.len(), 200);
    assert!(
        !d.trace[0].ok && d.trace[0].error.as_deref() == Some("USAGE"),
        "{:?}",
        d.trace[0]
    );
    assert!(d.trace.iter().filter(|e| e.event).all(|e| e.args == Value::Null));
    assert_eq!(d.app_log.len(), 50);
    assert_eq!(d.app_log[0], "line 11");
}

#[test]
fn diagnostics_keeps_an_error_before_three_hundred_events() {
    let app = App::new();
    let core = app.core;
    let _ = trace::run(&core, "project_status", json!({"project": "nope"}), || {
        reads::project_status(&core, "nope")
    });
    for _ in 0..300 {
        core.trace_event("projects:changed");
    }
    let d = diagnostics::get(&core);
    assert_eq!(d.trace.len(), 200);
    assert_eq!(d.trace[0].command, "project_status");
    assert!(!d.trace[0].ok && d.trace[0].error.as_deref() == Some("USAGE"));
}

#[test]
fn diagnostics_copy_text_has_no_secret() {
    let app = App::new();
    let core = app.core;
    let token = format!("ghp_{}", "Zy9".repeat(12));
    let _ = trace::run(&core, "project_status", json!({"project": token.clone()}), || {
        Ok(Value::Null)
    });
    std::fs::create_dir_all(&core.paths.root).unwrap();
    std::fs::write(core.paths.log(), format!("failed with {token}\n")).unwrap();
    let deliver = Arc::new(RecordingDeliver::default());
    core.set_deliver(deliver.clone());

    diagnostics::copy(&core).unwrap();
    let copies = deliver.copies();
    assert_eq!(copies.len(), 1);
    assert!(copies[0].contains("caster diagnostics"));
    assert!(!copies[0].contains(&token), "the secret reached the copied report");
    assert!(copies[0].contains("[redacted:"));
    assert!(!diagnostics::get(&core).app_log.join("\n").contains(&token));
}

#[test]
fn devtools_open_refuses_while_the_setting_is_off() {
    let app = App::new();
    let core = app.core;
    let error = core.show_devtools().unwrap_err();
    assert_eq!(error.code, caster_contracts::ErrorCode::Usage);

    let opened = Arc::new(AtomicBool::new(false));
    let hook_opened = opened.clone();
    core.set_devtools_hook(Box::new(move || {
        hook_opened.store(true, Ordering::SeqCst);
    }));
    let mut settings = core.settings();
    settings.devtools = true;
    core.set_settings(settings);
    let error = core.show_devtools().unwrap_err();
    assert!(error.message.contains("reopen the window"), "{error}");
    assert!(!opened.load(Ordering::SeqCst));

    core.set_window_devtools(true);
    core.show_devtools().unwrap();
    assert!(opened.load(Ordering::SeqCst));
}

#[test]
fn dump_includes_diagnostics_and_a_traced_command() {
    let app = App::new();
    let dump = reads::dump(&app.core);
    assert!(dump["diagnostics_get"]["versions"]["app"].is_string());
    assert!(
        dump["diagnostics_get"]["trace"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| { e["command"] == "app_info" && e["ok"] == true })
    );
}

#[test]
fn trace_entry_shape_defaults_to_an_event_free_command() {
    let entry = TraceEntry::default();
    assert!(!entry.event && entry.args == Value::Null);
}
