//! The owner's confirm (docs/design/app.md §2.8, §4.3): every write the owner starts waits for a click in a native
//! dialog that Rust opens, parented to the window. The webview cannot open, answer or skip it.
//!
//! [`NativeConfirm`] shows a tauri-plugin-dialog message dialog with `blocking_show_with_result()` on the blocking
//! pool and maps the pressed button with [`choice_from`]. `blocking_show()` is never used: it returns a `bool` and
//! cannot tell "act and tell" from "act only". [`FakeConfirm`] answers a scripted choice in tests. Closing the dialog
//! cancels, and only one dialog is open at a time ([`ConfirmSlot`]).

use crate::projects::lock;
use crate::window::MAIN;
use caster_contracts::{CasterError, ErrorCode};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Manager, Runtime};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult};

/// What the owner chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Record the act and hand its nudge to the orchestrator.
    ActAndTell,
    /// Record the act only.
    ActOnly,
    /// Hand a message to a session (D5b).
    Send,
    /// Add a queue note.
    Add,
    /// Run an adoption step.
    Run,
    /// Cancel, a closed dialog, or a button the app does not know: nothing is written.
    Cancel,
}

/// A dialog's buttons, each label with the choice it gives; the last is always Cancel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Buttons {
    /// Two choices and Cancel: an act that can be told (`YesNoCancelCustom`).
    Three {
        first: (String, Choice),
        second: (String, Choice),
        cancel: String,
    },
    /// One choice and Cancel: an act no session can be told of, a send, a queue note (`OkCancelCustom`).
    Two { ok: (String, Choice), cancel: String },
}

/// The label of the Cancel button.
pub const CANCEL: &str = "Cancel";

/// One dialog: its title, the text that says what will be written and sent, and its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmRequest {
    pub title: String,
    pub message: String,
    pub buttons: Buttons,
}

impl ConfirmRequest {
    /// An owner act: "<verb> and tell", "<verb> only", Cancel when a session can be told; else "<verb>", Cancel.
    pub fn act(title: impl Into<String>, message: impl Into<String>, verb: &str, tell: bool) -> Self {
        let buttons = if tell {
            Buttons::Three {
                first: (format!("{verb} and tell"), Choice::ActAndTell),
                second: (format!("{verb} only"), Choice::ActOnly),
                cancel: CANCEL.into(),
            }
        } else {
            Buttons::Two {
                ok: (verb.to_string(), Choice::ActOnly),
                cancel: CANCEL.into(),
            }
        };
        Self {
            title: title.into(),
            message: message.into(),
            buttons,
        }
    }

    /// A queue note: Add, Cancel.
    pub fn note(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            buttons: Buttons::Two {
                ok: ("Add".into(), Choice::Add),
                cancel: CANCEL.into(),
            },
        }
    }

    /// A session message: Copy and open session, Cancel.
    pub fn session(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            buttons: Buttons::Two {
                ok: ("Copy and open session".into(), Choice::Send),
                cancel: CANCEL.into(),
            },
        }
    }

    /// An adoption step: its verb and Cancel.
    pub fn run(title: impl Into<String>, message: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            buttons: Buttons::Two {
                ok: (label.into(), Choice::Run),
                cancel: CANCEL.into(),
            },
        }
    }

    /// The plugin's buttons for this dialog.
    pub fn dialog_buttons(&self) -> MessageDialogButtons {
        match &self.buttons {
            Buttons::Three { first, second, cancel } => {
                MessageDialogButtons::YesNoCancelCustom(first.0.clone(), second.0.clone(), cancel.clone())
            }
            Buttons::Two { ok, cancel } => MessageDialogButtons::OkCancelCustom(ok.0.clone(), cancel.clone()),
        }
    }

    /// The choices this dialog can give besides Cancel.
    pub fn choices(&self) -> Vec<Choice> {
        match &self.buttons {
            Buttons::Three { first, second, .. } => vec![first.1, second.1],
            Buttons::Two { ok, .. } => vec![ok.1],
        }
    }
}

/// The choice a dialog result stands for. `Yes` or `Custom(<first label>)` is the first button, `No` or
/// `Custom(<second label>)` the second, `Ok` or `Custom(<ok label>)` the confirm of a two-button dialog; everything
/// else is Cancel: `Cancel`, `Custom(<cancel label>)`, a closed dialog, a label the dialog does not have, and a
/// standard result the dialog's kind does not give (`Ok` from three buttons, `Yes` or `No` from two). Which form
/// Windows returns for custom labels is fact VA5; both are accepted. Every variant is matched without a wildcard, so
/// a new one in the plugin fails to compile here.
pub fn choice_from(req: &ConfirmRequest, result: &MessageDialogResult) -> Choice {
    let label = |l: &str, (want, c): &(String, Choice)| if l == want { Some(*c) } else { None };
    match (&req.buttons, result) {
        (Buttons::Three { first, .. }, MessageDialogResult::Yes) => first.1,
        (Buttons::Three { second, .. }, MessageDialogResult::No) => second.1,
        (Buttons::Three { .. }, MessageDialogResult::Ok) => Choice::Cancel,
        (Buttons::Three { first, second, .. }, MessageDialogResult::Custom(l)) => {
            label(l, first).or_else(|| label(l, second)).unwrap_or(Choice::Cancel)
        }
        (Buttons::Two { ok, .. }, MessageDialogResult::Ok) => ok.1,
        (Buttons::Two { .. }, MessageDialogResult::Yes | MessageDialogResult::No) => Choice::Cancel,
        (Buttons::Two { ok, .. }, MessageDialogResult::Custom(l)) => label(l, ok).unwrap_or(Choice::Cancel),
        (_, MessageDialogResult::Cancel) => Choice::Cancel,
    }
}

/// Asks the owner.
pub trait Confirm: Send + Sync {
    /// Shows `req` and returns the owner's choice; blocks until the dialog closes.
    fn ask(&self, req: &ConfirmRequest) -> Choice;

    /// Opens the native folder picker, in `start` when given. The picked path is returned only to Rust.
    fn choose_folder(&self, start: Option<&std::path::Path>) -> Option<std::path::PathBuf>;
}

/// The native dialog, parented to the main window when it exists.
pub struct NativeConfirm<R: Runtime> {
    app: tauri::AppHandle<R>,
}

impl<R: Runtime> NativeConfirm<R> {
    pub fn new(app: tauri::AppHandle<R>) -> Self {
        Self { app }
    }
}

impl<R: Runtime> Confirm for NativeConfirm<R> {
    fn ask(&self, req: &ConfirmRequest) -> Choice {
        let mut dialog = self
            .app
            .dialog()
            .message(req.message.clone())
            .title(req.title.clone())
            .kind(MessageDialogKind::Info)
            .buttons(req.dialog_buttons());
        if let Some(w) = self.app.get_webview_window(MAIN) {
            dialog = dialog.parent(&w);
        }
        // On the blocking pool (every command body runs there): the plugin documents both blocking calls as not for
        // the main thread.
        choice_from(req, &dialog.blocking_show_with_result())
    }

    fn choose_folder(&self, start: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        let mut dialog = self.app.dialog().file();
        if let Some(w) = self.app.get_webview_window(MAIN) {
            dialog = dialog.set_parent(&w);
        }
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        match dialog.blocking_pick_folder() {
            Some(tauri_plugin_dialog::FilePath::Path(path)) => Some(path),
            _ => None,
        }
    }
}

/// A scripted confirm for tests: answers `choice` and keeps every request it was shown.
pub struct FakeConfirm {
    choice: Choice,
    shown: Mutex<Vec<ConfirmRequest>>,
    folder: Mutex<Option<std::path::PathBuf>>,
    picks: Mutex<usize>,
    started_in: Mutex<Option<std::path::PathBuf>>,
}

impl FakeConfirm {
    pub fn new(choice: Choice) -> Self {
        Self {
            choice,
            shown: Mutex::new(Vec::new()),
            folder: Mutex::new(None),
            picks: Mutex::new(0),
            started_in: Mutex::new(None),
        }
    }

    /// Scripts the folder the native picker would return.
    pub fn with_folder(choice: Choice, folder: std::path::PathBuf) -> Self {
        let f = Self::new(choice);
        *lock(&f.folder) = Some(folder);
        f
    }

    /// Every request shown so far.
    pub fn shown(&self) -> Vec<ConfirmRequest> {
        lock(&self.shown).clone()
    }

    pub fn pick_count(&self) -> usize {
        *lock(&self.picks)
    }

    /// Where the last pick started.
    pub fn started_in(&self) -> Option<std::path::PathBuf> {
        lock(&self.started_in).clone()
    }
}

impl Confirm for FakeConfirm {
    fn ask(&self, req: &ConfirmRequest) -> Choice {
        lock(&self.shown).push(req.clone());
        // A scripted choice the dialog does not offer is what the owner cannot press: Cancel.
        if self.choice == Choice::Cancel || req.choices().contains(&self.choice) {
            self.choice
        } else {
            Choice::Cancel
        }
    }

    fn choose_folder(&self, start: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        *lock(&self.picks) += 1;
        *lock(&self.started_in) = start.map(std::path::Path::to_path_buf);
        lock(&self.folder).clone()
    }
}

/// At most one dialog at a time (§2.8): a second request while one is open is refused.
#[derive(Debug, Default)]
pub struct ConfirmSlot(AtomicBool);

/// Held while a dialog is open; dropping it frees the slot.
pub struct ConfirmGuard<'a>(&'a AtomicBool);

impl Drop for ConfirmGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl ConfirmSlot {
    /// Takes the slot, or refuses with "another confirmation is open".
    pub fn take(&self) -> Result<ConfirmGuard<'_>, CasterError> {
        if self
            .0
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(CasterError::new(ErrorCode::LockTimeout, "another confirmation is open"));
        }
        Ok(ConfirmGuard(&self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_maps_every_dialog_result() {
        let act = ConfirmRequest::act("t", "m", "Answer", true);
        assert_eq!(
            act.dialog_buttons().clone_labels(),
            ["Answer and tell", "Answer only", "Cancel"]
        );
        let r = |x: MessageDialogResult| choice_from(&act, &x);
        assert_eq!(r(MessageDialogResult::Yes), Choice::ActAndTell);
        assert_eq!(
            r(MessageDialogResult::Custom("Answer and tell".into())),
            Choice::ActAndTell
        );
        assert_eq!(r(MessageDialogResult::No), Choice::ActOnly);
        assert_eq!(r(MessageDialogResult::Custom("Answer only".into())), Choice::ActOnly);
        assert_eq!(r(MessageDialogResult::Cancel), Choice::Cancel);
        assert_eq!(r(MessageDialogResult::Custom("Cancel".into())), Choice::Cancel);
        assert_eq!(
            r(MessageDialogResult::Ok),
            Choice::Cancel,
            "no Ok button on an act dialog"
        );
        assert_eq!(
            r(MessageDialogResult::Custom("Sign off and tell".into())),
            Choice::Cancel,
            "a foreign label"
        );
        assert_eq!(r(MessageDialogResult::Custom(String::new())), Choice::Cancel);
        assert_eq!(r(MessageDialogResult::default()), Choice::Cancel, "a closed dialog");

        let only = ConfirmRequest::act("t", "m", "Hold", false);
        assert_eq!(only.dialog_buttons().clone_labels(), ["Hold", "Cancel"]);
        let r = |x: MessageDialogResult| choice_from(&only, &x);
        assert_eq!(r(MessageDialogResult::Ok), Choice::ActOnly);
        assert_eq!(r(MessageDialogResult::Custom("Hold".into())), Choice::ActOnly);
        assert_eq!(r(MessageDialogResult::Yes), Choice::Cancel);
        assert_eq!(r(MessageDialogResult::No), Choice::Cancel);
        assert_eq!(r(MessageDialogResult::Cancel), Choice::Cancel);
        assert_eq!(r(MessageDialogResult::Custom("Hold and tell".into())), Choice::Cancel);

        let note = ConfirmRequest::note("t", "m");
        assert_eq!(note.dialog_buttons().clone_labels(), ["Add", "Cancel"]);
        assert_eq!(choice_from(&note, &MessageDialogResult::Ok), Choice::Add);
        assert_eq!(
            choice_from(&note, &MessageDialogResult::Custom("Add".into())),
            Choice::Add
        );
        assert_eq!(
            choice_from(&note, &MessageDialogResult::Custom("Cancel".into())),
            Choice::Cancel
        );
        assert_eq!(choice_from(&note, &MessageDialogResult::Yes), Choice::Cancel);
    }

    #[test]
    fn one_confirmation_at_a_time() {
        let slot = ConfirmSlot::default();
        let held = slot.take().expect("the first takes the slot");
        let e = slot.take().err().expect("a second is refused");
        assert_eq!(e.message, "another confirmation is open");
        drop(held);
        assert!(slot.take().is_ok(), "free again once the dialog closed");
    }

    #[test]
    fn fake_confirm_cannot_press_a_missing_button() {
        let f = FakeConfirm::new(Choice::ActAndTell);
        assert_eq!(f.ask(&ConfirmRequest::act("t", "m", "Go", true)), Choice::ActAndTell);
        assert_eq!(f.ask(&ConfirmRequest::act("t", "m", "Go", false)), Choice::Cancel);
        assert_eq!(f.shown().len(), 2);
    }

    trait Labels {
        fn clone_labels(&self) -> Vec<String>;
    }

    impl Labels for MessageDialogButtons {
        fn clone_labels(&self) -> Vec<String> {
            match self {
                MessageDialogButtons::YesNoCancelCustom(a, b, c) => vec![a.clone(), b.clone(), c.clone()],
                MessageDialogButtons::OkCancelCustom(a, b) => vec![a.clone(), b.clone()],
                other => panic!("an app dialog uses custom labels: {other:?}"),
            }
        }
    }
}
