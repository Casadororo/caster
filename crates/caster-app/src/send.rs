//! The only code that opens a session's terminal (docs/design/app.md §3.9): the Session header's "Open in terminal".
//!
//! After the owner's explicit click, [`Deliver::open`] runs `caster_claude::attach::open_terminal`: a new, visible
//! console running `claude attach <short>`. The app hands no text to any session: it copies nothing and writes no
//! keystroke, no paste and no Enter into any process. An owner act only records (docs/design/engine.md §7); the
//! engine resumes the step that waits on an answer, and the orchestrator reads `owner state`.
//!
//! No timer, file change, event or notification calls this module: only the open-terminal command. `open_terminal`
//! is confined here (and to that command) by `xtask capabilities`.

use crate::projects::lock;
use caster_contracts::CasterError;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::Mutex;

/// The session a terminal opens: the project's live orchestrator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The session's short ID, which `claude attach` takes.
    pub short: String,
    pub name: String,
    /// The session's working directory, where its terminal opens.
    pub cwd: PathBuf,
}

/// How a session's terminal reaches the owner's desktop. [`NativeDeliver`] opens a console window; the tests record.
pub trait Deliver: Send + Sync {
    /// Opens session `short` in a visible terminal: `Ok(true)` when one opened, `Ok(false)` when a console the app
    /// opened for that session is still open (no second one opens).
    fn open(&self, cli: &str, short: &str, cwd: &Path) -> Result<bool, CasterError>;
}

/// The desktop's console windows. It keeps the consoles it opened, by session, so a second click for a session whose
/// console is still open does not open another.
#[derive(Default)]
pub struct NativeDeliver {
    consoles: Mutex<HashMap<String, Child>>,
}

impl Deliver for NativeDeliver {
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

/// A recording terminal for tests: the argv each terminal would have run. Nothing is spawned.
#[derive(Default)]
pub struct RecordingDeliver {
    opened: Mutex<Vec<Vec<String>>>,
}

impl RecordingDeliver {
    pub fn opened(&self) -> Vec<Vec<String>> {
        lock(&self.opened).clone()
    }
}

impl Deliver for RecordingDeliver {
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
