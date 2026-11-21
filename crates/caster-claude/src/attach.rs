//! Handing text to a session the owner sends himself (app.md §3.9, §4.3): the text made safe to paste, and a
//! visible console running `claude attach <short>` where the owner pastes it and presses Enter.
//!
//! Nothing here writes into a session: no PTY, no keystroke, no Enter (R-SEND-01). [`sanitize`] and
//! [`paste_bytes`] keep the legacy terminal UI's paste rules; [`open_terminal`] opens a new console window, and the argv it
//! runs comes from the pure [`open_terminal_argv`], so tests check it without spawning anything.

use caster_contracts::{CasterError, ErrorCode};
use std::path::Path;
use std::process::Child;

/// The Windows process creation flag that gives the child a new console window of its own.
pub const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

/// The text with every control character out but tab, and line feed when `keep_newlines`: no ESC, no carriage
/// return, no DEL, no C1 control, so nothing in it can end a paste early or press Enter. The bidirectional
/// embeddings, overrides and isolates go too ([`is_bidi`]), so the console shows the text in the order it is sent;
/// every other character stays.
///
/// Without `keep_newlines` the lines are joined with a space and blank lines dropped (the legacy terminal UI's paste). With
/// it, `\r\n` and a lone `\r` become `\n`, and the blank lines at the start and the end are dropped.
pub fn sanitize(text: &str, keep_newlines: bool) -> String {
    let clean = |l: &str| {
        l.chars()
            .filter(|c| *c == '\t' || !(c.is_control() || is_bidi(*c)))
            .collect::<String>()
    };
    if !keep_newlines {
        return text
            .split(['\r', '\n'])
            .map(clean)
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ");
    }
    let lines: Vec<String> = text.replace("\r\n", "\n").split(['\r', '\n']).map(clean).collect();
    let blank = |l: &String| l.trim().is_empty();
    let first = lines.iter().position(|l| !blank(l));
    let last = lines.iter().rposition(|l| !blank(l));
    match (first, last) {
        (Some(a), Some(b)) => lines[a..=b].join("\n"),
        _ => String::new(),
    }
}

/// A bidirectional embedding, override or isolate (U+202A to U+202E, U+2066 to U+2069): it reorders how the text
/// after it is shown.
pub fn is_bidi(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// What a paste sends: [`sanitize`]d text, wrapped in `ESC[200~ … ESC[201~` when `bracketed` (the only ESC it
/// carries).
pub fn paste_bytes(text: &str, bracketed: bool, keep_newlines: bool) -> String {
    let clean = sanitize(text, keep_newlines);
    if bracketed {
        format!("\x1b[200~{clean}\x1b[201~")
    } else {
        clean
    }
}

/// The argv that opens a session: `[<cli>, "attach", <job_short>]`, `claude` when `cli` is empty. A short ID
/// that is not letters, digits, `-` and `_`, or that starts with `-`, is refused (`USAGE`), so it can never be
/// read as a flag or a second word.
pub fn open_terminal_argv(cli: &str, job_short: &str) -> Result<Vec<String>, CasterError> {
    let short = job_short.trim();
    if !crate::safe_id(short) || short.starts_with('-') {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "open terminal: the session's short ID is not a valid ID",
        ));
    }
    let cli = if cli.trim().is_empty() { "claude" } else { cli.trim() };
    Ok(vec![cli.to_string(), "attach".to_string(), short.to_string()])
}

/// Whether a child started with std's inherited stdio would get this process's standard handles rather than its
/// new console's. std hands the child the parent's handles whenever one of the three is set (neither null nor
/// `INVALID_HANDLE_VALUE`); `claude attach` then reads and writes those (a pipe, a file, another console) and its
/// window stays blank. Only when none is set does Windows give the child its new console's handles. `handles`
/// are the raw values of stdin, stdout and stderr.
pub fn passes_own_handles(handles: [isize; 3]) -> bool {
    handles.iter().any(|h| *h != 0 && *h != -1)
}

/// The raw values of this process's stdin, stdout and stderr.
#[cfg(windows)]
fn own_handles() -> [isize; 3] {
    use std::os::windows::io::AsRawHandle;
    [
        std::io::stdin().as_raw_handle() as isize,
        std::io::stdout().as_raw_handle() as isize,
        std::io::stderr().as_raw_handle() as isize,
    ]
}

#[cfg(not(windows))]
fn own_handles() -> [isize; 3] {
    [0; 3]
}

/// Opens a new, visible console window running `claude attach <job_short>` in `cwd` (`CREATE_NEW_CONSOLE`), and
/// returns the child so the caller can tell whether that window is still open. On Windows a bare `cli` that is
/// not found is retried as `<cli>.cmd`, as every other spawn of the CLI is. Windows only: elsewhere it is
/// refused with `PROVIDER_UNAVAILABLE`.
///
/// The child gets the new console only from a process without standard handles (the desktop app started on its
/// own). A process that has any (started from a terminal, or with pipes as `caster app` starts the app) is
/// refused with `PROVIDER_UNAVAILABLE`, naming the command to run by hand, because the child would use those
/// handles and the new window would stay blank ([`passes_own_handles`]). Only an owner's click calls this
/// (app.md §4.3); no test spawns it.
pub fn open_terminal(cli: &str, job_short: &str, cwd: &Path) -> Result<Child, CasterError> {
    let argv = open_terminal_argv(cli, job_short)?;
    if !cwd.is_dir() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            "open terminal: the session's working directory does not exist",
        ));
    }
    if passes_own_handles(own_handles()) {
        return Err(CasterError::new(
            ErrorCode::ProviderUnavailable,
            format!(
                "open terminal: this process has standard handles of its own, which the new console would use \
                 instead of its window; run `{}` in a terminal",
                argv.join(" ")
            ),
        ));
    }
    crate::cli::spawn_console(&argv, cwd, CREATE_NEW_CONSOLE)
}

/// Validates the fixed argv of a general-purpose app console. The program is never a shell, and a Claude program
/// is refused so `open_terminal` remains the only console helper that can attach to Claude.
pub fn check_console_argv(argv: &[String]) -> Result<(), CasterError> {
    let Some(program) = argv.first() else {
        return Err(CasterError::new(ErrorCode::Usage, "open console: nothing to start"));
    };
    // The file name after either separator, without every extension (`claude.exe`, `claude.cmd`,
    // `claude.exe.cmd`) and without the trailing dots and spaces Windows ignores.
    let file = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(program)
        .to_ascii_lowercase();
    let name = file
        .trim_end_matches(['.', ' '])
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end();
    if name == "claude" {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "open console: a claude program is refused; use open_terminal for an owner-requested attach",
        ));
    }
    Ok(())
}

/// Opens `argv` directly in a new visible console in `cwd`, without a shell and without writing to its stdin.
pub fn open_console(argv: &[String], cwd: &Path) -> Result<Child, CasterError> {
    check_console_argv(argv)?;
    if !cwd.is_dir() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            "open console: the working directory does not exist",
        ));
    }
    if passes_own_handles(own_handles()) {
        return Err(CasterError::new(
            ErrorCode::ProviderUnavailable,
            format!(
                "open console: this process has standard handles of its own; run `{}` in a terminal",
                argv.join(" ")
            ),
        ));
    }
    crate::cli::spawn_console(argv, cwd, CREATE_NEW_CONSOLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_console_refuses_claude() {
        for program in [
            "claude",
            "claude.exe",
            "CLAUDE.CMD",
            r"C:\tools\claude.exe",
            "C:/tools/Claude",
            "claude.exe.cmd",
            "claude. ",
        ] {
            let argv = vec![program.to_string(), "up".to_string()];
            let e = open_console(&argv, Path::new(".")).unwrap_err();
            assert_eq!(e.code, ErrorCode::Usage, "{program}");
        }
        assert!(check_console_argv(&["caster".into(), "up".into()]).is_ok());
        assert!(check_console_argv(&[r"C:\claude\caster.exe".into(), "up".into()]).is_ok());
        assert!(check_console_argv(&["claude-tools.exe".into()]).is_ok());
        assert_eq!(check_console_argv(&[]).unwrap_err().code, ErrorCode::Usage);
    }
}
