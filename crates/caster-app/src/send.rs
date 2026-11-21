//! The only code that may open a session's terminal (docs/design/app.md §3.9). Since E5a no command calls
//! [`Deliver::open`]: the orchestrator session and its "Open in terminal" left the app (docs/design/engine.md §11),
//! and Agents defers a step's terminal (engine.md §9). [`Deliver::open`] runs `caster_claude::attach::open_terminal`:
//! a new, visible console running `claude attach <short>`. The app hands no text to any session and writes no keystroke, no paste
//! and no Enter into any process. An owner act only records (docs/design/engine.md §7); the engine resumes the step
//! that waits on an answer, and the orchestrator reads `owner state`. The only clipboard copy is the redacted report
//! requested by `diagnostics_copy` (docs/design/ui.md §5).
//!
//! No timer, file change, event or notification calls this module: only the `diagnostics_copy` command. The clipboard and `open_terminal` are confined here (and to the open-terminal command) by
//! `xtask capabilities`.

use crate::projects::lock;
use caster_contracts::{CasterError, ErrorCode};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::Mutex;
use tauri::Runtime;
use tauri::plugin::TauriPlugin;
use tauri_plugin_clipboard_manager::ClipboardExt;

/// The session a terminal opens: the project's live orchestrator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The session's short ID, which `claude attach` takes.
    pub short: String,
    pub name: String,
    /// The session's working directory, where its terminal opens.
    pub cwd: PathBuf,
}

/// How diagnostics and a session's terminal reach the owner's desktop. [`NativeDeliver`] uses the clipboard plugin
/// and a console window; the tests record.
pub trait Deliver: Send + Sync {
    /// Puts the redacted diagnostics report on the clipboard.
    fn copy(&self, text: &str) -> Result<(), CasterError>;
    /// Opens session `short` in a visible terminal: `Ok(true)` when one opened, `Ok(false)` when a console the app
    /// opened for that session is still open (no second one opens).
    fn open(&self, cli: &str, short: &str, cwd: &Path) -> Result<bool, CasterError>;
}

/// The clipboard plugin, for the app's builder; used from Rust only (no permission is granted to the webview).
pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    tauri_plugin_clipboard_manager::init()
}

/// The desktop's clipboard and console windows. It keeps the consoles it opened, by session, so a second click for a
/// session whose console is still open does not open another.
pub struct NativeDeliver<R: Runtime> {
    app: tauri::AppHandle<R>,
    consoles: Mutex<HashMap<String, Child>>,
}

impl<R: Runtime> NativeDeliver<R> {
    pub fn new(app: tauri::AppHandle<R>) -> Self {
        Self {
            app,
            consoles: Mutex::new(HashMap::new()),
        }
    }
}

impl<R: Runtime> Deliver for NativeDeliver<R> {
    fn copy(&self, text: &str) -> Result<(), CasterError> {
        self.app
            .clipboard()
            .write_text(text)
            .map_err(|_| CasterError::new(ErrorCode::Io, "the text could not be copied"))
    }

    fn open(&self, cli: &str, short: &str, cwd: &Path) -> Result<bool, CasterError> {
        let mut consoles = lock(&self.consoles);
        if let Some(child) = consoles.get_mut(short)
            && matches!(child.try_wait(), Ok(None))
        {
            return Ok(false);
        }
        let child = caster_claude::attach::open_terminal(cli, short, cwd)?;
        consoles.insert(short.to_string(), child);
        Ok(true)
    }
}

/// A recording delivery for tests: what was copied, and the argv each terminal would have run. Nothing is spawned.
#[derive(Default)]
pub struct RecordingDeliver {
    copies: Mutex<Vec<String>>,
    opened: Mutex<Vec<Vec<String>>>,
}

impl RecordingDeliver {
    pub fn copies(&self) -> Vec<String> {
        lock(&self.copies).clone()
    }

    pub fn opened(&self) -> Vec<Vec<String>> {
        lock(&self.opened).clone()
    }
}

impl Deliver for RecordingDeliver {
    fn copy(&self, text: &str) -> Result<(), CasterError> {
        lock(&self.copies).push(text.to_string());
        Ok(())
    }

    fn open(&self, cli: &str, short: &str, _cwd: &Path) -> Result<bool, CasterError> {
        lock(&self.opened).push(caster_claude::attach::open_terminal_argv(cli, short)?);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_deliver_keeps_the_argv_and_spawns_nothing() {
        let d = RecordingDeliver::default();
        assert!(d.open("", "a3f9c2", &std::env::temp_dir()).unwrap());
        assert_eq!(d.opened(), [vec!["claude", "attach", "a3f9c2"]]);
    }
}
