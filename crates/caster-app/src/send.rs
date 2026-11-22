//! What the app hands to the owner's desktop (docs/design/app.md §3.9): the redacted diagnostics report on the
//! clipboard, at the owner's click on `diagnostics_copy` (docs/design/ui.md §5). Nothing else.
//!
//! The app opens no session's terminal: the orchestrator session and its "Open in terminal" left the app in E5a
//! (docs/design/engine.md §11), and Agents defers a step's terminal (engine.md §9). The app hands no text to any
//! session and writes no keystroke, no paste and no Enter into any process. An owner act only records
//! (engine.md §7); the engine resumes the step that waits on an answer.
//!
//! No timer, file change, event or notification calls this module: only the `diagnostics_copy` command. The
//! clipboard is confined here by `xtask capabilities`.

use crate::projects::lock;
use caster_contracts::{CasterError, ErrorCode};
use std::sync::Mutex;
use tauri::Runtime;
use tauri::plugin::TauriPlugin;
use tauri_plugin_clipboard_manager::ClipboardExt;

/// How the diagnostics report reaches the owner's desktop. [`NativeDeliver`] uses the clipboard plugin; the tests
/// record.
pub trait Deliver: Send + Sync {
    /// Puts the redacted diagnostics report on the clipboard.
    fn copy(&self, text: &str) -> Result<(), CasterError>;
}

/// The clipboard plugin, for the app's builder; used from Rust only (no permission is granted to the webview).
pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    tauri_plugin_clipboard_manager::init()
}

/// The desktop's clipboard.
pub struct NativeDeliver<R: Runtime> {
    app: tauri::AppHandle<R>,
}

impl<R: Runtime> NativeDeliver<R> {
    pub fn new(app: tauri::AppHandle<R>) -> Self {
        Self { app }
    }
}

impl<R: Runtime> Deliver for NativeDeliver<R> {
    fn copy(&self, text: &str) -> Result<(), CasterError> {
        self.app
            .clipboard()
            .write_text(text)
            .map_err(|_| CasterError::new(ErrorCode::Io, "the text could not be copied"))
    }
}

/// A recording delivery for tests: what was copied. Nothing reaches the clipboard.
#[derive(Default)]
pub struct RecordingDeliver {
    copies: Mutex<Vec<String>>,
}

impl RecordingDeliver {
    pub fn copies(&self) -> Vec<String> {
        lock(&self.copies).clone()
    }
}

impl Deliver for RecordingDeliver {
    fn copy(&self, text: &str) -> Result<(), CasterError> {
        lock(&self.copies).push(text.to_string());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_deliver_keeps_the_copies() {
        let d = RecordingDeliver::default();
        d.copy("report").unwrap();
        assert_eq!(d.copies(), ["report"]);
    }
}
