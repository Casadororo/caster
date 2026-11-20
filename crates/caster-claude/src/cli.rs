//! Runs the `claude` CLI: every spawn of it in caster goes through here (architecture §2). The child gets no
//! console window, a closed stdin and piped outputs, so nothing reaches an inherited terminal; it is killed
//! after a timeout. On Windows a bare command name that is not found as an `.exe` is retried as `<name>.cmd`,
//! the shim a package-manager install leaves on PATH.

use crate::proc::{Finished, RunError};
use caster_contracts::{CasterError, ErrorCode};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Child, Command};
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
pub(crate) fn candidates(cli: &str) -> Vec<String> {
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

/// Starts `argv` (the CLI first) in `cwd` with the Windows creation `flags`, a console window of its own for
/// `crate::attach::open_terminal`, and returns the child without waiting for it. Unlike every other call here the
/// child is meant to be seen: it inherits the standard handles. A bare program name that is not found is retried
/// as `<name>.cmd`. Windows only: elsewhere it is refused with `PROVIDER_UNAVAILABLE`.
#[cfg(windows)]
pub(crate) fn spawn_console(argv: &[String], cwd: &Path, flags: u32) -> Result<Child, CasterError> {
    use std::os::windows::process::CommandExt;
    let (cli, args) = argv
        .split_first()
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "open terminal: nothing to start"))?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let call = Call::new(&args).cwd(Some(cwd));
    let mut failure = None;
    for program in candidates(cli) {
        let mut cmd = command(&program, &call);
        cmd.creation_flags(flags);
        match cmd.spawn() {
            Ok(child) => return Ok(child),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    Err(console_failure(&console_what(argv), failure.as_ref()))
}

/// What a console runs, for its failure message: the program's file name (never `claude` unless it is that
/// program), then the subcommand words up to the first flag, at most three.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn console_what(argv: &[String]) -> String {
    let Some((program, args)) = argv.split_first() else {
        return String::new();
    };
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    std::iter::once(name)
        .chain(
            args.iter()
                .map(String::as_str)
                .take_while(|a| !a.starts_with('-'))
                .take(3),
        )
        .collect::<Vec<_>>()
        .join(" ")
}

/// The error of a console that did not start: not found anywhere, or the cause the system gave (access denied, a
/// policy block), so the owner is not sent to check an install that is fine.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn console_failure(what: &str, cause: Option<&std::io::Error>) -> CasterError {
    let detail = match cause {
        None => "the program could not be started (is it installed and on PATH?)".to_string(),
        Some(e) => format!("the program was found but did not start ({:?}): {e}", e.kind()),
    };
    CasterError::new(ErrorCode::ProviderUnavailable, format!("{what}: {detail}"))
}

#[cfg(not(windows))]
pub(crate) fn spawn_console(_argv: &[String], _cwd: &Path, _flags: u32) -> Result<Child, CasterError> {
    Err(CasterError::new(
        ErrorCode::ProviderUnavailable,
        "open terminal: opening a session in a new console is supported on Windows only",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_failure_names_the_program() {
        let argv = |a: &[&str]| a.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        assert_eq!(console_what(&argv(&[r"C:\bin\caster.exe", "up"])), "caster.exe up");
        assert_eq!(
            console_what(&argv(&["claude", "attach", "a3f9c2"])),
            "claude attach a3f9c2"
        );
        assert_eq!(console_what(&argv(&["/usr/bin/caster", "up", "--json"])), "caster up");
        let err = console_failure(&console_what(&argv(&["caster.exe", "up"])), None);
        assert!(err.message.starts_with("caster.exe up: "), "{}", err.message);
        assert!(!err.message.contains("claude"), "{}", err.message);
    }

    #[test]
    fn console_failure_names_the_cause() {
        let missing = console_failure("claude attach", None);
        assert_eq!(missing.code, ErrorCode::ProviderUnavailable);
        assert!(
            missing.message.contains("is it installed and on PATH?"),
            "{}",
            missing.message
        );
        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "blocked by policy");
        let err = console_failure("claude attach", Some(&denied));
        assert_eq!(err.code, ErrorCode::ProviderUnavailable);
        assert!(err.message.starts_with("claude attach: "), "{}", err.message);
        assert!(err.message.contains("PermissionDenied") && err.message.contains("blocked by policy"));
        assert!(
            !err.message.contains("PATH"),
            "a cause other than not found is not an install problem"
        );
    }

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
