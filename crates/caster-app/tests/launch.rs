//! The launch handshake end to end (docs/design/app.md §3.12, §4.1): the launcher's own code
//! (`caster::start_app`, which `caster app` runs) starts the real `caster-app` binary detached, in its
//! `--check-launch` mode (the handshake and the startup checks, then exit: no window), over real pipes, with the
//! parent check read from the OS. The launcher must run as a `caster` binary the app finds on PATH, so this test
//! binary is linked or copied into a scratch dir as `caster`, with its arguments in a file beside it, and run again
//! with only the launcher's half selected.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const APP: &str = env!("CARGO_BIN_EXE_caster-app");
/// Beside the copy run as `caster` only: the app's data dir and user config, one per line.
const ARGS_FILE: &str = "launch-args.txt";

/// The launcher's half, run by the copy named `caster`; a no-op in a normal test run (no args file beside it).
#[test]
fn launcher_half_when_run_as_caster() {
    let me = std::env::current_exe().unwrap();
    let Ok(text) = std::fs::read_to_string(me.with_file_name(ARGS_FILE)) else {
        return;
    };
    let mut lines = text.lines();
    let (data, user) = (lines.next().unwrap(), lines.next().unwrap());
    let args: Vec<OsString> = ["--check-launch", "--data-dir", data, "--user-config", user]
        .iter()
        .map(OsString::from)
        .collect();
    let echo = caster::start_app(Path::new(APP), &args, true, Duration::from_secs(30)).expect("the app starts");
    println!("ECHO:{echo:?}");
}

/// Runs the launcher's half as `caster` (alone on PATH) with `user` as the app's user config.
fn launch_as_caster(caster: &Path, data: &Path, user: &Path) -> String {
    let bin = caster.parent().unwrap();
    let args = format!("{}\n{}\n", data.display(), user.display());
    std::fs::write(bin.join(ARGS_FILE), args).unwrap();
    let out = Command::new(caster)
        .args([
            "launcher_half_when_run_as_caster",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("PATH", bin)
        .stdin(Stdio::null())
        .output()
        .expect("the copy runs");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{text}\n{}", String::from_utf8_lossy(&out.stderr));
    text
}

#[test]
fn caster_app_launch_handshake_runs_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let caster: PathBuf = bin.join(format!("caster{}", std::env::consts::EXE_SUFFIX));
    let me = std::env::current_exe().unwrap();
    if std::fs::hard_link(&me, &caster).is_err() {
        std::fs::copy(&me, &caster).expect("copy this test binary as caster");
    }
    let data = tmp.path().join("data");
    let good = tmp.path().join("config.toml");
    std::fs::write(&good, "schema = 1\n").unwrap();

    // The app reads the line, finds its parent is the `caster` on PATH, passes its startup checks and echoes the
    // nonce as accepted.
    let out = launch_as_caster(&caster, &data, &good);
    assert!(out.contains("ECHO:Confirmed { accepted: true }"), "{out}");
    assert!(!data.exists(), "a launch that starts writes nothing");

    // A user config that does not load: the app still starts, on the launcher, which shows the error (§11.1);
    // app.log under the data dir names it.
    let bad = tmp.path().join("bad.toml");
    std::fs::write(&bad, "[[[bad").unwrap();
    let out = launch_as_caster(&caster, &data, &bad);
    assert!(out.contains("ECHO:Confirmed { accepted: true }"), "{out}");
    let log = std::fs::read_to_string(data.join("app.log")).expect("app.log");
    assert!(log.contains(" start "), "{log}");
}

#[test]
fn dump_ipc_real_binary_includes_diagnostics_and_trace() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let user = tmp.path().join("config.toml");
    let dump = tmp.path().join("dump.json");
    std::fs::write(&user, "schema = 1\n").unwrap();
    let out = Command::new(APP)
        .arg("--dump-ipc")
        .arg(&dump)
        .arg("--data-dir")
        .arg(&data)
        .arg("--user-config")
        .arg(&user)
        .output()
        .expect("caster-app --dump-ipc runs");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let dump: serde_json::Value = serde_json::from_slice(&std::fs::read(&dump).unwrap()).expect("the dump is JSON");
    assert!(dump["diagnostics_get"].is_object());
    assert!(
        dump["diagnostics_get"]["trace"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| { e["command"] == "app_info" && e["ok"] == true })
    );
}
