//! The Windows console's colour support: a console shows `ESC` sequences as colour only with its virtual
//! terminal processing on, which Windows Terminal and PowerShell turn on and an older console host may not.

use caster_op::EnvFacts;

/// Turns on virtual terminal processing for the console on stdout. True when it is on, and on any other system
/// or when stdout is no Windows console (a pipe, a file, a pseudo-terminal), where there is nothing to turn on.
pub(crate) fn enable_vt() -> bool {
    #[cfg(windows)]
    {
        use std::io::IsTerminal;
        if !std::io::stdout().is_terminal() {
            return true;
        }
        anstyle_query::windows::enable_virtual_terminal_processing().is_ok()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// The text must stay plain: the console refused virtual terminal processing, and no `TERM` says a terminal
/// emulator (`mintty`, an SSH client) draws the output instead of the console host.
pub(crate) fn colour_refused(vt_on: bool, env: &EnvFacts) -> bool {
    !vt_on && env.get("TERM").is_none_or(|t| t.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env(term: Option<&str>) -> EnvFacts {
        let vars: BTreeMap<String, String> = term.map(|t| ("TERM".to_string(), t.to_string())).into_iter().collect();
        EnvFacts::from_vars(vars, true, true)
    }

    #[test]
    fn a_console_without_vt_processing_gets_no_colour() {
        assert!(!colour_refused(true, &env(None)), "VT processing on");
        assert!(colour_refused(false, &env(None)), "an old console host");
        assert!(colour_refused(false, &env(Some(""))), "an empty TERM says nothing");
        assert!(
            !colour_refused(false, &env(Some("xterm-256color"))),
            "a terminal emulator draws the escapes itself"
        );
    }
}
