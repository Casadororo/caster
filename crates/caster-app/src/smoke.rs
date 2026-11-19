//! The `--smoke` self-test (docs/design/app.md §6.4).
//!
//! `caster-app --smoke <report.json> --data-dir <dir>` opens the window as usual, without the single-instance plugin
//! (a running copy of the owner's app cannot swallow the run). Once the page has loaded, Rust emits `smoke:run`
//! every second until the page answers: the page visits every screen, waits for its data, counts its landmarks,
//! collects its errors and the CSP violations it saw, and calls `smoke_report`. Rust then sets the page origin and
//! every file the app wrote, writes the report and exits: 0 when every screen showed its data with no error, else
//! 1. Without an answer within 60 s the report says so and the app exits 1. The smoke never runs an act.

use crate::ipc::types::{SmokePage, SmokeReport};
use crate::paths::{AppPaths, write_atomic};
use crate::state::AppCore;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, Runtime};

/// The longest wait for the page's report.
pub const TIMEOUT: Duration = Duration::from_secs(60);
/// How often `smoke:run` is emitted until the page answers.
const NUDGE: Duration = Duration::from_secs(1);

/// The origin of a URL: `http://tauri.localhost` for the embedded app on Windows.
pub fn origin_of(url: &tauri::Url) -> String {
    url.origin().ascii_serialization()
}

/// The written-file list of a report: every file the app wrote through its own writers, and the WebView2 profile
/// dir when the webview made one under the data dir (§3.11, VA8). Sorted, with forward slashes.
pub fn written(paths: &AppPaths, noted: &[PathBuf]) -> Vec<String> {
    let mut v: Vec<String> = noted.iter().map(|p| slashes(p)).collect();
    if paths.webview2().is_dir() {
        v.push(format!("{}/", slashes(&paths.webview2())));
    }
    v.sort();
    v.dedup();
    v
}

fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Completes what the page saw with what only Rust knows.
pub fn complete(page: SmokePage, origin: String, paths: &AppPaths, noted: &[PathBuf]) -> SmokeReport {
    SmokeReport {
        screens: page.screens,
        errors: page.errors,
        origin,
        csp_violations: page.csp_violations,
        written: written(paths, noted),
        ..SmokeReport::default()
    }
}

/// The working set of this process and all its descendants, in bytes.
pub fn tree_working_set() -> Option<u64> {
    let mut system = sysinfo::System::new_all().ok()?;
    system.refresh_all();
    let root = sysinfo::Pid::from_u32(std::process::id());
    let mut members = std::collections::BTreeSet::from([root]);
    loop {
        let before = members.len();
        for (pid, process) in system.processes() {
            if process.parent().is_some_and(|parent| members.contains(&parent)) {
                members.insert(*pid);
            }
        }
        if members.len() == before {
            break;
        }
    }
    let bytes = system
        .processes()
        .iter()
        .filter(|(pid, _)| members.contains(pid))
        .map(|(_, process)| process.memory())
        .sum();
    Some(bytes)
}

/// The report when the page never answered.
pub fn timed_out(origin: String, paths: &AppPaths, noted: &[PathBuf]) -> SmokeReport {
    let mut page = SmokePage::default();
    page.errors
        .push(format!("the page sent no smoke report within {} s", TIMEOUT.as_secs()));
    complete(page, origin, paths, noted)
}

/// Starts the smoke driver: it emits `smoke:run` until the page reports or the time is up, then writes the report
/// to `file` and exits the app with the report's verdict.
pub fn start<R: Runtime>(app: tauri::AppHandle<R>, core: Arc<AppCore>, file: PathBuf) {
    let for_thread = core.clone();
    let spawned = std::thread::Builder::new()
        .name("caster-app-smoke".into())
        .spawn(move || {
            let core = for_thread;
            let started = Instant::now();
            let origin = || {
                app.get_webview_window(crate::window::MAIN)
                    .and_then(|w| w.url().ok())
                    .map(|u| origin_of(&u))
                    .unwrap_or_default()
            };
            let mut report = loop {
                if let Some(r) = core.smoke_take() {
                    break complete(r, origin(), &core.paths, &crate::paths::written());
                }
                if started.elapsed() >= TIMEOUT {
                    break timed_out(origin(), &core.paths, &crate::paths::written());
                }
                let _ = app.emit_to(crate::window::MAIN, "smoke:run", ());
                // The page may still be loading: wait a second for its report, then nudge again.
                let until = Instant::now() + NUDGE;
                while Instant::now() < until && !core.smoke_waiting() {
                    std::thread::sleep(NUDGE / 10);
                }
            };
            if core.launch.measure_tray {
                report.memory_open = tree_working_set();
                if let Some(window) = app.get_webview_window(crate::window::MAIN) {
                    crate::window::close_main(&window, &core);
                }
                std::thread::sleep(Duration::from_secs(10));
                report.webview_destroyed = Some(app.get_webview_window(crate::window::MAIN).is_none());
                report.memory_tray = tree_working_set();
                crate::window::open_main(&app, &core);
                let reopened_at = Instant::now();
                let reopened = loop {
                    let shown = app
                        .get_webview_window(crate::window::MAIN)
                        .and_then(|w| w.is_visible().ok())
                        .unwrap_or(false);
                    if shown || reopened_at.elapsed() >= Duration::from_secs(20) {
                        break shown;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                };
                report.app_window_reopens_from_tray = Some(reopened);
                if report.webview_destroyed != Some(true) {
                    report
                        .errors
                        .push("app_window_reopens_from_tray: webview was not destroyed".into());
                }
                if !reopened {
                    report
                        .errors
                        .push("app_window_reopens_from_tray: window did not reopen".into());
                }
            }
            let mut text = serde_json::to_string_pretty(&report).unwrap_or_default();
            text.push('\n');
            let code = match write_atomic(&file, text.as_bytes()) {
                Ok(()) if report.passed() => 0,
                Ok(()) => 1,
                Err(e) => {
                    core.log_error("smoke", &e);
                    1
                }
            };
            app.exit(code);
        });
    if let Err(e) = spawned {
        core.log_error(
            "smoke",
            &caster_contracts::CasterError::new(
                caster_contracts::ErrorCode::Internal,
                format!("cannot start the smoke driver: {}", e.kind()),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::types::SmokeScreen;

    #[test]
    fn smoke_report_passes_only_with_every_screen_shown_and_no_error() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(tmp.path());
        let screen = SmokeScreen {
            name: "projects".into(),
            landmarks: 3,
            cards: 1,
            ms: 40,
            ok: true,
        };
        let mut r = SmokePage::default();
        r.screens.push(screen);
        let noted = vec![tmp.path().join("app.log")];
        let done = complete(r.clone(), "http://tauri.localhost".into(), &paths, &noted);
        assert!(done.passed());
        assert_eq!(done.origin, "http://tauri.localhost");
        assert_eq!(done.written, [slashes(&tmp.path().join("app.log"))]);

        let mut failed = done.clone();
        failed.errors.push("TypeError: x".into());
        assert!(!failed.passed());
        let mut blank = done.clone();
        blank.screens[0].landmarks = 0;
        assert!(!blank.passed());
        assert!(!SmokeReport::default().passed(), "no screen is a failure");
        let late = timed_out(String::new(), &paths, &[]);
        assert!(!late.passed() && late.errors[0].contains("within 60 s"));

        std::fs::create_dir_all(paths.webview2()).unwrap();
        assert!(written(&paths, &[]).iter().any(|w| w.ends_with("/webview2/")));
        let url: tauri::Url = "http://tauri.localhost/index.html#/projects".parse().unwrap();
        assert_eq!(origin_of(&url), "http://tauri.localhost");
        let dev: tauri::Url = "http://127.0.0.1:5173/".parse().unwrap();
        assert_eq!(origin_of(&dev), "http://127.0.0.1:5173");
    }
}
