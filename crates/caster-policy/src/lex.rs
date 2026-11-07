//! The sh and PowerShell lexer (architecture §11): segments split on `; && || | & newline`, quotes and escapes
//! resolved, `$( )` and backticks as nested segments, wrappers unwrapped (`sh -c`, `pwsh -Command`, `cmd /c`,
//! `eval`, `env`, `command`, `exec`, `nohup`, `time`, `xargs`), environment prefixes kept with their segment,
//! and recursion stopped at depth 3.

use crate::Shell;
use serde::{Deserialize, Serialize};

/// One simple command after unwrapping.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Segment {
    /// The command words with quotes and escapes resolved. Git's global options (`-C`, `-c`, `--git-dir` ...)
    /// stay in place for the git argv model.
    pub argv: Vec<String>,
    /// Environment assignments that apply to this segment: POSIX `K=V cmd`, `env K=V cmd`, and PowerShell
    /// `$env:K = "V"` from an earlier segment of the same command.
    pub env: Vec<(String, String)>,
    /// Redirection targets (`>`, `>>`, `2>`, `Out-File`, `Set-Content`), as written.
    pub redirects: Vec<String>,
    /// 0 for a top-level segment; 1 or more inside `sh -c`, `$( )`, backticks or `eval`.
    pub depth: u8,
    /// The command name is dynamic (`$X`, `$(...)`, `iex`), so no rule can know what runs.
    pub dynamic: bool,
}

/// A command the lexer cannot split, for example an unterminated quote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("cannot parse the command at byte {offset}: {message}")]
#[non_exhaustive]
pub struct LexError {
    /// Byte offset into the command.
    pub offset: usize,
    /// A fixed description, never the command text.
    pub message: String,
}

impl LexError {
    pub fn new(offset: usize, message: impl Into<String>) -> Self {
        Self {
            offset,
            message: message.into(),
        }
    }
}

/// Splits a command into its segments, nested ones included.
pub fn split(_command: &str, _shell: Shell) -> Result<Vec<Segment>, LexError> {
    todo!("F4")
}
