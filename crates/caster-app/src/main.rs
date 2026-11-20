//! `caster-app`: arguments and modes (docs/design/app.md §3.12).
//!
//! - no mode flag: the window, after the launch handshake (§4.1);
//! - `--write-ipc <file>`: writes the IPC manifest (`ipc.json`, §3.7) and exits; no window;
//! - `--dump-ipc <file>`: writes every read command's answer and exits; no window;
//! - `--smoke <report.json>`: the window with the self-test of §6.4: no single-instance plugin, the report written
//!   to the file, exit 0 when every screen showed its data;
//! - `--check-launch`: runs the launch handshake and the startup checks, answers, and exits; no window. `caster app
//!   --check-launch --data-dir <dir>` checks a launch by hand without opening the app, and the end-to-end handshake
//!   test runs it.
//!
//! The app answers the handshake only after its startup checks ([`caster_app::start::prepare`]), so `caster app`
//! prints why an app it started could not start; the failure also goes to `app.log` under the data dir.
//!
//! The dev modes require `--data-dir`, so they never touch the owner's real profile, and never register the
//! single-instance plugin (no Tauri app is built in them at all). `caster app --help` is printed by the `caster`
//! adapter: a release build of this binary has no console.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use caster_app::launch::{self, LaunchProof};
use caster_app::owner::OwnerFacts;
use caster_app::projects::LaunchOpts;
use caster_app::state::{AppCore, append_log};
use caster_app::{start, version};
use caster_op::EnvFacts;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

const USAGE: &str = "usage: caster-app [-C <dir>] [--project <id>] [--user-config <file>] [--data-dir <dir>] \
                     [--hidden] [--feed-from <file>] [--write-ipc <file> | --dump-ipc <file> | --smoke <file> [--measure-tray] | --check-launch]";

/// What to do.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Window,
    CheckLaunch,
    WriteIpc(PathBuf),
    DumpIpc(PathBuf),
    Smoke(PathBuf),
}

/// Parses the arguments; an error is the usage message's first part.
fn parse(args: &[OsString]) -> Result<(Mode, LaunchOpts), String> {
    let mut mode = Mode::Window;
    let mut o = LaunchOpts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .map(PathBuf::from)
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match a.to_str().unwrap_or("") {
            "-C" | "--dir" => o.project_dir = Some(value("-C")?),
            "--project" => o.project_id = Some(value("--project")?.to_string_lossy().into_owned()),
            "--user-config" => o.user_config = Some(value("--user-config")?),
            "--data-dir" => o.data_dir = Some(value("--data-dir")?),
            "--feed-from" => o.feed_from = Some(value("--feed-from")?),
            "--hidden" => o.hidden = true,
            "--measure-tray" => o.measure_tray = true,
            "--write-ipc" => mode = Mode::WriteIpc(value("--write-ipc")?),
            "--dump-ipc" => mode = Mode::DumpIpc(value("--dump-ipc")?),
            "--smoke" => mode = Mode::Smoke(value("--smoke")?),
            "--check-launch" => mode = Mode::CheckLaunch,
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    if mode != Mode::Window && o.data_dir.is_none() {
        return Err("--write-ipc, --dump-ipc, --smoke and --check-launch need --data-dir".into());
    }
    if o.measure_tray && !matches!(mode, Mode::Smoke(_)) {
        return Err("--measure-tray needs --smoke".into());
    }
    Ok((mode, o))
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let (mode, launch_opts) = match parse(&args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("caster-app: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    // The ancestor walk runs once, for every mode: the app has no terminal to gate owner acts, so the desktop owner
    // check (`Capabilities::compute_desktop`) needs its answer (§4.1).
    let env = EnvFacts::detect().with_ancestry(caster_io::proc::agent_ancestor());
    let exe = std::env::current_exe().ok();
    if let Mode::WriteIpc(file) = &mode {
        return write(file, caster_app::ipc::manifest::manifest_text().as_bytes());
    }
    // The handshake line comes first: `caster app` waits for the echo, and Explorer gives no line within a second.
    // The echo waits for the startup checks, so the launcher can print why the app did not start.
    let received = matches!(mode, Mode::Window | Mode::CheckLaunch)
        .then(|| launch::receive(&version::caster_candidates(exe.as_deref(), version::path_var(&env))));
    let prepared = match start::prepare(&launch_opts, &env, std::env::current_dir().ok()) {
        Ok(p) => p,
        Err(f) => {
            f.log();
            if let Some(r) = &received {
                launch::reply_stdout(r, Some(&f.error.message));
            }
            eprintln!("caster-app: {}", f.error.message);
            return ExitCode::FAILURE;
        }
    };
    if let Some(r) = &received {
        launch::reply_stdout(r, None);
    }
    if mode == Mode::CheckLaunch {
        return ExitCode::SUCCESS;
    }
    let proof = received.map_or(LaunchProof::None("a dev mode without a window"), |r| r.proof);
    let cli = version::caster_cli(&env, exe.as_deref());
    let facts = OwnerFacts::gather(&env, &prepared.cwd, &prepared.user, cli, proof);
    let paths = prepared.paths.clone();
    let probe_env = env.clone();
    let core = match AppCore::new(launch_opts, env, prepared.paths, &facts) {
        Ok(mut c) => {
            c.smoke = matches!(mode, Mode::Smoke(_));
            // The CLI's version is read again before every act: the app and the CLI may be updated apart.
            c.set_cli_probe(Box::new(move || version::caster_cli(&probe_env, exe.as_deref())));
            c.app_exe = std::env::current_exe().ok();
            // Every CLI call reads the user config this app runs on (§11.5).
            let config = c.cli_config();
            c.set_cli(Arc::new(
                caster_app::adopt::NativeCli::new(c.env.clone(), c.app_exe.clone()).with_config(config),
            ));
            Arc::new(c)
        }
        Err(e) => {
            append_log(&paths, "start", &e);
            eprintln!("caster-app: {}", e.message);
            return ExitCode::FAILURE;
        }
    };
    match mode {
        Mode::DumpIpc(file) => {
            let mut text = serde_json::to_string_pretty(&caster_app::reads::dump(&core)).unwrap_or_default();
            text.push('\n');
            write(&file, text.as_bytes())
        }
        _ => match caster_app::run(core.clone(), smoke_file(&mode)) {
            Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
            Err(e) => {
                core.log_error(
                    "run",
                    &caster_contracts::CasterError::new(caster_contracts::ErrorCode::Internal, e),
                );
                ExitCode::FAILURE
            }
        },
    }
}

/// The report file of `--smoke`.
fn smoke_file(mode: &Mode) -> Option<PathBuf> {
    match mode {
        Mode::Smoke(f) => Some(f.clone()),
        _ => None,
    }
}

/// Writes a dev mode's output file, creating its dir.
fn write(file: &std::path::Path, bytes: &[u8]) -> ExitCode {
    match caster_app::paths::write_atomic(file, bytes) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("caster-app: {}", e.message);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<OsString> {
        s.iter().map(OsString::from).collect()
    }

    #[test]
    fn app_arguments_parse() {
        let (m, o) = parse(&args(&["-C", "repo", "--project", "demo", "--data-dir", "d"])).unwrap();
        assert_eq!(m, Mode::Window);
        assert_eq!(o.project_dir, Some(PathBuf::from("repo")));
        assert_eq!(o.project_id.as_deref(), Some("demo"));
        let (m, _) = parse(&args(&["--dump-ipc", "out.json", "--data-dir", "d"])).unwrap();
        assert_eq!(m, Mode::DumpIpc(PathBuf::from("out.json")));
        let (_, o) = parse(&args(&[
            "--dump-ipc",
            "out.json",
            "--feed-from",
            "feed.jsonl",
            "--data-dir",
            "d",
        ]))
        .unwrap();
        assert_eq!(o.feed_from, Some(PathBuf::from("feed.jsonl")));
        assert!(
            parse(&args(&["--dump-ipc", "out.json"])).is_err(),
            "dev modes need --data-dir"
        );
        assert!(parse(&args(&["--write-ipc"])).is_err());
        assert!(parse(&args(&["--smoke-everything"])).is_err());
        let (m, _) = parse(&args(&["--check-launch", "--data-dir", "d"])).unwrap();
        assert_eq!(m, Mode::CheckLaunch);
        assert!(parse(&args(&["--check-launch"])).is_err(), "it needs --data-dir too");
        let (m, _) = parse(&args(&["--smoke", "r.json", "--data-dir", "d"])).unwrap();
        assert_eq!(m, Mode::Smoke(PathBuf::from("r.json")));
        assert!(
            parse(&args(&["--smoke", "r.json"])).is_err(),
            "the smoke needs --data-dir"
        );
        let (_, o) = parse(&args(&["--hidden"])).unwrap();
        assert!(o.hidden);
        let (_, o) = parse(&args(&["--smoke", "r.json", "--data-dir", "d", "--measure-tray"])).unwrap();
        assert!(o.measure_tray);
        assert!(parse(&args(&["--measure-tray"])).is_err());
    }
}
