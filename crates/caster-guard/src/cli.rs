//! The command line, parsed by hand: the guard carries no argument parser. Every malformed command line is a
//! usage error, and a usage error blocks (exit 2), like any other failure.

use std::ffi::OsString;
use std::path::PathBuf;

/// How the call reaches the guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// A JSON object with the tool's name and input on stdin.
    Toolcall,
    /// The command after `--`, one argument per word.
    Argv,
}

/// The options of `check` and `explain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Opts {
    /// `--policy <file>`: the guard policy, required.
    pub policy: PathBuf,
    /// `--format`; when absent, `toolcall` without `--` and `argv` with it.
    pub format: Option<Format>,
    /// `--cwd <dir>`: the directory relative paths resolve against.
    pub cwd: Option<PathBuf>,
    /// Everything after `--`, when `--` is given.
    pub rest: Option<Vec<OsString>>,
}

/// A parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cmd {
    Check(Opts),
    Explain(Opts),
    Help,
    Version,
}

/// The usage text, printed by `--help` and after a usage error.
pub(crate) const USAGE: &str = "\
caster-guard: checks one tool call against a sandbox policy

Usage:
  caster-guard check --policy <file> [--format toolcall|argv] [--cwd <dir>] [-- <argv>...]
  caster-guard explain --policy <file> [--format toolcall|argv] [--cwd <dir>] [-- <command>...]

Commands:
  check     exit 0 allows the call; exit 2 blocks it, with a short neutral message on stderr
  explain   prints the verdict and its kind on stdout; exits like check

Options:
  --policy <file>    the guard policy (JSON)
  --format toolcall  a JSON object with tool_name and tool_input on stdin (the default without --)
  --format argv      the command after --, one argument per word (the default with --)
  --cwd <dir>        where relative paths resolve: by default the call's own cwd, else this process's
  -h, --help         this text
  -V, --version      the version

explain without --format reads a single argument after -- as a whole command line.
Anything the guard cannot read (the policy, the call, this command line) blocks.
";

/// Parses the arguments after the program name. `Err` holds a usage error.
pub(crate) fn parse(args: &[OsString]) -> Result<Cmd, String> {
    let Some(first) = args.first() else {
        return Err("a command is required".into());
    };
    let explain = match first.to_str() {
        Some("check") => false,
        Some("explain") => true,
        Some("help" | "-h" | "--help") => return Ok(Cmd::Help),
        Some("-V" | "--version") => return Ok(Cmd::Version),
        _ => return Err(format!("unknown command `{}`", first.to_string_lossy())),
    };
    let mut policy: Option<PathBuf> = None;
    let mut format: Option<Format> = None;
    let mut cwd: Option<PathBuf> = None;
    let mut rest: Option<Vec<OsString>> = None;
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if arg == "--" {
            rest = Some(args[i..].to_vec());
            break;
        }
        let Some(text) = arg.to_str() else {
            return Err(format!("unexpected argument `{}`", arg.to_string_lossy()));
        };
        if matches!(text, "-h" | "--help") {
            return Ok(Cmd::Help);
        }
        let (name, inline) = match text.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (text, None),
        };
        if !matches!(name, "--policy" | "--format" | "--cwd") {
            return Err(format!("unexpected argument `{text}`"));
        }
        let value: OsString = match inline {
            Some(v) => OsString::from(v),
            None => match args.get(i) {
                Some(v) if v != "--" => {
                    i += 1;
                    v.clone()
                }
                _ => return Err(format!("`{name}` needs a value")),
            },
        };
        if value.is_empty() {
            return Err(format!("`{name}` needs a value"));
        }
        let twice = || format!("`{name}` is given twice");
        match name {
            "--policy" => {
                if policy.replace(PathBuf::from(value)).is_some() {
                    return Err(twice());
                }
            }
            "--cwd" => {
                if cwd.replace(PathBuf::from(value)).is_some() {
                    return Err(twice());
                }
            }
            _ => {
                let f = match value.to_str() {
                    Some("toolcall") => Format::Toolcall,
                    Some("argv") => Format::Argv,
                    _ => {
                        return Err(format!(
                            "`--format` is toolcall or argv, not `{}`",
                            value.to_string_lossy()
                        ));
                    }
                };
                if format.replace(f).is_some() {
                    return Err(twice());
                }
            }
        }
    }
    let Some(policy) = policy else {
        return Err("`--policy <file>` is required".into());
    };
    if format == Some(Format::Toolcall) && rest.is_some() {
        return Err("`--format toolcall` reads the call from stdin and takes no arguments after `--`".into());
    }
    let opts = Opts {
        policy,
        format,
        cwd,
        rest,
    };
    Ok(if explain { Cmd::Explain(opts) } else { Cmd::Check(opts) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn opts(list: &[&str]) -> Opts {
        match parse(&args(list)) {
            Ok(Cmd::Check(o) | Cmd::Explain(o)) => o,
            other => panic!("{list:?}: {other:?}"),
        }
    }

    #[test]
    fn guard_bin_cli_reads_both_option_forms() {
        let o = opts(&["check", "--policy", "p.json", "--format", "toolcall"]);
        assert_eq!(o.policy, PathBuf::from("p.json"));
        assert_eq!(o.format, Some(Format::Toolcall));
        assert_eq!(o.rest, None);
        let o = opts(&[
            "check",
            "--policy=p.json",
            "--format=argv",
            "--cwd=/x",
            "--",
            "git",
            "--",
            "x",
        ]);
        assert_eq!(o.format, Some(Format::Argv));
        assert_eq!(o.cwd, Some(PathBuf::from("/x")));
        assert_eq!(o.rest, Some(args(&["git", "--", "x"])));
        assert!(matches!(
            parse(&args(&["explain", "--policy", "p", "--", "ls"])),
            Ok(Cmd::Explain(_))
        ));
    }

    #[test]
    fn guard_bin_cli_help_and_version() {
        for a in [
            &["--help"][..],
            &["-h"],
            &["help"],
            &["check", "--help"],
            &["explain", "-h"],
        ] {
            assert_eq!(parse(&args(a)), Ok(Cmd::Help), "{a:?}");
        }
        assert_eq!(parse(&args(&["--version"])), Ok(Cmd::Version));
        assert_eq!(parse(&args(&["-V"])), Ok(Cmd::Version));
    }

    #[test]
    fn guard_bin_cli_refuses_malformed_lines() {
        for a in [
            &[][..],
            &["run"],
            &["check"],
            &["check", "--format", "argv"],
            &["check", "--policy"],
            &["check", "--policy", "--", "x"],
            &["check", "--policy="],
            &["check", "--policy", "a", "--policy", "b"],
            &["check", "--policy", "a", "--format", "json"],
            &["check", "--policy", "a", "--format", "argv", "--format", "argv"],
            &["check", "--policy", "a", "--cwd", "x", "--cwd", "y"],
            &["check", "--policy", "a", "git", "status"],
            &["check", "--policy", "a", "--verbose"],
            &["check", "--policy", "a", "--format", "toolcall", "--", "ls"],
        ] {
            assert!(parse(&args(a)).is_err(), "{a:?}");
        }
    }
}
