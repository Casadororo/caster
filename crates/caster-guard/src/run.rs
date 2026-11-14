//! `check` and `explain`: load the policy, read the call, settle the working directory, and ask the policy
//! crate for a verdict.
//!
//! Every way the guard can fail ends in a block: an unreadable or invalid policy, a call it cannot read, a
//! working directory it cannot settle, a usage error, and (through [`guarded`]) a panic. `check` prints only
//! [`blocked_line`] and, for a call the policy refuses, a neutral hint; no rule ID, rule text, path or tool name
//! ever reaches its stderr. `explain`, the owner's tool, adds the neutral kind and the reason a failure blocks.

use crate::call;
use crate::cli::{self, Cmd, Format, Opts};
use crate::spec::{self, Sandbox};
use caster_policy::{GUARD_REASON, GuardCall, GuardInput, Verdict, guard_check_with, paths};
use serde_json::json;
use std::ffi::OsString;
use std::fmt;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The largest call the guard reads from stdin.
const STDIN_LIMIT: u64 = 64 << 20;

/// The neutral kinds a guard verdict may carry; a hint is printed only for one of these.
// CR: caster_policy::GUARD_KINDS (the policy crate keeps its list private; this copy goes once it is public).
const KINDS: &[&str] = &[
    "path", "publish", "hooks", "history", "branch", "command", "dynamic", "input",
];

/// How the guard exits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    /// Exit 0: the call is allowed (or help and version were printed).
    Pass,
    /// Exit 2: the call is blocked.
    Block,
}

impl Status {
    pub(crate) fn exit_code(self) -> ExitCode {
        match self {
            Status::Pass => ExitCode::SUCCESS,
            Status::Block => ExitCode::from(2),
        }
    }
}

/// The process's streams and working directory, so the whole run can be driven in memory.
pub(crate) struct Io<'a> {
    pub stdin: &'a mut dyn Read,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
    /// The process's working directory, when it can be read.
    pub cwd: Option<PathBuf>,
}

/// The first line of every block on stderr.
pub(crate) fn blocked_line() -> String {
    format!("Blocked: {GUARD_REASON}.")
}

/// Runs `f`, turning a panic into a block: the guard fails closed. Nothing is written but the blocked line, so
/// the panic's message (which could quote the call) never reaches stderr.
pub(crate) fn guarded(stderr: &mut dyn Write, f: impl FnOnce() -> Status) -> Status {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(status) => status,
        Err(_) => {
            let _ = writeln!(stderr, "{}", blocked_line());
            let _ = stderr.flush();
            Status::Block
        }
    }
}

/// The whole command: `args` are the arguments after the program name.
pub(crate) fn main(args: &[OsString], io: &mut Io) -> Status {
    let status = match cli::parse(args) {
        Err(e) => {
            let _ = write!(io.stderr, "error: {e}\n\n{}", cli::USAGE);
            Status::Block
        }
        Ok(Cmd::Help) => {
            let _ = write!(io.stdout, "{}", cli::USAGE);
            Status::Pass
        }
        Ok(Cmd::Version) => {
            let _ = writeln!(io.stdout, "caster-guard {}", env!("CARGO_PKG_VERSION"));
            Status::Pass
        }
        Ok(Cmd::Check(o)) => check(&o, io),
        Ok(Cmd::Explain(o)) => explain(&o, io),
    };
    let _ = io.stdout.flush();
    let _ = io.stderr.flush();
    status
}

/// Why a call could not be checked.
#[derive(Debug)]
enum Failure {
    Policy(spec::LoadError),
    Input(&'static str),
    Cwd,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Policy(e) => write!(f, "{e}"),
            Failure::Input(what) => write!(f, "{what}"),
            Failure::Cwd => write!(f, "the working directory cannot be determined"),
        }
    }
}

/// A verdict reduced to what the guard may say: allowed, or blocked with a neutral kind when it has one.
fn blocked_kind(v: &Verdict) -> Option<Option<&'static str>> {
    match v {
        Verdict::Allow => None,
        Verdict::Deny { rule, .. } => Some(KINDS.iter().copied().find(|k| k == rule)),
        // The guard never asks; anything but a plain allow blocks.
        _ => Some(None),
    }
}

/// The neutral hint of a deny, when its kind is one of [`KINDS`], without a closing full stop.
fn hint(v: &Verdict) -> Option<&str> {
    match v {
        Verdict::Deny {
            rule, hint: Some(h), ..
        } if KINDS.contains(rule) => Some(h.trim().trim_end_matches('.')).filter(|h| !h.is_empty()),
        _ => None,
    }
}

fn check(o: &Opts, io: &mut Io) -> Status {
    match evaluate(o, false, io) {
        Ok(v) if blocked_kind(&v).is_none() => Status::Pass,
        Ok(v) => {
            let _ = writeln!(io.stderr, "{}", blocked_line());
            if let Some(h) = hint(&v) {
                let _ = writeln!(io.stderr, "Hint: {h}.");
            }
            Status::Block
        }
        Err(_) => {
            let _ = writeln!(io.stderr, "{}", blocked_line());
            Status::Block
        }
    }
}

fn explain(o: &Opts, io: &mut Io) -> Status {
    match evaluate(o, true, io) {
        Ok(v) => match blocked_kind(&v) {
            None => {
                let _ = writeln!(io.stdout, "verdict: allow");
                Status::Pass
            }
            Some(kind) => {
                let _ = writeln!(io.stdout, "verdict: deny");
                let _ = writeln!(io.stdout, "kind: {}", kind.unwrap_or("other"));
                if let Some(h) = hint(&v) {
                    let _ = writeln!(io.stdout, "hint: {h}");
                }
                Status::Block
            }
        },
        Err(e) => {
            let _ = writeln!(io.stderr, "error: {e}");
            let _ = writeln!(io.stderr, "{}", blocked_line());
            Status::Block
        }
    }
}

/// Where the call comes from.
enum Source {
    /// The bytes on stdin, or why they could not be read.
    Stdin(Result<Vec<u8>, Failure>),
    Argv(Vec<OsString>),
    /// `explain -- "<command line>"`.
    Line(OsString),
}

/// The call's source; for `toolcall`, stdin read whole.
fn source(o: &Opts, explain: bool, stdin: &mut dyn Read) -> Source {
    match (o.format, &o.rest) {
        (Some(Format::Toolcall), _) | (None, None) => Source::Stdin(read_stdin(stdin)),
        (Some(Format::Argv), rest) => Source::Argv(rest.clone().unwrap_or_default()),
        (None, Some(rest)) if explain && rest.len() == 1 => Source::Line(rest[0].clone()),
        (None, Some(rest)) => Source::Argv(rest.clone()),
    }
}

fn utf8(arg: OsString) -> Result<String, Failure> {
    arg.into_string()
        .map_err(|_| Failure::Input("an argument is not valid UTF-8"))
}

fn read_stdin(stdin: &mut dyn Read) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    Read::take(stdin, STDIN_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Input("the call cannot be read from stdin"))?;
    if bytes.len() as u64 > STDIN_LIMIT {
        return Err(Failure::Input("the call on stdin is larger than 64 MiB"));
    }
    Ok(bytes)
}

/// The directory the call runs in: `--cwd`, else the call's own `cwd`, else the process's. A relative one
/// resolves against the process's; the result must be absolute.
fn working_dir(flag: Option<&Path>, from_call: Option<&str>, process: Option<&Path>) -> Option<PathBuf> {
    let chosen = match (flag, from_call) {
        (Some(f), _) => f.to_string_lossy().into_owned(),
        (None, Some(c)) => c.to_string(),
        (None, None) => return process.map(Path::to_path_buf).filter(|p| p.is_absolute()),
    };
    let base = process.unwrap_or(Path::new(""));
    let dir = paths::normalize(&chosen, base, None, &|_| None);
    dir.is_absolute().then_some(dir)
}

/// Reads the call, loads the policy and asks the policy crate. The working directory itself must lie inside
/// the sandbox: relative paths, and commands that name none, act there.
fn evaluate(o: &Opts, explain: bool, io: &mut Io) -> Result<Verdict, Failure> {
    // stdin is read whole before anything can fail, so the caller never meets a closed pipe.
    let source = source(o, explain, io.stdin);
    let spec = spec::load(&o.policy).map_err(Failure::Policy)?;
    let sandbox = Sandbox::new(spec, &spec::fs_canon);
    let (call, call_cwd) = match source {
        Source::Stdin(bytes) => {
            let c = call::parse(&bytes?).ok_or(Failure::Input(
                "the call on stdin is not a JSON object with a tool name and input",
            ))?;
            (c.call, c.cwd)
        }
        Source::Argv(args) => {
            let argv = args.into_iter().map(utf8).collect::<Result<Vec<_>, _>>()?;
            (GuardCall::Argv { argv }, None)
        }
        Source::Line(line) => (
            GuardCall::Tool {
                name: "shell".into(),
                input: json!({ "command": utf8(line)? }),
            },
            None,
        ),
    };
    let cwd = working_dir(o.cwd.as_deref(), call_cwd.as_deref(), io.cwd.as_deref()).ok_or(Failure::Cwd)?;
    let canon = |p: &Path| sandbox.canon(p, &spec::fs_canon);
    let here = GuardInput::new(
        cwd.clone(),
        GuardCall::Tool {
            name: "read".into(),
            input: json!({ "path": "." }),
        },
    );
    let at_cwd = guard_check_with(&sandbox.spec, &here, &canon);
    if !at_cwd.is_allow() {
        return Ok(at_cwd);
    }
    Ok(guard_check_with(&sandbox.spec, &GuardInput::new(cwd, call), &canon))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sandbox on disk: `<tmp>/clone` (with `src/`), `<tmp>/tmp` readable, and the policy outside both.
    struct World {
        _dir: tempfile::TempDir,
        root: PathBuf,
        clone: PathBuf,
        policy: PathBuf,
    }

    fn world() -> World {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = spec::fs_canon(dir.path()).expect("canonical temp dir");
        let root = PathBuf::from(
            root.to_string_lossy()
                .strip_prefix(r"\\?\")
                .map(str::to_string)
                .unwrap_or_else(|| root.to_string_lossy().into_owned()),
        );
        let clone = root.join("clone");
        std::fs::create_dir_all(clone.join("src")).expect("clone");
        std::fs::create_dir_all(root.join("tmp")).expect("tmp");
        let policy = root.join("policy.json");
        let spec = json!({
            "clone": clone,
            "read_also": [root.join("tmp")],
            "remote": "origin",
            "integration": "main",
            "hooks_path": ".hooks",
            "fail": "closed",
        });
        std::fs::write(&policy, spec.to_string()).expect("policy");
        World {
            _dir: dir,
            root,
            clone,
            policy,
        }
    }

    fn os(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    /// Runs the guard in memory: (status, stdout, stderr).
    fn run(args: &[OsString], stdin: &str, cwd: Option<&Path>) -> (Status, String, String) {
        let mut input = stdin.as_bytes();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            stdin: &mut input,
            stdout: &mut out,
            stderr: &mut err,
            cwd: cwd.map(Path::to_path_buf),
        };
        let status = main(args, &mut io);
        (
            status,
            String::from_utf8(out).expect("utf-8"),
            String::from_utf8(err).expect("utf-8"),
        )
    }

    fn policy_arg(w: &World) -> String {
        w.policy.to_string_lossy().into_owned()
    }

    /// [`KINDS`] is a private copy (`// CR: caster_policy::GUARD_KINDS`), so drift fails here instead of
    /// silently dropping a hint: it must equal the kinds the policy crate's `neutral_kind` returns, and it must
    /// hold every kind a deny case of `fixtures/policy/guard.toml` expects. Once `GUARD_KINDS` is public, this
    /// test and the copy go.
    #[test]
    fn guard_bin_kinds_match_the_policy() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |rel: &str| {
            std::fs::read_to_string(repo.join(rel))
                .unwrap_or_else(|e| panic!("{rel}: {e}"))
                .replace("\r\n", "\n")
        };
        let texts = read("crates/caster-policy/src/texts.rs");
        let body = texts
            .split_once("fn neutral_kind(")
            .and_then(|(_, rest)| rest.split_once("\n}\n"))
            .map(|(body, _)| body)
            .expect("caster-policy texts.rs no longer has `fn neutral_kind`: replace KINDS with GUARD_KINDS");
        let arm = regex::Regex::new(r#"=>\s*"([a-z]+)""#).expect("regex");
        let mut policy: Vec<&str> = arm
            .captures_iter(body)
            .filter_map(|c| c.get(1))
            .map(|m| m.as_str())
            .collect();
        policy.sort_unstable();
        policy.dedup();
        let mut ours = KINDS.to_vec();
        ours.sort_unstable();
        assert_eq!(
            policy, ours,
            "the policy crate's neutral kinds changed: update KINDS (CR caster_policy::GUARD_KINDS)"
        );
        let fixture: toml::Table = toml::from_str(&read("fixtures/policy/guard.toml")).expect("guard.toml");
        let cases = fixture["case"].as_array().expect("[[case]]");
        let deny_kinds: Vec<&str> = cases
            .iter()
            .filter(|c| c.get("expect").and_then(toml::Value::as_str) == Some("deny"))
            .filter_map(|c| c.get("kind").and_then(toml::Value::as_str))
            .collect();
        assert!(deny_kinds.len() >= 10, "guard.toml has deny cases with a kind");
        for kind in deny_kinds {
            assert!(
                KINDS.contains(&kind),
                "guard.toml expects kind `{kind}`, which KINDS lacks"
            );
        }
    }

    #[test]
    fn guard_bin_panic_blocks() {
        let mut err = Vec::new();
        let status = guarded(&mut err, || panic!("a message that must not be printed"));
        assert_eq!(status, Status::Block);
        assert_eq!(String::from_utf8(err).expect("utf-8"), format!("{}\n", blocked_line()));
        let mut err = Vec::new();
        assert_eq!(guarded(&mut err, || Status::Pass), Status::Pass);
        assert!(err.is_empty());
    }

    #[test]
    fn guard_bin_check_in_memory() {
        let w = world();
        let p = policy_arg(&w);
        let argv = |rest: &[&str]| {
            let mut a = os(&["check", "--policy", &p, "--format", "argv", "--"]);
            a.extend(os(rest));
            a
        };
        let (s, out, err) = run(&argv(&["git", "status"]), "", Some(&w.clone));
        assert_eq!((s, out.as_str(), err.as_str()), (Status::Pass, "", ""));
        let (s, out, err) = run(&argv(&["git", "push", "origin", "main"]), "", Some(&w.clone));
        assert_eq!(s, Status::Block);
        assert_eq!(out, "");
        assert_eq!(err, format!("{}\nHint: commit your work locally.\n", blocked_line()));
        let outside = w.root.join("elsewhere.txt");
        let call = json!({ "tool_name": "write_file", "tool_input": { "path": outside, "content": "x" } });
        let (s, _, err) = run(
            &os(&["check", "--policy", &p, "--format", "toolcall"]),
            &call.to_string(),
            Some(&w.clone),
        );
        assert_eq!(s, Status::Block);
        assert_eq!(err, format!("{}\nHint: stay inside this repository.\n", blocked_line()));
        let inside = json!({ "tool_name": "write_file", "tool_input": { "path": "src/a.rs", "content": "x" } });
        let (s, _, err) = run(&os(&["check", "--policy", &p]), &inside.to_string(), Some(&w.clone));
        assert_eq!((s, err.as_str()), (Status::Pass, ""));
    }

    /// The working directory must lie inside the sandbox; `--cwd` beats the call's `cwd`, which beats the
    /// process's.
    #[test]
    fn guard_bin_working_directory_rules() {
        let w = world();
        let p = policy_arg(&w);
        let status = |args: Vec<OsString>, stdin: &str, cwd: &Path| run(&args, stdin, Some(cwd)).0;
        let argv = |extra: &[&str]| {
            let mut a = os(&["check", "--policy", &p]);
            a.extend(os(extra));
            a.extend(os(&["--", "git", "status"]));
            a
        };
        assert_eq!(status(argv(&[]), "", &w.clone), Status::Pass);
        assert_eq!(status(argv(&[]), "", &w.clone.join("src")), Status::Pass);
        assert_eq!(
            status(argv(&[]), "", &w.root),
            Status::Block,
            "the process cwd is outside"
        );
        assert_eq!(
            status(argv(&[]), "", &w.root.join("tmp")),
            Status::Pass,
            "a readable dir"
        );
        let clone = w.clone.to_string_lossy().into_owned();
        assert_eq!(status(argv(&["--cwd", &clone]), "", &w.root), Status::Pass);
        assert_eq!(
            status(argv(&["--cwd", "src"]), "", &w.clone),
            Status::Pass,
            "relative to the process"
        );
        assert_eq!(status(argv(&["--cwd", ".."]), "", &w.clone), Status::Block);
        let call =
            |cwd: &Path| json!({ "tool_name": "shell", "tool_input": { "command": "ls" }, "cwd": cwd }).to_string();
        let toolcall = os(&["check", "--policy", &p]);
        assert_eq!(
            status(toolcall.clone(), &call(&w.clone), &w.root),
            Status::Pass,
            "the call's cwd wins"
        );
        assert_eq!(status(toolcall.clone(), &call(&w.root), &w.clone), Status::Block);
        let mut flagged = os(&["check", "--policy", &p, "--cwd", &clone]);
        flagged.extend(os(&["--format", "toolcall"]));
        assert_eq!(status(flagged, &call(&w.root), &w.root), Status::Pass, "--cwd wins");
        let (s, _, err) = run(&argv(&[]), "", None);
        assert_eq!(
            (s, err),
            (Status::Block, format!("{}\n", blocked_line())),
            "no cwd at all"
        );
    }

    #[test]
    fn guard_bin_working_dir_resolution() {
        let base = if cfg!(windows) {
            Path::new(r"C:\w\clone")
        } else {
            Path::new("/w/clone")
        };
        let abs = |s: &str| {
            if cfg!(windows) {
                PathBuf::from(s.replace('/', "\\"))
            } else {
                PathBuf::from(s)
            }
        };
        assert_eq!(working_dir(None, None, Some(base)), Some(base.to_path_buf()));
        assert_eq!(working_dir(None, None, Some(Path::new("rel"))), None);
        assert_eq!(working_dir(None, None, None), None);
        assert_eq!(
            working_dir(Some(Path::new("src")), None, Some(base)),
            Some(base.join("src"))
        );
        assert_eq!(working_dir(None, Some("src/.."), Some(base)), Some(base.to_path_buf()));
        assert_eq!(working_dir(Some(Path::new("src")), None, None), None);
        if cfg!(windows) {
            assert_eq!(working_dir(None, Some("/c/w/clone"), None), Some(abs("C:/w/clone")));
        } else {
            assert_eq!(working_dir(None, Some("/w/x"), None), Some(abs("/w/x")));
        }
    }

    #[test]
    fn guard_bin_explain_in_memory() {
        let w = world();
        let p = policy_arg(&w);
        let (s, out, _) = run(
            &os(&["explain", "--policy", &p, "--", "cat /etc/hosts | head"]),
            "",
            Some(&w.clone),
        );
        assert_eq!(s, Status::Block);
        assert_eq!(out, "verdict: deny\nkind: path\nhint: stay inside this repository\n");
        let (s, out, _) = run(
            &os(&["explain", "--policy", &p, "--", "git", "log"]),
            "",
            Some(&w.clone),
        );
        assert_eq!((s, out.as_str()), (Status::Pass, "verdict: allow\n"));
        let (s, out, _) = run(
            &os(&["explain", "--policy", &p, "--format", "argv", "--", "git push"]),
            "",
            Some(&w.clone),
        );
        assert_eq!(
            (s, out.as_str()),
            (Status::Pass, "verdict: allow\n"),
            "one argv word, not a line"
        );
        let missing = w.root.join("missing.json").to_string_lossy().into_owned();
        let (s, out, err) = run(&os(&["explain", "--policy", &missing, "--", "ls"]), "", Some(&w.clone));
        assert_eq!((s, out.as_str()), (Status::Block, ""));
        assert!(err.starts_with("error: the policy file cannot be read"), "{err}");
    }

    #[test]
    fn guard_bin_usage_and_failures_block() {
        let w = world();
        let p = policy_arg(&w);
        let (s, out, err) = run(&os(&["check"]), "", Some(&w.clone));
        assert_eq!((s, out.as_str()), (Status::Block, ""));
        assert!(err.starts_with("error: `--policy <file>` is required"), "{err}");
        assert!(err.contains("Usage:"), "{err}");
        let (s, out, _) = run(&os(&["--help"]), "", None);
        assert_eq!(s, Status::Pass);
        assert!(out.contains("caster-guard check --policy"), "{out}");
        let (s, out, _) = run(&os(&["--version"]), "", None);
        assert_eq!(
            (s, out),
            (Status::Pass, format!("caster-guard {}\n", env!("CARGO_PKG_VERSION")))
        );
        for stdin in ["", "nonsense", r#"{"tool_input":{"command":"ls"}}"#] {
            let (s, out, err) = run(&os(&["check", "--policy", &p]), stdin, Some(&w.clone));
            assert_eq!((s, out.as_str()), (Status::Block, ""), "{stdin:?}");
            assert_eq!(err, format!("{}\n", blocked_line()), "{stdin:?}");
        }
    }

    /// A toolcall is read whole even when the policy fails, so the caller never writes into a closed pipe.
    #[test]
    fn guard_bin_drains_stdin_before_failing() {
        let w = world();
        let missing = w.root.join("missing.json").to_string_lossy().into_owned();
        let call = json!({ "tool_name": "shell", "tool_input": { "command": "ls" } }).to_string();
        let mut stdin = std::io::Cursor::new(call.as_bytes());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            stdin: &mut stdin,
            stdout: &mut out,
            stderr: &mut err,
            cwd: Some(w.clone.clone()),
        };
        assert_eq!(main(&os(&["check", "--policy", &missing]), &mut io), Status::Block);
        assert_eq!(stdin.position(), call.len() as u64);
        let mut stdin = std::io::Cursor::new(vec![b' '; (STDIN_LIMIT + 2) as usize]);
        let mut io = Io {
            stdin: &mut stdin,
            stdout: &mut out,
            stderr: &mut err,
            cwd: Some(w.clone.clone()),
        };
        let p = policy_arg(&w);
        assert_eq!(
            main(&os(&["check", "--policy", &p]), &mut io),
            Status::Block,
            "over the limit"
        );
    }
}
