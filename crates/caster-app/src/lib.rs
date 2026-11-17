//! caster-app: the desktop app's Rust core (docs/design/app.md).
//!
//! The app links caster's crates directly and reads the same contracts as the CLI and the cockpit. Its IPC is the
//! command list of [`command_list::COMMANDS`]: no command takes a path, a URL, a command or a glob. The reads write
//! nothing but the app's own settings; the owner acts ([`acts`]) write only through caster's registry ops, after the
//! owner check and a native confirm ([`confirm`]), and "act and tell" hands a nudge over through [`send`] alone. The
//! window is built in Rust and hardened ([`window`]); the worker runs collector rounds one at a time ([`worker`]).
//!
//! [`run`] starts the window, the worker and the file watcher ([`watch`]); with a smoke report file it also runs the
//! `--smoke` self-test ([`smoke`]). The headless modes (`--write-ipc`, `--dump-ipc`, `--check-launch`) never build a
//! Tauri app.

// Without `custom-protocol`, tauri-build treats a build as a development build: the exe would load `build.devUrl`
// (whatever listens on 127.0.0.1:5173) under the dev CSP. A release build is shipped, so it must embed `app/dist`.
#[cfg(all(not(debug_assertions), not(feature = "custom-protocol")))]
compile_error!("a release build of caster-app needs `--features custom-protocol` (docs/design/app.md §3.1)");

pub mod acts;
pub mod command_list;
pub mod commands;
pub mod confirm;
pub mod feed;
pub mod geometry;
pub mod launch;
pub mod owner;
pub mod paths;
pub mod projects;
pub mod reads;
pub mod send;
pub mod settings;
pub mod smoke;
pub mod start;
pub mod state;
pub mod version;
pub mod watch;
pub mod window;
pub mod worker;

pub mod ipc {
    pub mod manifest;
    pub mod types;
}

use crate::ipc::types::{Notice, OwnerCheck, StatusChanged};
use crate::state::AppCore;
use crate::worker::Emit;
use std::sync::Arc;
use tauri::{Emitter, Manager, Runtime};

/// The app's commands, state and plugins on a builder: shared by [`run`] and the wiring tests, which build on
/// `tauri::test::mock_builder()` with the real context. The dialog and the hand-off's plugins are used from Rust
/// only: the capability grants the webview none of their commands (§4.4).
pub fn builder<R: Runtime>(core: Arc<AppCore>, b: tauri::Builder<R>) -> tauri::Builder<R> {
    b.plugin(tauri_plugin_dialog::init())
        .plugin(send::plugin())
        .manage(core)
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::projects_list,
            commands::focus_project,
            commands::project_status,
            commands::project_refresh,
            commands::settings_get,
            commands::settings_set,
            commands::smoke_report,
            commands::owner_state,
            commands::questions,
            commands::slice_show,
            commands::slice_explain,
            commands::review_show,
            commands::budget,
            commands::quota,
            commands::decisions,
            commands::queue_show,
            commands::next_actions,
            commands::act_hold,
            commands::act_go,
            commands::act_signoff,
            commands::act_answer,
            commands::act_allow_protected,
            commands::queue_note,
            commands::session_feed,
            commands::session_send,
            commands::session_open_terminal,
        ])
}

/// Emits to the main window only (§3.5).
struct TauriEmit<R: Runtime>(tauri::AppHandle<R>);

impl<R: Runtime> Emit for TauriEmit<R> {
    fn projects_changed(&self, core: &AppCore) {
        let _ = self.0.emit_to(window::MAIN, "projects:changed", core.projects_view());
    }

    fn status_changed(&self, ev: &StatusChanged) {
        let _ = self.0.emit_to(window::MAIN, "status:changed", ev);
    }

    fn notice(&self, n: &Notice) {
        let _ = self.0.emit_to(window::MAIN, "app:notice", n);
    }

    fn feed_appended(&self, ev: &crate::ipc::types::FeedAppended) {
        let _ = self.0.emit_to(window::MAIN, "feed:appended", ev);
    }

    fn owner_changed(&self, c: &OwnerCheck) {
        let _ = self.0.emit_to(window::MAIN, "owner:changed", c);
    }
}

/// The project a second launch names (§3.12): `--project <id>` of a slot, or `-C <dir>` of a slot's repository,
/// a relative `<dir>` taken from the second launch's own directory `cwd`. Everything else is ignored.
pub fn second_launch_target(core: &AppCore, argv: &[String], cwd: &std::path::Path) -> Option<String> {
    let mut it = argv.iter().skip(1);
    let mut wanted = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--project" => wanted = it.next().and_then(|id| core.slot(id).map(|s| s.id.clone())),
            "-C" | "--dir" => {
                wanted = it.next().and_then(|dir| {
                    let dir = cwd.join(dir);
                    core.slots()
                        .iter()
                        .find(|s| caster_op::same_path(&s.repo, &dir))
                        .map(|s| s.id.clone())
                });
            }
            _ => {}
        }
    }
    wanted
}

/// What a second launch may do (§3.12): focus the project it names ([`second_launch_target`]) and bring the window
/// up. A second launch never acts.
fn second_launch<R: Runtime>(app: &tauri::AppHandle<R>, core: &Arc<AppCore>, argv: &[String], cwd: &str) {
    if let Some(id) = second_launch_target(core, argv, std::path::Path::new(cwd)) {
        let _ = reads::focus_project(core, &id);
        TauriEmit(app.clone()).projects_changed(core);
    }
    window::open_main(app, core);
}

/// Runs the window: single instance (registered first, except in `--smoke`), the state, the commands, the window,
/// the worker and the file watcher. With `smoke`, the self-test of §6.4 writes its report there and decides the
/// exit code. Returns the app's exit code.
pub fn run(core: Arc<AppCore>, smoke: Option<std::path::PathBuf>) -> Result<i32, String> {
    let for_instance = core.clone();
    let for_setup = core.clone();
    let mut b = tauri::Builder::default();
    // Keyed by the app identifier: with the owner's app running, a smoke run would hand off to it and exit 0 having
    // tested nothing (§3.12).
    if smoke.is_none() {
        b = b.plugin(tauri_plugin_single_instance::init(move |app, argv, cwd| {
            second_launch(app, &for_instance, &argv, &cwd);
        }));
    }
    builder(core, b)
        .setup(move |app| {
            let handle = app.handle().clone();
            window::build_main(&handle, &for_setup)?;
            let theme_target = handle.clone();
            for_setup.set_theme_hook(Box::new(move |t| {
                if let Some(w) = theme_target.get_webview_window(window::MAIN) {
                    let _ = w.set_theme(window::native_theme(t));
                }
            }));
            // The owner's confirm and the hand-off; `--smoke` never runs an act (§6.4).
            for_setup.set_confirm(Arc::new(confirm::NativeConfirm::new(handle.clone())));
            for_setup.set_deliver(Arc::new(send::NativeDeliver::new(handle.clone())));
            let emit: Arc<dyn Emit> = Arc::new(TauriEmit(handle.clone()));
            for_setup.set_emit(emit.clone());
            let tx = worker::start(for_setup.clone(), emit.clone());
            for_setup.set_jobs(tx);
            watch::start(for_setup.clone(), emit);
            if let Some(file) = smoke.clone() {
                smoke::start(handle, for_setup.clone(), file);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .map(|app| app.run_return(|_, _| {}))
        .map_err(|e| e.to_string())
}
