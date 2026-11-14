//! `spawn_detached`: a child that outlives the process that started it.
//!
//! The test runs this test binary twice more. The parent is this binary running only
//! `detached_parent_helper`, which starts the child detached and exits at once; the child is this binary running
//! only `detached_sleeper_helper`, which waits, then writes a marker. The helpers find their work in an extra
//! command-line filter (`@caster-detach-…=<dir>`) that matches no test name; in a normal run they have none and
//! return at once.

use caster_io::proc::{RunOpts, pid_alive, spawn_detached};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const PARENT: &str = "detached_parent_helper";
const SLEEPER: &str = "detached_sleeper_helper";
const PARENT_ARG: &str = "@caster-detach-parent=";
const SLEEPER_ARG: &str = "@caster-detach-sleeper=";
/// How long the child outlives its parent before writing its marker.
const CHILD_SLEEP: Duration = Duration::from_secs(3);

fn helper_dir(prefix: &str) -> Option<PathBuf> {
    std::env::args().find_map(|a| a.strip_prefix(prefix).map(PathBuf::from))
}

#[test]
fn detached_parent_helper() {
    let Some(dir) = helper_dir(PARENT_ARG) else {
        return;
    };
    let exe = std::env::current_exe().unwrap();
    let marker = format!("{SLEEPER_ARG}{}", dir.display());
    let pid = spawn_detached(
        &exe.to_string_lossy(),
        &[SLEEPER, "--exact", "--nocapture", "--test-threads=1", &marker],
        &RunOpts::default(),
        &dir.join("child.log"),
    )
    .unwrap();
    fs::write(dir.join("child.pid"), pid.to_string()).unwrap();
}

#[test]
fn detached_sleeper_helper() {
    let Some(dir) = helper_dir(SLEEPER_ARG) else {
        return;
    };
    std::thread::sleep(CHILD_SLEEP);
    // Written aside and renamed, so the marker never shows up empty.
    fs::write(dir.join("child.done.tmp"), std::process::id().to_string()).unwrap();
    fs::rename(dir.join("child.done.tmp"), dir.join("child.done")).unwrap();
}

#[test]
fn io_detached_child_outlives_its_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let exe = std::env::current_exe().unwrap();
    // The parent's output goes to a file, not a pipe: on Windows a detached child inherits the inheritable
    // handles of the process that starts it, and a pipe would stay open until the child ends.
    let parent_log = fs::File::create(dir.join("parent.log")).unwrap();
    let status = Command::new(&exe)
        .args([PARENT, "--exact", "--nocapture", "--test-threads=1"])
        .arg(format!("{PARENT_ARG}{}", dir.display()))
        .stdout(parent_log.try_clone().unwrap())
        .stderr(parent_log)
        .status()
        .unwrap();
    assert!(
        status.success(),
        "the parent failed:\n{}",
        fs::read_to_string(dir.join("parent.log")).unwrap_or_default()
    );
    let pid: u32 = fs::read_to_string(dir.join("child.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(!dir.join("child.done").exists(), "the child is still sleeping");
    assert!(pid_alive(pid), "the child is alive after its parent exited");

    let started = Instant::now();
    while !dir.join("child.done").exists() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the child never finished; its log:\n{}",
            fs::read_to_string(dir.join("child.log")).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(fs::read_to_string(dir.join("child.done")).unwrap(), pid.to_string());
    let log = fs::read_to_string(dir.join("child.log")).unwrap();
    assert!(log.contains(SLEEPER), "the child's output went to its log:\n{log}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while pid_alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!pid_alive(pid), "the child ended");
}

#[test]
fn io_detached_stdin_and_missing_program() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("logs").join("run.log");
    let o = RunOpts {
        stdin: Some(b"input\n".to_vec()),
        ..RunOpts::default()
    };
    let e = spawn_detached("caster-no-such-program-xyz", &[], &o, &log).unwrap_err();
    assert_eq!(e.code, caster_contracts::ErrorCode::Io);
    assert_eq!(
        names(log.parent().unwrap()),
        ["run.log"],
        "no stdin file is left behind"
    );
}

#[test]
fn io_detached_stdin_reaches_the_child_and_leaves_no_file() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("run.log");
    let o = RunOpts {
        stdin: Some(b"first line\nsecond\n".to_vec()),
        ..RunOpts::default()
    };
    let program = if cfg!(windows) { "findstr" } else { "grep" };
    spawn_detached(program, &["line"], &o, &log).unwrap();
    let started = Instant::now();
    while !fs::read_to_string(&log).unwrap_or_default().contains("first line") {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the child never read its stdin; its log:\n{}",
            fs::read_to_string(&log).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    while names(tmp.path()) != ["run.log"] {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the stdin file stayed: {:?}",
            names(tmp.path())
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!fs::read_to_string(&log).unwrap().contains("second"));
}

/// The sorted file names in a directory.
fn names(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// The log handle a detached child gets is writable, not append-only: Git's `sh` on Windows writes through it
/// (also through a dup of it), and what was in the log before stays.
#[test]
fn io_detached_log_handle_is_writable_by_sh() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("run.log");
    fs::write(&log, "old line\n").unwrap();
    let script = "echo out-line; echo err-line >&2; exec 3>&1; echo dup-line >&3; echo done-line";
    spawn_detached("sh", &["-c", script], &RunOpts::default(), &log).unwrap();
    let started = Instant::now();
    loop {
        let text = fs::read_to_string(&log).unwrap_or_default();
        if text.contains("done-line") {
            for line in ["old line", "out-line", "err-line", "dup-line"] {
                assert!(text.contains(line), "`{line}` missing from the log:\n{text}");
            }
            assert!(
                text.starts_with("old line\n"),
                "the old content was overwritten:\n{text}"
            );
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "sh never finished writing; its log:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}
