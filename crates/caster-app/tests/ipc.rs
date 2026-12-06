//! The IPC (docs/design/app.md §3.4, §3.7, §4.4): the manifest lists exactly the commands, the committed
//! `ipc.json` is current, no argument is a path, a URL, a command or a glob (in the manifest and in the handlers'
//! signatures), each command answers through Tauri's IPC (`tauri::test::mock_builder` with the real
//! `generate_context!()`, so the generated ACL applies), and every other command is refused (VA9).

mod common;

use caster_app::command_list::COMMANDS;
use caster_app::ipc::manifest::{Arg, ArgType, COMMAND_SPECS, manifest, manifest_text};
use caster_app::reads;
use common::*;
use serde_json::{Value, json};
use std::sync::Arc;
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder};
use tauri::webview::InvokeRequest;

const CRATE: &str = env!("CARGO_MANIFEST_DIR");

#[test]
fn app_ipc_manifest_is_current_and_lists_every_command() {
    let committed = std::fs::read_to_string(format!("{CRATE}/ipc.json")).expect("ipc.json is committed");
    assert_eq!(
        committed.replace("\r\n", "\n"),
        manifest_text(),
        "ipc.json is stale: run `cargo xtask app build`"
    );
    let names: Vec<&str> = COMMAND_SPECS.iter().map(|c| c.name).collect();
    assert_eq!(
        names, COMMANDS,
        "the manifest and command_list.rs list the same commands, in order"
    );

    // The capability grants the two event permissions and one `allow-<command>` per command, nothing else (the
    // identifier form is what tauri-build generates, VA2).
    let cap: Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{CRATE}/capabilities/main.json")).unwrap()).unwrap();
    let mut granted: Vec<String> = cap["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().to_string())
        .collect();
    granted.sort();
    let mut expected: Vec<String> = vec!["core:event:allow-listen".into(), "core:event:allow-unlisten".into()];
    expected.extend(COMMANDS.iter().map(|c| format!("allow-{}", c.replace('_', "-"))));
    expected.sort();
    assert_eq!(granted, expected);
    assert_eq!(cap["windows"], json!(["main"]));
    assert!(cap.get("remote").is_none(), "local only");
}

/// The words a field name must not contain: an argument naming a path, a file, a dir, a URL, a command or a glob.
const PATHLIKE: &[&str] = &[
    "path", "file", "dir", "url", "uri", "cmd", "command", "glob", "exe", "program",
];

/// Walks one argument schema: every field name, and every string, which must carry an `x-input` kind or be an
/// enum or a constant.
fn check_arg(schema: &Value, schemas: &Value, at: &str, seen: &mut Vec<String>) {
    if let Some(r) = schema.get("$ref").and_then(Value::as_str) {
        let name = r.rsplit('/').next().unwrap();
        if seen.iter().any(|s| s == name) {
            return;
        }
        seen.push(name.to_string());
        let target = schemas
            .get(name)
            .or_else(|| {
                // A `$defs` entry of one of the app schemas.
                schemas
                    .as_object()
                    .unwrap()
                    .values()
                    .find_map(|s| s.get("$defs").and_then(|d| d.get(name)))
            })
            .unwrap_or_else(|| panic!("{at}: unresolved {r}"));
        check_arg(target, schemas, &format!("{at}->{name}"), seen);
        return;
    }
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        for (k, v) in props {
            let lower = k.to_lowercase();
            assert!(
                !PATHLIKE.iter().any(|w| lower.contains(w)),
                "{at}.{k}: an argument field named like a path, URL, command or glob"
            );
            check_arg(v, schemas, &format!("{at}.{k}"), seen);
        }
    }
    for key in ["anyOf", "oneOf"] {
        for alt in schema.get(key).and_then(Value::as_array).into_iter().flatten() {
            check_arg(alt, schemas, at, seen);
        }
    }
    if let Some(v) = schema.get("additionalProperties").filter(|v| v.is_object()) {
        check_arg(v, schemas, at, seen);
    }
    let is_string = match schema.get("type") {
        Some(Value::String(t)) => t == "string",
        Some(Value::Array(a)) => a.iter().any(|t| t == "string"),
        _ => false,
    };
    if is_string {
        let kind = schema.get("x-input").is_some();
        let closed = schema.get("enum").is_some() || schema.get("const").is_some();
        let capped = schema.get("maxLength").and_then(Value::as_u64).is_some();
        assert!(kind || closed || capped, "{at}: a free string argument");
    }
}

#[test]
fn the_app_has_no_executor_command() {
    let names: Vec<&str> = COMMAND_SPECS.iter().map(|c| c.name).collect();
    assert!(!names.is_empty() && !COMMANDS.is_empty());
    for name in COMMANDS.iter().copied().chain(names) {
        assert!(!name.to_lowercase().contains("executor"), "executor command: {name}");
    }
}

/// E5a (docs/design/engine.md §11): the orchestrator session left the app. No command, event, schema, permission or
/// source file of the Start console, the session feed, the session terminal or the compose drafts is left.
#[test]
fn the_app_has_no_session_command() {
    let m = manifest();
    let commands: Vec<&str> = COMMAND_SPECS.iter().map(|c| c.name).collect();
    for name in COMMANDS.iter().chain(commands.iter()) {
        assert!(!name.starts_with("session_"), "a session command: {name}");
    }
    let events: Vec<&str> = caster_app::ipc::manifest::EVENT_SPECS.iter().map(|e| e.name).collect();
    for gone in ["feed:appended", "start:changed"] {
        assert!(!events.contains(&gone), "{gone}");
    }
    for gone in ["FeedAppended", "StartState", "StartChanged", "StartWord"] {
        assert!(m["schemas"].get(gone).is_none(), "{gone}");
        assert!(!manifest_text().contains(&format!("\"{gone}\"")), "{gone}");
    }
    assert!(m["schemas"]["Settings"]["properties"].get("drafts").is_none());
    let caps = std::fs::read_to_string(format!("{CRATE}/capabilities/main.json")).unwrap();
    assert!(!caps.contains("allow-session"), "{caps}");
    for f in [
        "session_feed",
        "session_open_terminal",
        "session_start",
        "session_start_state",
    ] {
        assert!(
            !std::path::Path::new(&format!("{CRATE}/permissions/autogenerated/{f}.toml")).exists(),
            "{f}"
        );
    }
    assert!(!std::path::Path::new(&format!("{CRATE}/src/console.rs")).exists());
    let commands_rs = std::fs::read_to_string(format!("{CRATE}/src/commands.rs")).unwrap();
    assert!(!commands_rs.contains("fn session_"));
    // An old settings file's drafts are ignored, and a patch with drafts is refused.
    assert!(caster_app::settings::parse_patch(&json!({"drafts": {"demo": "x"}})).is_err());
}

#[test]
fn app_ipc_takes_no_paths() {
    let m = manifest();
    let schemas = &m["schemas"];
    let mut args = 0;
    for c in m["commands"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        for a in c["args"].as_array().unwrap() {
            let arg = a["name"].as_str().unwrap();
            let lower = arg.to_lowercase();
            assert!(!PATHLIKE.iter().any(|w| lower.contains(w)), "{name}({arg})");
            check_arg(&a["schema"], schemas, &format!("{name}({arg})"), &mut Vec::new());
            args += 1;
        }
    }
    assert!(args >= 4, "the walk saw the arguments");

    // E5a's two owner texts are checked kinds with their caps: the gate command and the private origin's address.
    let kinds: Vec<(String, String, Value)> = m["commands"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| {
            c["args"].as_array().unwrap().iter().map(move |a| {
                (
                    c["name"].as_str().unwrap().to_string(),
                    a["name"].as_str().unwrap().to_string(),
                    a["schema"].clone(),
                )
            })
        })
        .collect();
    let of = |kind: &str| -> Vec<(String, String, Value)> {
        kinds.iter().filter(|(_, _, s)| s["x-input"] == kind).cloned().collect()
    };
    let gate = of("gate_command");
    assert_eq!(
        gate.iter().map(|(c, a, _)| format!("{c}({a})")).collect::<Vec<_>>(),
        ["adopt_plan(verify)", "adopt_apply(verify)"]
    );
    assert!(gate.iter().all(|(_, _, s)| s["maxLength"] == 1000));
    let origin = of("remote_address");
    assert_eq!(
        origin.iter().map(|(c, a, _)| format!("{c}({a})")).collect::<Vec<_>>(),
        ["adopt_apply(origin)"]
    );
    assert!(origin.iter().all(|(_, _, s)| s["maxLength"] == 300));
    // The settings patch has no free-string map left: the compose drafts went with the Session screen.
    assert!(schemas["SettingsPatch"]["properties"].get("drafts").is_none());

    // The walk catches each forbidden form.
    for (bad, why) in [
        (
            json!({"type": "object", "properties": {"repo_path": {"type": "string", "x-input": "project_id"}}}),
            "name",
        ),
        (
            json!({"type": "object", "properties": {"text": {"type": "string"}}}),
            "free string",
        ),
        (
            json!({"type": "object", "properties": {"target": {"type": ["string", "null"]}}}),
            "free string",
        ),
    ] {
        let r = std::panic::catch_unwind(|| check_arg(&bad, &json!({}), "probe", &mut Vec::new()));
        assert!(r.is_err(), "{why}: {bad}");
    }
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
fn app_commands_answer_through_the_ipc() {
    let app = App::new();
    let scratch = app.world.scratch().to_path_buf();
    let core = Arc::new(app.core);
    let tauri_app = caster_app::builder(core.clone(), mock_builder())
        .build(tauri::generate_context!())
        .expect("the mock app builds with the real context");
    let webview = tauri::WebviewWindowBuilder::new(&tauri_app, "main", Default::default())
        .build()
        .expect("the main window");
    let call = |cmd: &str, body: Value| -> Result<Value, Value> {
        get_ipc_response(&webview, request(cmd, body)).map(|b| b.deserialize::<Value>().unwrap())
    };

    let status = call("project_status", json!({"project": "demo"})).expect("project_status answers");
    assert_eq!(status["card"]["project"], "demo");
    let direct = json(&reads::project_status(&core, "demo").unwrap());
    assert_eq!(redact(&status, &scratch), redact(&direct, &scratch));

    let info = call("app_info", json!({})).expect("app_info answers");
    assert_eq!(info, json(&reads::app_info(&core)));
    let view = call("projects_list", json!({})).expect("projects_list answers");
    assert_eq!(view["projects"][0]["id"], "demo");
    let mode = call("app_mode", json!({})).expect("app_mode answers");
    assert_eq!(mode["mode"], "project");
    assert_eq!(mode["project"], "demo");
    let list = call("launcher_list", json!({})).expect("launcher_list answers");
    assert_eq!(list["projects"][0]["state"], "ready");
    assert_eq!(
        call("launcher_open", json!({"key": "../demo"})).unwrap_err()["code"],
        "USAGE",
        "a row key, never a path"
    );
    assert_eq!(
        call("project_refresh", json!({})).expect("no project: every project"),
        Value::Null
    );
    assert_eq!(
        call("project_refresh", json!({"project": "demo"})).unwrap(),
        Value::Null
    );
    let settings = call("settings_get", json!({})).expect("settings_get answers");
    assert_eq!(settings["theme"], "system");
    let settings = call("settings_set", json!({"patch": {"theme": "light"}})).expect("settings_set answers");
    assert_eq!(settings["theme"], "light");

    // Argument names are the camelCase Tauri maps; a wrong one or a refused input comes back as a CasterError.
    let e = call("project_status", json!({"project": "nope"})).unwrap_err();
    assert_eq!(e["code"], "USAGE", "{e}");
    let e = call("settings_set", json!({"patch": {"path": "C:/x"}})).unwrap_err();
    assert_eq!(e["code"], "USAGE", "{e}");
    assert!(
        call("project_status", json!({"repo": "demo"})).is_err(),
        "a missing argument is refused"
    );
    let e = call("smoke_report", json!({"report": {"screens": []}})).unwrap_err();
    assert_eq!(e["code"], "USAGE", "smoke_report outside --smoke: {e}");
}

#[test]
fn app_smoke_report_is_taken_only_in_smoke_mode() {
    let mut app = App::new();
    app.core.smoke = true;
    let core = Arc::new(app.core);
    let tauri_app = caster_app::builder(core.clone(), mock_builder())
        .build(tauri::generate_context!())
        .expect("the mock app builds with the real context");
    let webview = tauri::WebviewWindowBuilder::new(&tauri_app, "main", Default::default())
        .build()
        .expect("the main window");
    let call = |body: Value| get_ipc_response(&webview, request("smoke_report", body));
    let page = json!({"report": {
        "screens": [{"name": "projects", "landmarks": 9, "cards": 1, "ms": 120, "ok": true}],
        "errors": [],
        "csp_violations": []
    }});
    assert!(call(page).is_ok());
    let got = core.smoke_take().expect("the report waits for the smoke driver");
    assert_eq!(got.screens[0].cards, 1);
    // The page cannot claim the origin or the written files: Rust sets them.
    for extra in [json!({"origin": "http://tauri.localhost"}), json!({"written": []})] {
        assert!(call(json!({ "report": extra })).is_err(), "{extra}");
    }
    assert!(core.smoke_take().is_none());
}

#[test]
fn app_read_screen_commands_answer_through_the_ipc() {
    let app = App::new();
    let scratch = app.world.scratch().to_path_buf();
    let core = Arc::new(app.core);
    let tauri_app = caster_app::builder(core.clone(), mock_builder())
        .build(tauri::generate_context!())
        .expect("the mock app builds with the real context");
    let webview = tauri::WebviewWindowBuilder::new(&tauri_app, "main", Default::default())
        .build()
        .expect("the main window");
    let call = |cmd: &str, body: Value| -> Result<Value, Value> {
        get_ipc_response(&webview, request(cmd, body)).map(|b| b.deserialize::<Value>().unwrap())
    };
    let same = |via_ipc: Value, direct: Value| assert_eq!(redact(&via_ipc, &scratch), redact(&direct, &scratch));

    let p = json!({"project": "demo"});
    same(
        call("owner_state", p.clone()).expect("owner_state"),
        reads::owner_state(&core, "demo").unwrap(),
    );
    same(
        call("questions", p.clone()).expect("questions"),
        reads::questions(&core, "demo").unwrap(),
    );
    same(
        call("budget", p.clone()).expect("budget"),
        reads::budget(&core, "demo").unwrap(),
    );
    same(
        call("decisions", p.clone()).expect("decisions"),
        reads::decisions(&core, "demo").unwrap(),
    );
    let next = call("next_actions", p.clone()).expect("next_actions");
    assert!(next["actions"].is_array(), "{next}");
    let q = call("quota", json!({"project": "demo", "history": "7d"})).expect("quota");
    assert!(q["usage"].is_array(), "{q}");
    let queue = call("queue_show", json!({"project": "demo"})).expect("queue_show without a date");
    assert!(queue.is_object());
    call("queue_show", json!({"project": "demo", "date": "2026-01-02"})).expect("queue_show on a date");
    let slice = json!({"project": "demo", "id": "G1-S1"});
    let shown = call("slice_show", slice.clone()).expect("slice_show");
    assert_eq!(shown["row"]["id"], "G1-S1");
    let explained = call("slice_explain", slice.clone()).expect("slice_explain");
    assert_eq!(explained["id"], "G1-S1");
    // A slice without a review answers with the registry's error, as the CLI does.
    let review = call("review_show", slice);
    assert_eq!(
        review.map_err(|e| e["code"].clone()),
        reads::review_show(&core, "demo", "G1-S1").map_err(|e| json!(e.code)),
    );

    // The arguments are checked before anything else, and the span is one of three.
    for (cmd, body) in [
        ("quota", json!({"project": "demo", "history": "1h"})),
        ("quota", json!({"project": "demo"})),
        ("queue_show", json!({"project": "demo", "date": "../x"})),
        ("slice_show", json!({"project": "demo", "id": "../G1-S1"})),
        ("slice_show", json!({"project": "demo"})),
        ("owner_state", json!({"project": "nope"})),
        ("budget", json!({"repo": "demo"})),
    ] {
        assert!(call(cmd, body.clone()).is_err(), "{cmd} {body}");
    }
}

/// The Rust type a manifest argument has in its handler's signature.
fn rust_type(a: &Arg) -> String {
    let base = match a.ty {
        ArgType::Str(_) => "String",
        ArgType::App("SettingsPatch") => "serde_json::Value",
        ArgType::App("SmokePage") => "SmokePage",
        ArgType::App("HistorySpan") => "HistorySpan",
        ArgType::App("QuestionNumber") => "u32",
        ArgType::App("EvidenceEntry") => "u32",
        ArgType::App("FeedSequence") => "u64",
        ArgType::App("AdoptStepKind") => "crate::ipc::types::AdoptStepKind",
        ArgType::App("OwnerLanguage") => "crate::ipc::types::OwnerLanguage",
        ArgType::App(other) => panic!("no handler type is allowed for {other}"),
    };
    if a.optional {
        format!("Option<{base}>")
    } else {
        base.to_string()
    }
}

/// The parameters of each `#[tauri::command]` in `src/commands.rs`, `State` aside, as (name, type) pairs.
fn handler_signatures(src: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out = Vec::new();
    for chunk in src.split("#[tauri::command]").skip(1) {
        let sig = chunk.trim_start();
        let sig = sig.strip_prefix("pub ").unwrap_or(sig);
        let sig = sig.strip_prefix("async ").unwrap_or(sig);
        let rest = sig.strip_prefix("fn ").expect("a command is a fn");
        let (name, rest) = rest.split_once('(').expect("a parameter list");
        let (mut parens, mut angles) = (1, 0);
        let mut params = Vec::new();
        let mut cur = String::new();
        for c in rest.chars() {
            match c {
                '(' => parens += 1,
                ')' => parens -= 1,
                '<' => angles += 1,
                '>' => angles -= 1,
                _ => {}
            }
            if parens == 0 {
                break;
            }
            if c == ',' && parens == 1 && angles == 0 {
                params.push(std::mem::take(&mut cur));
            } else {
                cur.push(c);
            }
        }
        params.push(cur);
        let params = params
            .iter()
            .filter(|p| !p.trim().is_empty())
            .map(|p| {
                let (n, t) = p.split_once(':').expect("name: type");
                (n.trim().to_string(), t.split_whitespace().collect::<String>())
            })
            .filter(|(_, t)| !t.starts_with("State<"))
            .collect();
        out.push((name.trim().to_string(), params));
    }
    out
}

#[test]
fn app_command_signatures_match_the_manifest() {
    let src = std::fs::read_to_string(format!("{CRATE}/src/commands.rs")).unwrap();
    let handlers = handler_signatures(&src);
    let names: Vec<&str> = handlers.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names, COMMANDS,
        "commands.rs defines exactly the listed commands, in order"
    );
    // Each handler takes exactly the manifest's arguments, with the one Rust type each kind allows: a project ID is a
    // `String` checked against the slots, a settings patch a `serde_json::Value` parsed into the known keys. A new
    // `path: String`, or a `String` listed as a project ID under another name, fails here.
    for (name, params) in &handlers {
        let spec = COMMAND_SPECS.iter().find(|c| c.name == name).unwrap();
        let want: Vec<(String, String)> = spec.args.iter().map(|a| (a.name.to_string(), rust_type(a))).collect();
        assert_eq!(params, &want, "{name}");
    }
    // The handler macro lists the same commands and argument names as the manifest.
    let lib = std::fs::read_to_string(format!("{CRATE}/src/lib.rs")).unwrap();
    let registered = handler_macro(&lib);
    let names: Vec<&str> = registered.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, COMMANDS);
    for (name, args) in registered {
        assert_eq!(args.first().map(String::as_str), Some("core"), "{name}");
        let spec = COMMAND_SPECS.iter().find(|c| c.name == name).unwrap();
        let want: Vec<String> = spec.args.iter().map(|a| a.name.to_string()).collect();
        assert_eq!(&args[1..], want, "{name}");
    }
    let probe = "generate_handler![ // ]\n app_info(core), /* ] */ project_status(\n core, project,\n),]";
    assert_eq!(
        handler_macro(probe),
        vec![
            ("app_info".into(), vec!["core".into()]),
            ("project_status".into(), vec!["core".into(), "project".into()]),
        ]
    );

    // The parser sees a forbidden parameter.
    let probe = "#[tauri::command]\npub async fn focus_project(core: State<'_, Shared>, path: String) -> R {";
    assert_eq!(
        handler_signatures(probe),
        vec![(
            "focus_project".to_string(),
            vec![("path".to_string(), "String".to_string())]
        )]
    );
}

#[test]
fn app_ipc_denies_unlisted_commands() {
    let app = App::new();
    let core = Arc::new(app.core);
    let tauri_app = caster_app::builder(core, mock_builder())
        .build(tauri::generate_context!())
        .expect("the mock app builds with the real context");
    let webview = tauri::WebviewWindowBuilder::new(&tauri_app, "main", Default::default())
        .build()
        .expect("the main window");
    let call = |cmd: &str, body: Value| get_ipc_response(&webview, request(cmd, body));
    assert!(call("app_info", json!({})).is_ok(), "a granted command answers");
    for (cmd, body) in [
        ("write_file", json!({"path": "C:/x"})),
        ("plugin:window|close", json!({})),
        ("plugin:webview|create_webview_window", json!({})),
        (
            "plugin:event|emit",
            json!({"event": "projects:changed", "payload": null}),
        ),
        ("plugin:path|resolve_directory", json!({"directory": 1})),
        ("plugin:shell|open", json!({"path": "https://example.com"})),
        // The dialog and the hand-off's plugins are registered, and used from Rust only: their commands are not
        // granted to the webview (§4.4), so a script can neither show a dialog nor write the clipboard.
        ("plugin:dialog|message", json!({"message": "x", "buttons": "OkCancel"})),
        ("plugin:dialog|open", json!({"options": {}})),
        ("plugin:clipboard-manager|write_text", json!({"text": "go"})),
        ("plugin:clipboard-manager|read_text", json!({})),
    ] {
        assert!(call(cmd, body).is_err(), "{cmd} is refused");
    }
    // A page from another origin gets nothing, not even a granted command (the capability is local only).
    let mut remote = request("app_info", json!({}));
    remote.url = "https://example.com".parse().unwrap();
    assert!(
        get_ipc_response(&webview, remote).is_err(),
        "a remote origin is refused"
    );
}
