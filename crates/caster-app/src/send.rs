//! The only code that hands text to a session (docs/design/app.md §3.9, §4.3): the default delivery, the hand-off.
//!
//! After the owner's click in the native confirm, [`handoff`] sanitises the text (`caster_claude::attach::sanitize`,
//! line breaks kept), puts it on the clipboard from Rust (tauri-plugin-clipboard-manager, no webview permission)
//! and opens the session with `caster_claude::attach::open_terminal`: a new, visible console running
//! `claude attach <short>`, where the owner pastes the text and presses Enter. The app writes no keystroke, no paste
//! and no Enter into any process. [`tell`] is the hand-off of an act's `[app]` nudge (§3.10); it refuses a nudge
//! that the session's UserPromptSubmit hook would record as an owner act a second time.
//!
//! No timer, file change, event or notification calls this module: only the act commands and session sends, after
//! the confirm, plus the owner's explicit `diagnostics_copy` command. The clipboard and `open_terminal` are confined
//! here (and to the open-terminal command) by `xtask capabilities`.

use crate::ipc::types::SendResult;
use crate::projects::lock;
use caster_contracts::config::OwnerSection;
use caster_contracts::locale::Locale;
use caster_contracts::{CasterError, ErrorCode};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::Mutex;
use tauri::Runtime;
use tauri::plugin::TauriPlugin;
use tauri_plugin_clipboard_manager::ClipboardExt;

/// The session a text goes to: the orchestrator the confirm named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The session's short ID, which `claude attach` takes.
    pub short: String,
    pub name: String,
    /// The session's working directory, where its terminal opens.
    pub cwd: PathBuf,
}

/// How a hand-off reaches the owner's desktop. [`NativeDeliver`] uses the clipboard plugin and a console window; the
/// tests record.
pub trait Deliver: Send + Sync {
    /// Puts `text` on the clipboard.
    fn copy(&self, text: &str) -> Result<(), CasterError>;
    /// Opens session `short` in a visible terminal: `Ok(true)` when one opened, `Ok(false)` when a console the app
    /// opened for that session is still open (the owner pastes there; no second one opens).
    fn open(&self, cli: &str, short: &str, cwd: &Path) -> Result<bool, CasterError>;
}

/// The clipboard plugin, for the app's builder; used from Rust only (no permission is granted to the webview).
pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    tauri_plugin_clipboard_manager::init()
}

/// The desktop's clipboard and console windows. It keeps the consoles it opened, by session, so a second hand-off
/// to a session whose console is still open does not open another.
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

/// A recording hand-off for tests: what was copied, and the argv each terminal would have run. Nothing is spawned.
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

/// What the owner reads once the text is copied and the window opened (§3.9 step 4).
pub const PASTE_NOTE: &str = "Copied. Paste it in the session window (Ctrl+V or right click) and press Enter.";

/// The hand-off of `text` to `target`, after the confirm: sanitised with line breaks kept, copied, then the session
/// opened in a terminal. A step that fails is reported in the result's note; the owner can still paste by hand.
pub fn handoff(deliver: &dyn Deliver, cli: &str, target: &Target, text: &str) -> SendResult {
    let clean = caster_claude::attach::sanitize(text, true);
    let mut r = SendResult::to(&target.short, clean.chars().count());
    if let Err(e) = deliver.copy(&clean) {
        r.note = format!("Nothing was handed over: {}.", e.message);
        return r;
    }
    r.copied = true;
    r.note = match deliver.open(cli, &target.short, &target.cwd) {
        Ok(true) => {
            r.terminal_opened = true;
            PASTE_NOTE.to_string()
        }
        Ok(false) => "Copied. The session's window is already open: paste it there (Ctrl+V or right click) and \
                      press Enter."
            .to_string(),
        Err(e) => format!(
            "Copied, but the session's terminal did not open ({}). Run `claude attach {}` in a terminal and paste \
             it there.",
            e.message, target.short
        ),
    };
    r
}

/// The hand-off of an act's nudge (§3.10). A nudge the UserPromptSubmit hook would match as an owner act
/// (`caster_core::owner::match_owner_act` with the project's locale and `[owner]` words) is not handed over: it would
/// record the act a second time, with `user_prompt` provenance.
pub fn tell(
    deliver: &dyn Deliver,
    cli: &str,
    target: &Target,
    nudge: &str,
    loc: &Locale,
    owner: &OwnerSection,
) -> SendResult {
    if caster_core::owner::match_owner_act(nudge, loc, owner).is_some() {
        let mut r = SendResult::to(&target.short, nudge.chars().count());
        r.note = "Nothing was handed over: the session would read this line as an owner act.".to_string();
        return r;
    }
    handoff(deliver, cli, target, nudge)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Failing;

    impl Deliver for Failing {
        fn copy(&self, _: &str) -> Result<(), CasterError> {
            Ok(())
        }
        fn open(&self, _: &str, _: &str, _: &Path) -> Result<bool, CasterError> {
            Err(CasterError::new(ErrorCode::ProviderUnavailable, "no console"))
        }
    }

    fn target() -> Target {
        Target {
            short: "a3f9c2".into(),
            name: "main".into(),
            cwd: std::env::temp_dir(),
        }
    }

    #[test]
    fn handoff_copies_sanitised_text_then_opens_the_session() {
        let d = RecordingDeliver::default();
        let r = handoff(&d, "", &target(), "one\r\ntwo\x1b[2J\r");
        assert_eq!(
            d.copies(),
            ["one\ntwo[2J"],
            "no ESC, no carriage return; the line break stays"
        );
        assert_eq!(d.opened(), [vec!["claude", "attach", "a3f9c2"]]);
        assert!(r.copied && r.terminal_opened && !r.entered, "{r:?}");
        assert_eq!(
            (r.session.as_str(), r.chars, r.note.as_str()),
            ("a3f9c2", 10, PASTE_NOTE)
        );

        let r = handoff(&Failing, "", &target(), "x");
        assert!(r.copied && !r.terminal_opened, "{r:?}");
        assert!(r.note.contains("claude attach a3f9c2"), "{}", r.note);
    }

    #[test]
    fn tell_never_hands_over_an_owner_act() {
        let d = RecordingDeliver::default();
        let loc = caster_core::locale::preset("en");
        let r = tell(&d, "", &target(), "go", &loc, &OwnerSection::default());
        assert!(!r.copied && d.copies().is_empty() && d.opened().is_empty(), "{r:?}");
        let r = tell(&d, "", &target(), "[app] go recorded", &loc, &OwnerSection::default());
        assert!(r.copied && r.terminal_opened);
        assert_eq!(d.copies(), ["[app] go recorded"]);
    }
}
