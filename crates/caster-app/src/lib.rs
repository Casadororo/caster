//! caster-app: the desktop app's Rust core (docs/design/app.md).
//!
//! The app links caster's crates directly and reads the same contracts as the CLI. Its IPC is the
//! command list of [`command_list::COMMANDS`]: no command takes a path, a URL, a command or a glob. The reads write
//! nothing but the app's own settings; the owner acts ([`acts`]) write only through caster's registry ops, after the
//! owner check and a native confirm ([`confirm`]), and only record: the app hands no text to any session ([`send`]
//! only opens the orchestrator's terminal on the owner's click). The window is built in Rust and hardened
//! ([`window`]); the worker runs collector rounds one at a time ([`worker`]).
//!
//! [`run`] starts the window, the worker and the file watcher ([`watch`]); with a smoke report file it also runs the
//! `--smoke` self-test ([`smoke`]). The headless modes (`--write-ipc`, `--dump-ipc`, `--check-launch`) never build a
//! Tauri app.

// Without `custom-protocol`, tauri-build treats a build as a development build: the exe would load `build.devUrl`
// (whatever listens on 127.0.0.1:5173) under the dev CSP. A release build is shipped, so it must embed `app/dist`.
#[cfg(all(not(debug_assertions), not(feature = "custom-protocol")))]
compile_error!("a release build of caster-app needs `--features custom-protocol` (docs/design/app.md §3.1)");

pub mod acts;
pub mod adopt;
pub mod checks;
pub mod command_list;
pub mod commands;
pub mod confirm;
pub mod console;
pub mod diagnostics;
pub mod executors;
pub mod feed;
pub mod geometry;
pub mod launch;
pub mod launcher;
pub mod notify;
pub mod owner;
pub mod paths;
pub mod projects;
pub mod reads;
pub mod send;
pub mod settings;
pub mod shell;
pub mod smoke;
pub mod start;
pub mod state;
pub mod trace;
pub mod tray;
pub mod version;
pub mod watch;
pub mod window;
pub mod worker;

pub mod ipc {
    pub mod manifest;
    pub mod types;
}

use crate::ipc::types::{AppMode, Notice, OwnerCheck, StatusChanged};
use crate::state::AppCore;
use crate::worker::Emit;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{Manager, Runtime};

/// The app's commands, state and plugins on a builder: shared by [`run`] and the wiring tests, which build on
/// `tauri::test::mock_builder()` with the real context. The dialog, notification and clipboard plugins are used from
/// Rust only: the capability grants the webview none of their commands (§4.4).
pub fn builder<R: Runtime>(core: Arc<AppCore>, b: tauri::Builder<R>) -> tauri::Builder<R> {
    b.plugin(tauri_plugin_dialog::init())
        .plugin(notify::plugin())
        .plugin(send::plugin())
        .manage(core.clone())
        .invoke_handler(trace::handler(
            core,
            trace::generate_handler![
                app_info(core),
                projects_list(core),
                project_status(core, project),
                project_refresh(core, project),
                settings_get(core),
                settings_set(core, patch),
                window_close(core),
                app_quit(core),
                smoke_report(core, report),
                owner_state(core, project),
                questions(core, project),
                slice_show(core, project, id),
                slice_explain(core, project, id),
                review_show(core, project, id),
                budget(core, project),
                quota(core, project, history),
                decisions(core, project),
                queue_show(core, project, date),
                next_actions(core, project),
                act_hold(core, project, reason),
                act_go(core, project, reason),
                act_signoff(core, project, gate, reason),
                act_answer(core, project, n, answer),
                act_allow_protected(core, project, id),
                queue_note(core, project, text),
                session_feed(core, project, before),
                session_open_terminal(core, project),
                adopt_view(core),
                adopt_plan(core, step, lang),
                adopt_apply(core, step, lang),
                adopt_undo(core),
                adopt_close(core),
                checks_run(core, project),
                checks_fix(core, project, check),
                session_start(core, project),
                session_start_state(core, project),
                executors_list(core, project),
                executor_plan(core, project, name, step),
                executor_apply(core, project, name, step),
                executor_smoke(core, project, name),
                executor_login(core, project, name),
                app_mode(core),
                launcher_list(core),
                launcher_open(core, key),
                launcher_open_folder(core),
                launcher_create(core, name),
                launcher_reveal(core, key),
                launcher_remove(core, key),
                launcher_delete(core, key),
                project_close(core),
                setup_checks(core),
                setup_fix(core, check),
                setup_open(core),
                diagnostics_get(core),
                diagnostics_copy(core),
                devtools_open(core),
                engine_status(core, project),
                step_feed(core, project, step, before),
                act_engine_start(core, project),
                act_engine_stop(core, project),
                act_release(core, project),
                frontend_error(core, screen, name, message, stack, components),
            ],
        ))
}

/// Emits to the main window only (§3.5).
struct TauriEmit<R: Runtime> {
    app: tauri::AppHandle<R>,
    core: Arc<AppCore>,
    notifications: Mutex<notify::Tracker>,
}

impl<R: Runtime> TauriEmit<R> {
    fn new(app: tauri::AppHandle<R>, core: Arc<AppCore>) -> Self {
        Self {
            app,
            core,
            notifications: Mutex::new(notify::Tracker::default()),
        }
    }
}

impl<R: Runtime> Emit for TauriEmit<R> {
    fn projects_changed(&self, core: &AppCore) {
        trace::emit(&self.app, &self.core, "projects:changed", core.projects_view());
        tray::update(&self.app, &self.core);
        let window_focused = self
            .app
            .get_webview_window(window::MAIN)
            .and_then(|w| w.is_focused().ok())
            .unwrap_or(false);
        // Only the open project notifies (§11.4): the tracker forgets the others, and a round of a project closed
        // since makes no toast.
        let open = core.focused();
        self.notifications
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .keep_only(open.as_deref());
        for slot in core.slots() {
            if open.as_deref() != Some(slot.id.as_str()) {
                continue;
            }
            let Some(snapshot) = slot.last() else { continue };
            let focused = window_focused;
            let toast = self
                .notifications
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .poll(
                    &slot.id,
                    &snapshot,
                    core.settings().notifications,
                    focused,
                    Instant::now(),
                );
            if let Some(toast) = toast {
                notify::show(&self.app, &self.core, &slot.id, toast);
            }
        }
    }

    fn status_changed(&self, ev: &StatusChanged) {
        trace::emit(&self.app, &self.core, "status:changed", ev);
    }

    fn notice(&self, n: &Notice) {
        trace::emit(&self.app, &self.core, "app:notice", n);
    }

    fn feed_appended(&self, ev: &crate::ipc::types::FeedAppended) {
        trace::emit(&self.app, &self.core, "feed:appended", ev);
    }

    fn owner_changed(&self, c: &OwnerCheck) {
        trace::emit(&self.app, &self.core, "owner:changed", c);
    }

    fn mode_changed(&self, mode: &AppMode) {
        trace::emit(&self.app, &self.core, "mode:changed", mode);
        tray::update(&self.app, &self.core);
        if let Some(w) = self.app.get_webview_window(window::MAIN) {
            window::fit_mode(&w, &self.core, mode.mode == crate::ipc::types::ModeWord::Project);
        }
    }
}

/// The folder a second launch names (§3.12, §11.6): the repository `-C <dir>` is in (a relative `<dir>` taken from
/// the second launch's own directory `cwd`), or the repository of `--project <id>` in the user config. Everything
/// else is ignored.
pub fn second_launch_target(core: &AppCore, argv: &[String], cwd: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut it = argv.iter().skip(1);
    let mut wanted = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--project" => {
                wanted = it.next().and_then(|id| {
                    let (user, _) = launcher::fresh_user(core).ok()?;
                    let repo = user.projects.get(id.as_str())?.repo.clone();
                    launcher::listed_folder(core, &repo)
                });
            }
            "-C" => {
                wanted = it.next().map(|dir| {
                    let p = cwd.join(dir);
                    launcher::launch_root(&std::fs::canonicalize(&p).unwrap_or(p))
                });
            }
            _ => {}
        }
    }
    wanted
}

/// What a second launch may do (§3.12, §11.6): switch to the project it names ([`second_launch_target`]), or to
/// its setup flow, and bring the window up. A second launch never acts; a project that does not open leaves the
/// window as it was, with the reason on the launcher.
fn second_launch<R: Runtime>(app: &tauri::AppHandle<R>, core: &Arc<AppCore>, argv: &[String], cwd: &str) {
    if let Some(folder) = second_launch_target(core, argv, std::path::Path::new(cwd)) {
        let core = core.clone();
        let app = app.clone();
        // The setup flow may read a plan through the CLI: off the event loop.
        std::thread::spawn(move || {
            if let Err(e) = launcher::open_path(&core, &folder) {
                core.set_launch_note(&adopt::redact(&e.message));
                core.mode_changed();
            }
            window::open_main(&app, &core);
        });
        return;
    }
    window::open_main(app, core);
}

/// Runs the tray, optional window, worker and file watcher. With `smoke`, the self-test writes its report and decides
/// the exit code. Returns the app's exit code.
pub fn run(core: Arc<AppCore>, smoke: Option<std::path::PathBuf>) -> Result<i32, String> {
    let for_instance = core.clone();
    let for_setup = core.clone();
    let for_run = core.clone();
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
            tray::build(&handle, &for_setup)?;
            if !for_setup.launch.hidden {
                window::build_main(&handle, &for_setup)?;
            }
            let theme_target = handle.clone();
            for_setup.set_theme_hook(Box::new(move |t| {
                if let Some(w) = theme_target.get_webview_window(window::MAIN) {
                    let _ = w.set_theme(window::native_theme(t));
                }
            }));
            let close_handle = handle.clone();
            let close_core = for_setup.clone();
            let quit_handle = handle.clone();
            for_setup.set_window_hooks(
                Box::new(move || {
                    if let Some(window) = close_handle.get_webview_window(window::MAIN) {
                        window::close_main(&window, &close_core);
                    }
                }),
                Box::new(move || quit_handle.exit(0)),
            );
            for_setup.set_devtools_hook(window::devtools_hook(&handle));
            // Explorer and the Recycle Bin (§11.4).
            for_setup.set_shell(Arc::new(shell::NativeShell::new(&for_setup.env)));
            // The owner's confirm, diagnostics clipboard and orchestrator's terminal; `--smoke` never runs an act.
            for_setup.set_confirm(Arc::new(confirm::NativeConfirm::new(handle.clone())));
            for_setup.set_deliver(Arc::new(send::NativeDeliver::new(handle.clone())));
            for_setup.set_console(Arc::new(console::NativeConsole::new(handle.clone(), for_setup.clone())));
            let emit: Arc<dyn Emit> = Arc::new(TauriEmit::new(handle.clone(), for_setup.clone()));
            for_setup.set_emit(emit.clone());
            let mode_emit = emit.clone();
            for_setup.set_mode_hook(Box::new(move |m| mode_emit.mode_changed(m)));
            let tx = worker::start(for_setup.clone(), emit.clone());
            for_setup.set_jobs(tx);
            watch::start(for_setup.clone(), emit);
            if let Some(file) = smoke.clone() {
                smoke::start(handle, for_setup.clone(), file);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .map(|app| {
            app.run_return(move |_, event| {
                if let tauri::RunEvent::ExitRequested { code, api, .. } = event
                    && code.is_none()
                    && for_run.settings().close_to_tray
                {
                    api.prevent_exit();
                }
            })
        })
        .map_err(|e| e.to_string())
}
