//! `caster app [args]`: starts the desktop app (docs/design/app.md §3.12, §4.1).
//!
//! An adapter-level command like `caster cockpit`: the `caster-app` binary is found next to this executable, then
//! on PATH, and started **detached**, so the terminal is free. Before returning, the launcher runs the launch
//! handshake: it computes the CLI's full owner check (a terminal on stdin and stdout, no agent marker, no agent
//! host among the ancestors, not confined), starts the app with a piped stdin and stdout, writes one line
//! `{"launch":"caster","owner":<bool>,"nonce":"<random>"}` and waits up to 10 s for the app to echo the nonce. While
//! it waits its pid stays taken, so the app can check that its parent is this `caster`. The app echoes only after its
//! startup checks (its data dir, the user config); when they fail the echo carries the error, printed here with exit 1,
//! because the app itself has no console to show it.
//!
//! The dev modes (`--write-ipc`, `--dump-ipc`, `--smoke`) open no window: they run attached and return the app's
//! exit code. `caster app --help` is printed here, because a release `caster-app` has no console.

use caster_contracts::CasterError;
use caster_op::{Capabilities, Ctx, EnvFacts, GlobalOpts};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// How long the launcher waits for the app's echo.
pub const ECHO_WAIT: Duration = Duration::from_secs(10);

/// The message and exit code (4) when the app is not installed.
pub const NOT_FOUND: &str =
    "caster-app not found; build it with `cargo xtask app build` or install it with `cargo xtask install --app`";

const HELP: &str = "Open the caster desktop app (the caster-app binary beside caster, else on PATH).

Usage: caster app [-C <dir>] [--project <id>] [--user-config <file>] [--data-dir <dir>] [--hidden]

  -C <dir>               add or focus the project in this directory
  --project <id>         focus a project the user config lists
  --user-config <file>   the user config file (else CASTER_CONFIG, else the default location)
  --data-dir <dir>       where the app keeps its settings, window state, log and WebView2 profile
  --hidden               start in the tray (later versions)

Dev modes, which open no window and need --data-dir:
  --write-ipc <file>     write the IPC manifest (ipc.json)
  --dump-ipc <file>      write every read command's answer
  --check-launch         run the launch handshake and the startup checks, then exit

The app starts detached; this command returns once the app confirmed its launch.";

/// The app binary's file name on this platform.
pub fn app_file() -> String {
    format!("caster-app{}", std::env::consts::EXE_SUFFIX)
}

/// The app binary: next to `exe` first, then the first match in the `path` list (`PATH`).
pub fn find_app(exe: Option<&Path>, path: Option<&OsStr>) -> Option<PathBuf> {
    let file = app_file();
    let beside = exe.and_then(Path::parent).map(|d| d.join(&file));
    beside
        .into_iter()
        .chain(path.into_iter().flat_map(std::env::split_paths).map(|d| d.join(&file)))
        .find(|p| p.is_file())
}

/// Whether the arguments ask for a dev mode, which runs attached and opens no window.
pub fn dev_mode(args: &[OsString]) -> bool {
    args.iter()
        .any(|a| matches!(a.to_str(), Some("--write-ipc" | "--dump-ipc" | "--smoke")))
}

/// The user config file named by `--user-config` in the app's arguments.
fn user_config_arg(args: &[OsString]) -> Option<PathBuf> {
    args.iter()
        .position(|a| a == "--user-config")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
}

/// The CLI's full owner check for this launch: `Capabilities::compute`'s `owner_act` (A§7.2).
pub fn launcher_owner(env: &EnvFacts, cwd: &Path, user: &caster_contracts::config::UserConfig) -> bool {
    Capabilities::compute(env, cwd, user).owner_act
}

/// A fresh nonce: 128 bits from the standard library's randomly keyed hasher, as 32 hex digits.
pub fn new_nonce() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    (0..2u64)
        .map(|i| {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(i);
            h.write_u128(nanos);
            h.write_u32(std::process::id());
            format!("{:016x}", h.finish())
        })
        .collect()
}

/// The handshake line written to the app's stdin, newline included.
pub fn handshake_line(owner: bool, nonce: &str) -> String {
    let mut line = serde_json::json!({ "launch": "caster", "owner": owner, "nonce": nonce }).to_string();
    line.push('\n');
    line
}

/// What the app answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Echo {
    /// The nonce came back; `accepted` is whether the app recognised this `caster` as its parent.
    Confirmed { accepted: bool },
    /// The nonce came back with the reason the app could not start; it has exited.
    Failed { message: String },
    /// No echo, or a wrong one, within the wait.
    Silent,
}

/// The launcher's side of the handshake over the app's pipes: writes the line, closes stdin, and waits up to
/// `wait` for the echo of `nonce` on stdout.
pub fn handshake<W: Write, R: BufRead + Send + 'static>(
    mut stdin: W,
    stdout: R,
    owner: bool,
    nonce: &str,
    wait: Duration,
) -> Echo {
    if stdin.write_all(handshake_line(owner, nonce).as_bytes()).is_err() || stdin.flush().is_err() {
        return Echo::Silent;
    }
    drop(stdin);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stdout = stdout;
        let mut line = String::new();
        let _ = stdout.read_line(&mut line);
        let _ = tx.send(line);
    });
    let Ok(line) = rx.recv_timeout(wait) else {
        return Echo::Silent;
    };
    let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap_or_default();
    if v.get("nonce").and_then(serde_json::Value::as_str) != Some(nonce) {
        return Echo::Silent;
    }
    let error = v.get("error").and_then(serde_json::Value::as_str).unwrap_or_default();
    if !error.trim().is_empty() {
        // One line, clipped, without control characters: the app's text reaches this terminal.
        let message: String = error
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(300)
            .collect();
        Echo::Failed { message }
    } else {
        Echo::Confirmed {
            accepted: v.get("accepted").and_then(serde_json::Value::as_bool) == Some(true),
        }
    }
}

/// The context of the desktop app for a project: the CLI's context (`GlobalOpts.project` the repository) built
/// from environment facts the app passes in, so the app and its tests decide what the environment is.
pub fn app_context(opts: &GlobalOpts, env: EnvFacts) -> Result<Ctx, CasterError> {
    let cwd = super::resolve_cwd(opts.project.as_deref())?;
    super::build(opts, env, cwd, super::Discovery::Walk)
}

/// Runs `caster app` with `args` (everything after `app`).
pub fn app_main(args: &[OsString]) -> ExitCode {
    let words: Vec<&str> = args
        .iter()
        .map(|a| a.to_str().unwrap_or(""))
        .take_while(|a| *a != "--")
        .collect();
    if words.iter().any(|a| matches!(*a, "-h" | "--help")) {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let exe = std::env::current_exe().ok();
    let path = std::env::var_os("PATH");
    let Some(bin) = find_app(exe.as_deref(), path.as_deref()) else {
        eprintln!("caster: {NOT_FOUND}");
        return ExitCode::from(4);
    };
    if dev_mode(args) {
        return match Command::new(&bin).args(args).status() {
            Ok(s) => ExitCode::from(s.code().map_or(1, |c| u8::try_from(c).unwrap_or(1))),
            Err(e) => {
                eprintln!("caster: cannot run {}: {e}", bin.display());
                ExitCode::from(1)
            }
        };
    }
    let owner = owner_check(args);
    let echo = match start_app(&bin, args, owner, ECHO_WAIT) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("caster: cannot start {}: {e}", bin.display());
            return ExitCode::from(1);
        }
    };
    match echo {
        Echo::Failed { message } => {
            eprintln!("caster: the app could not start: {message}");
            return ExitCode::from(1);
        }
        Echo::Confirmed { accepted: true } if owner => eprintln!("caster: the app started; owner acts are possible"),
        Echo::Confirmed { accepted: true } => eprintln!(
            "caster: the app started read-only: this terminal did not pass the owner check (an agent marker, an \
             agent host among the ancestors, no terminal, or a sandbox)"
        ),
        Echo::Confirmed { accepted: false } => {
            eprintln!("caster: the app started read-only: it did not recognise this caster as its parent")
        }
        Echo::Silent => eprintln!("caster: the app did not confirm its launch within 10 s; it runs read-only"),
    }
    ExitCode::SUCCESS
}

/// Starts `bin` detached with `args` and runs the launcher's side of the handshake with `owner`, waiting up to `wait`
/// for the echo. A spawn failure is the error; an app started without its pipes is [`Echo::Silent`].
pub fn start_app(bin: &Path, args: &[OsString], owner: bool, wait: Duration) -> std::io::Result<Echo> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    detach(&mut cmd);
    let mut child = cmd.spawn()?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Ok(Echo::Silent);
    };
    Ok(handshake(stdin, BufReader::new(stdout), owner, &new_nonce(), wait))
}

/// The CLI's owner check for this launch, from the real environment.
fn owner_check(args: &[OsString]) -> bool {
    let mut env = EnvFacts::detect();
    if env.agent_markers.is_empty() && env.stdin_tty && env.stdout_tty {
        env.agent_ancestor = caster_io::proc::agent_ancestor();
    }
    let Ok(cwd) = std::env::current_dir() else {
        return false;
    };
    let explicit = user_config_arg(args).or_else(|| {
        env.get("CASTER_CONFIG")
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
    });
    let Ok((user, _)) = caster_core::config::load_user(explicit.as_deref()) else {
        return false;
    };
    launcher_owner(&env, &cwd, &user)
}

/// Starts the app outside this console: no console of its own, its own process group, so the terminal's Ctrl+C
/// does not reach it.
fn detach(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::io::Cursor;

    #[test]
    fn caster_app_is_found_beside_the_executable_before_path() {
        let tmp = tempfile::tempdir().unwrap();
        let beside = tmp.path().join("bin");
        let on_path = tmp.path().join("path");
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::create_dir_all(&on_path).unwrap();
        let exe = beside.join(format!("caster{}", std::env::consts::EXE_SUFFIX));
        let path = std::env::join_paths([on_path.clone()]).unwrap();

        assert_eq!(find_app(Some(&exe), Some(&path)), None);
        std::fs::write(on_path.join(app_file()), b"").unwrap();
        assert_eq!(find_app(Some(&exe), Some(&path)), Some(on_path.join(app_file())));
        std::fs::write(beside.join(app_file()), b"").unwrap();
        assert_eq!(find_app(Some(&exe), Some(&path)), Some(beside.join(app_file())));
        assert_eq!(find_app(None, None), None);
    }

    fn env(pairs: &[(&str, &str)], tty: bool) -> EnvFacts {
        let vars: BTreeMap<String, String> = pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
        EnvFacts::from_vars(vars, tty, tty)
    }

    /// The line the launcher writes, as the app reads it.
    fn written(owner: bool, echo: &str) -> (serde_json::Value, Echo) {
        let mut stdin = Vec::new();
        let result = handshake(
            &mut stdin,
            Cursor::new(echo.as_bytes().to_vec()),
            owner,
            "n0nce",
            Duration::from_secs(5),
        );
        let text = String::from_utf8(stdin).unwrap();
        assert!(text.ends_with('\n') && text.lines().count() == 1, "one line: {text:?}");
        (serde_json::from_str(text.trim()).unwrap(), result)
    }

    #[test]
    fn caster_app_handshake_passes_owner_flag() {
        let cwd = std::env::temp_dir();
        let user = caster_contracts::config::UserConfig::default();
        // The owner flag is the CLI's own owner check: a terminal, no marker, no agent ancestor.
        let owner = launcher_owner(&env(&[], true), &cwd, &user);
        assert!(owner);
        let (line, echo) = written(owner, "{\"nonce\":\"n0nce\",\"accepted\":true}\n");
        assert_eq!(line["launch"], "caster");
        assert_eq!(line["owner"], true);
        assert_eq!(line["nonce"], "n0nce");
        assert_eq!(echo, Echo::Confirmed { accepted: true });

        for refused in [
            env(&[("CLAUDECODE", "1")], true),
            env(&[], false),
            env(&[("CASTER_SANDBOX", "1")], true),
        ] {
            let owner = launcher_owner(&refused, &cwd, &user);
            assert!(!owner, "{refused:?}");
            let (line, _) = written(owner, "");
            assert_eq!(line["owner"], false);
        }
        let mut ancestor = env(&[], true);
        ancestor.agent_ancestor = Some("claude".into());
        assert!(!launcher_owner(&ancestor, &cwd, &user));

        // A wrong or missing echo is no confirmation.
        assert_eq!(written(true, "{\"nonce\":\"other\"}\n").1, Echo::Silent);
        assert_eq!(written(true, "").1, Echo::Silent);
        assert_eq!(
            written(true, "{\"nonce\":\"n0nce\",\"accepted\":false}\n").1,
            Echo::Confirmed { accepted: false }
        );
        // An app that cannot start says why in its echo; the launcher prints it on one line.
        assert_eq!(
            written(
                true,
                "{\"nonce\":\"n0nce\",\"accepted\":true,\"error\":\"bad config\\u001b[31m\"}\n"
            )
            .1,
            Echo::Failed {
                message: "bad config [31m".into()
            }
        );
        assert_eq!(
            written(true, "{\"nonce\":\"other\",\"error\":\"x\"}\n").1,
            Echo::Silent,
            "an error under another nonce is no answer"
        );
    }

    #[test]
    fn caster_app_dev_modes_run_attached() {
        let a = |s: &[&str]| s.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(dev_mode(&a(&["--dump-ipc", "x.json", "--data-dir", "d"])));
        assert!(dev_mode(&a(&["--write-ipc", "ipc.json"])));
        assert!(!dev_mode(&a(&["-C", "repo"])));
        assert_eq!(
            user_config_arg(&a(&["-C", "r", "--user-config", "u.toml"])),
            Some(PathBuf::from("u.toml"))
        );
        let n = new_nonce();
        assert_eq!(n.len(), 32);
        assert_ne!(n, new_nonce());
    }
}
