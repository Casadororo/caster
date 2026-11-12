//! Runs the `claude` CLI: every spawn of it in caster goes through here (architecture §2). The child gets no
//! console window, a closed stdin and piped outputs, so nothing reaches an inherited terminal; it is killed
//! after a timeout. On Windows a bare command name that is not found as an `.exe` is retried as `<name>.cmd`,
//! the shim a package-manager install leaves on PATH.

use crate::proc::{Finished, RunError};
use caster_contracts::{CasterError, ErrorCode};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// One invocation of the CLI.
#[derive(Debug, Clone, Default)]
pub(crate) struct Call<'a> {
    /// The words after the program, for example `["plugin", "list", "--json"]`.
    pub args: Vec<&'a str>,
    /// The child's working directory; `None` inherits this process's.
    pub cwd: Option<&'a Path>,
    /// Variables added to the inherited environment.
    pub env: Option<&'a BTreeMap<String, String>>,
}

impl<'a> Call<'a> {
    pub fn new(args: &[&'a str]) -> Self {
        Self {
            args: args.to_vec(),
            ..Self::default()
        }
    }

    pub fn cwd(mut self, cwd: Option<&'a Path>) -> Self {
        self.cwd = cwd;
        self
    }

    pub fn env(mut self, env: &'a BTreeMap<String, String>) -> Self {
        self.env = Some(env);
        self
    }

    /// What the call is, for error messages: its subcommand words up to the first flag (at most three, so
    /// `claude plugin marketplace add`), or its first flag (`claude --bg`). A prompt is never named.
    pub fn what(&self) -> String {
        let words: Vec<&str> = self
            .args
            .iter()
            .take_while(|a| !a.starts_with('-'))
            .take(3)
            .copied()
            .collect();
        match (words.is_empty(), self.args.first()) {
            (true, Some(flag)) => format!("claude {flag}"),
            (true, None) => "claude".to_string(),
            (false, _) => format!("claude {}", words.join(" ")),
        }
    }
}

/// The command for `cli` and a call, not yet spawned.
pub(crate) fn command(program: &str, call: &Call<'_>) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(&call.args);
    if let Some(dir) = call.cwd {
        cmd.current_dir(dir);
    }
    if let Some(env) = call.env {
        cmd.envs(env);
    }
    cmd
}

/// The programs tried for `cli`, in order.
fn candidates(cli: &str) -> Vec<String> {
    let mut out = vec![cli.to_string()];
    if cfg!(windows) && Path::new(cli).extension().is_none() {
        out.push(format!("{cli}.cmd"));
    }
    out
}

/// Runs the call and returns what the child left, whatever its exit status.
pub(crate) fn run(cli: &str, call: &Call<'_>, timeout: Duration) -> Result<Finished, CasterError> {
    let cli = if cli.trim().is_empty() { "claude" } else { cli.trim() };
    if let Some(dir) = call.cwd
        && !dir.is_dir()
    {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("{}: the working directory does not exist", call.what()),
        ));
    }
    for program in candidates(cli) {
        match crate::proc::run(command(&program, call), timeout) {
            Ok(done) => return Ok(done),
            Err(RunError::Spawn) => continue,
            Err(RunError::Timeout) => {
                return Err(CasterError::new(
                    ErrorCode::ProviderUnavailable,
                    format!("{} timed out after {} s", call.what(), timeout.as_secs()),
                ));
            }
        }
    }
    Err(CasterError::new(
        ErrorCode::ProviderUnavailable,
        format!(
            "{}: the claude CLI could not be started (is it installed and on PATH?)",
            call.what()
        ),
    ))
}

/// Runs the call and requires a zero exit status.
pub(crate) fn run_ok(cli: &str, call: &Call<'_>, timeout: Duration) -> Result<Finished, CasterError> {
    let done = run(cli, call, timeout)?;
    if done.success {
        return Ok(done);
    }
    let code = done
        .code
        .map_or_else(|| "a signal".to_string(), |c| format!("exit {c}"));
    Err(CasterError::new(
        ErrorCode::ProviderUnavailable,
        format!("{} failed ({code}): {}", call.what(), done.first_error_line()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_cli_command_carries_args_cwd_and_env() {
        let env = BTreeMap::from([("CASTER_ROLE".to_string(), "orchestrator".to_string())]);
        let dir = std::env::temp_dir();
        let call = Call::new(&["plugin", "install", "x@y", "--scope", "local"])
            .cwd(Some(&dir))
            .env(&env);
        let cmd = command("claude", &call);
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["plugin", "install", "x@y", "--scope", "local"]);
        assert_eq!(cmd.get_current_dir(), Some(dir.as_path()));
        let envs: Vec<_> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(envs, [("CASTER_ROLE".to_string(), Some("orchestrator".to_string()))]);
        assert_eq!(call.what(), "claude plugin install x@y");
        assert_eq!(Call::new(&["agents", "--json", "--all"]).what(), "claude agents");
        assert_eq!(Call::new(&["--bg", "--", "the prompt"]).what(), "claude --bg");
        assert_eq!(
            Call::new(&["plugin", "marketplace", "add", "/m", "--scope", "user"]).what(),
            "claude plugin marketplace add"
        );
    }

    #[test]
    fn claude_cli_missing_program_is_provider_unavailable() {
        let err = run(
            "caster-claude-no-such-cli-for-tests",
            &Call::new(&["plugin", "list"]),
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::ProviderUnavailable);
        assert!(err.message.starts_with("claude plugin list: "), "{}", err.message);
        let missing = std::path::PathBuf::from("caster-claude-no-such-dir-for-tests");
        let err = run(
            "caster-claude-no-such-cli-for-tests",
            &Call::new(&["plugin", "list"]).cwd(Some(&missing)),
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound, "nothing is spawned for a missing cwd");
    }
}
