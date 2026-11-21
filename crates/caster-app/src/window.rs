//! The main window (docs/design/app.md §3.2, §4.4): the only place that builds a webview window.
//!
//! The window is built in Rust (`windows: []` in `tauri.conf.json`) so that it carries the hardening of §4.4: the
//! WebView2 profile under the app data dir, incognito, DevTools available to the setting-checked command, every
//! navigation away from the app's own origin stopped, and every new window denied.

use crate::geometry::{self, Geometry, LAUNCHER_MIN, LAUNCHER_SIZE, MIN_SIZE};
use crate::ipc::types::{Notice, NoticeLevel, Theme};
use crate::state::AppCore;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::webview::NewWindowResponse;
use tauri::{Manager, Runtime, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

/// The main window's label; the capability and every event target it.
pub const MAIN: &str = "main";
static CLOSING: AtomicBool = AtomicBool::new(false);
/// Whether the window has the project view's size (rather than the launcher's): only that size is saved (§11.1).
static PROJECT_SIZED: AtomicBool = AtomicBool::new(false);

/// Whether `url` is the app's own page. With the `custom-protocol` feature the page is served by Tauri's protocol
/// handler (`http://tauri.localhost` on Windows, `tauri://localhost` elsewhere); without it (`cargo xtask app dev`,
/// debug only) Vite's dev server on 127.0.0.1:5173.
pub fn is_app_url(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let protocol = (url.scheme() == "http" || url.scheme() == "https") && host == "tauri.localhost"
        || url.scheme() == "tauri" && host == "localhost";
    let dev =
        !cfg!(feature = "custom-protocol") && url.scheme() == "http" && host == "127.0.0.1" && url.port() == Some(5173);
    protocol || dev
}

/// The native theme for the app's theme setting: `None` follows Windows.
pub fn native_theme(t: Theme) -> Option<tauri::Theme> {
    match t {
        Theme::Dark => Some(tauri::Theme::Dark),
        Theme::Light => Some(tauri::Theme::Light),
        _ => None,
    }
}

/// Whether native DevTools are available in a window built with this setting.
pub fn native_devtools(enabled: bool) -> bool {
    enabled
}

/// Builds the main window. Called from `setup` for the first window; any later creation (D6: tray, single
/// instance, notifications) goes through [`open_main`], which builds off the calling handler (§3.2).
pub fn build_main<R: Runtime, M: Manager<R>>(manager: &M, core: &Arc<AppCore>) -> tauri::Result<WebviewWindow<R>> {
    CLOSING.store(false, Ordering::SeqCst);
    let saved = geometry::load(&core.paths);
    let devtools = native_devtools(core.settings().devtools);
    let project = !core.compact();
    PROJECT_SIZED.store(project, Ordering::SeqCst);
    let ((w, h), min) = if project {
        (saved.size(), MIN_SIZE)
    } else {
        (LAUNCHER_SIZE, LAUNCHER_MIN)
    };
    let mut b = WebviewWindowBuilder::new(manager, MAIN, WebviewUrl::App("index.html".into()))
        .title("caster")
        .inner_size(w, h)
        .min_inner_size(min.0, min.1)
        .maximized(project && saved.maximized)
        .theme(native_theme(core.settings().theme))
        .data_directory(core.paths.webview2())
        .incognito(true)
        .devtools(devtools)
        .on_navigation(is_app_url)
        .on_new_window(|_url, _features| NewWindowResponse::Deny);
    match saved.position().filter(|_| project) {
        Some((x, y)) => b = b.position(x, y),
        None => b = b.center(),
    }
    let window = b.build()?;
    core.set_window_devtools(devtools);
    let total = core.projects_view().projects.iter().map(|p| p.badges.needs_you).sum();
    crate::tray::update_window(&window, total);
    let saver = core.clone();
    let win = window.clone();
    window.on_window_event(move |e| {
        if let WindowEvent::CloseRequested { api, .. } = e {
            if saver.settings().close_to_tray {
                api.prevent_close();
                close_main(&win, &saver);
            } else {
                save_geometry(&win, &saver, false);
            }
        }
    });
    Ok(window)
}

/// Sizes the window for what it shows (§11.1): the launcher compact and centred, a project at its saved size. The
/// project view's size is saved as the window leaves it.
pub fn fit_mode<R: Runtime>(window: &WebviewWindow<R>, core: &Arc<AppCore>, project: bool) {
    if PROJECT_SIZED.load(Ordering::SeqCst) == project {
        return;
    }
    if project {
        let saved = geometry::load(&core.paths);
        let (w, h) = saved.size();
        let _ = window.set_min_size(Some(tauri::LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1)));
        let _ = window.set_size(tauri::LogicalSize::new(w, h));
        match saved.position() {
            Some((x, y)) => {
                let _ = window.set_position(tauri::LogicalPosition::new(x, y));
            }
            None => {
                let _ = window.center();
            }
        }
        if saved.maximized {
            let _ = window.maximize();
        }
    } else {
        save_geometry(window, core, false);
        let _ = window.unmaximize();
        let _ = window.set_min_size(Some(tauri::LogicalSize::new(LAUNCHER_MIN.0, LAUNCHER_MIN.1)));
        let _ = window.set_size(tauri::LogicalSize::new(LAUNCHER_SIZE.0, LAUNCHER_SIZE.1));
        let _ = window.center();
    }
    PROJECT_SIZED.store(project, Ordering::SeqCst);
}

fn save_geometry<R: Runtime>(window: &WebviewWindow<R>, core: &Arc<AppCore>, mark_note: bool) -> bool {
    // The launcher's size is fixed: only the project view's is kept, with the note mark either way.
    let mut g = if PROJECT_SIZED.load(Ordering::SeqCst) {
        core.geometry_to_save(current_geometry(window))
    } else {
        geometry::load(&core.paths)
    };
    let first = mark_note && !g.tray_note_seen;
    if first {
        g.tray_note_seen = true;
    }
    if let Err(err) = geometry::save(&core.paths, &g) {
        core.log_error("geometry", &err);
    }
    first
}

fn close_pending() -> bool {
    CLOSING.load(Ordering::SeqCst)
}

fn cancel_pending_close() {
    CLOSING.store(false, Ordering::SeqCst);
}

/// The one close-to-tray path used by native close, Ctrl+W and `--measure-tray`.
pub fn close_main<R: Runtime>(window: &WebviewWindow<R>, core: &Arc<AppCore>) {
    if CLOSING.swap(true, Ordering::SeqCst) {
        return;
    }
    let first = save_geometry(window, core, true);
    if first {
        crate::trace::emit(
            window.app_handle(),
            core,
            "app:notice",
            Notice::new(
                NoticeLevel::Info,
                "caster keeps running in the tray; Quit or Ctrl+Q exits",
            ),
        );
    }
    let window = window.clone();
    let destroy = move || {
        if close_pending() {
            let _ = window.destroy();
        }
    };
    if first {
        let _ = std::thread::Builder::new()
            .name("caster-app-close-note".into())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(1200));
                destroy();
            });
    } else {
        tauri::async_runtime::spawn(async move { destroy() });
    }
}

/// Opens DevTools only through the setting-checked command in `AppCore`.
pub fn open_devtools<R: Runtime>(window: &WebviewWindow<R>) {
    window.open_devtools();
}

pub fn devtools_hook<R: Runtime>(app: &tauri::AppHandle<R>) -> crate::state::WindowHook {
    let app = app.clone();
    Box::new(move || {
        if let Some(window) = app.get_webview_window(MAIN) {
            open_devtools(&window);
        }
    })
}

/// Opens the main window from a handler: the build runs in a task of its own, never in a synchronous handler,
/// where `WebviewWindowBuilder::build` deadlocks on Windows (§3.2). A window that exists is shown instead.
pub fn open_main<R: Runtime>(app: &tauri::AppHandle<R>, core: &Arc<AppCore>) {
    cancel_pending_close();
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        if core.take_open_needs() {
            crate::trace::emit(app, core, "app:open-needs", ());
        }
        return;
    }
    let (app, core) = (app.clone(), core.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(e) = build_main(&app, &core) {
            core.log_error(
                "window",
                &caster_contracts::CasterError::new(caster_contracts::ErrorCode::Internal, e.to_string()),
            );
        }
    });
}

/// The window's position and size in logical pixels, and whether it is maximised.
fn current_geometry<R: Runtime>(w: &WebviewWindow<R>) -> Geometry {
    let mut g = Geometry::default();
    let scale = w.scale_factor().unwrap_or(1.0);
    g.maximized = w.is_maximized().unwrap_or(false);
    if !g.maximized {
        if let Ok(p) = w.outer_position() {
            let p = p.to_logical::<f64>(scale);
            g.x = Some(p.x);
            g.y = Some(p.y);
        }
        if let Ok(s) = w.inner_size() {
            let s = s.to_logical::<f64>(scale);
            g.width = Some(s.width);
            g.height = Some(s.height);
        }
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_devtools_flag_follows_the_setting() {
        assert!(!native_devtools(false));
        assert!(native_devtools(true));
    }

    #[test]
    fn navigation_stays_on_the_app_origin() {
        let ok = |s: &str| is_app_url(&s.parse::<Url>().unwrap());
        assert!(ok("http://tauri.localhost/index.html"));
        assert!(ok("tauri://localhost/#/projects"));
        for bad in [
            "https://example.com/",
            "http://tauri.localhost.example.com/",
            "file:///C:/Windows/notepad.exe",
            "javascript:alert(1)",
            "http://127.0.0.1:8080/",
        ] {
            assert!(!ok(bad), "{bad}");
        }
        assert_eq!(ok("http://127.0.0.1:5173/"), !cfg!(feature = "custom-protocol"));
    }

    #[test]
    fn open_main_cancels_pending_close_before_delayed_destroy() {
        CLOSING.store(true, Ordering::SeqCst);
        cancel_pending_close();
        assert!(!close_pending());
    }
}
