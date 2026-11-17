/// Every IPC command of the app (docs/design/app.md §3.4). `build.rs` includes this file and passes the list to
/// `tauri_build::AppManifest::commands`, so each command needs its own `allow-<command>` permission, and
/// `capabilities/main.json` grants exactly these. The handler, the manifest (`ipc.json`) and the capability are
/// all checked against this list.
pub const COMMANDS: &[&str] = &[
    "app_info",
    "projects_list",
    "focus_project",
    "project_status",
    "project_refresh",
    "settings_get",
    "settings_set",
    "smoke_report",
    "owner_state",
    "questions",
    "slice_show",
    "slice_explain",
    "review_show",
    "budget",
    "quota",
    "decisions",
    "queue_show",
    "next_actions",
    "act_hold",
    "act_go",
    "act_signoff",
    "act_answer",
    "act_allow_protected",
    "queue_note",
    "session_feed",
    "session_send",
    "session_open_terminal",
];
