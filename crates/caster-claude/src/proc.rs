//! This crate's own process helper (architecture §2: caster-claude does not depend on caster-io): no console
//! window, stdin closed, stdout and stderr piped (so nothing reaches an inherited terminal), and a timeout.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long the outputs are still read after the child exited. A child that starts a background process (as
/// `claude --bg` does) may leave its pipes open in that process; the read stops waiting for them after this.
const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(2);

/// What a finished child left.
#[derive(Debug, Clone, Default)]
pub(crate) struct Finished {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Finished {
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// The first non-empty line of stderr, else of stdout, else `failed`; at most 200 characters.
    pub fn first_error_line(&self) -> String {
        let pick = |b: &[u8]| {
            String::from_utf8_lossy(b)
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|l| crate::util::one_line(l, 200))
        };
        pick(&self.stderr)
            .or_else(|| pick(&self.stdout))
            .unwrap_or_else(|| "failed".to_string())
    }
}

/// Why a child gave no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunError {
    /// The program could not be started (not found, not executable).
    Spawn,
    /// It ran past the timeout and was killed.
    Timeout,
}

/// Hides the console window a child would open on Windows.
pub(crate) fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Which pipe a chunk came from.
#[derive(Clone, Copy)]
enum Pipe {
    Out,
    Err,
}

/// Reads one pipe on a thread, sending chunks and then `None` at its end.
fn reader(mut r: impl Read + Send + 'static, pipe: Pipe, tx: mpsc::Sender<(Pipe, Option<Vec<u8>>)>) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send((pipe, Some(buf[..n].to_vec()))).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = tx.send((pipe, None));
    });
}

/// Runs `cmd` to completion with stdin closed and both outputs piped, killing it after `timeout`.
pub(crate) fn run(mut cmd: Command, timeout: Duration) -> Result<Finished, RunError> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    hide_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|_| RunError::Spawn)?;
    let (tx, rx) = mpsc::channel();
    let mut open = 0;
    if let Some(o) = child.stdout.take() {
        reader(o, Pipe::Out, tx.clone());
        open += 1;
    }
    if let Some(e) = child.stderr.take() {
        reader(e, Pipe::Err, tx.clone());
        open += 1;
    }
    drop(tx);

    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut take = |(pipe, chunk): (Pipe, Option<Vec<u8>>), open: &mut i32| match (pipe, chunk) {
        (Pipe::Out, Some(c)) => stdout.extend_from_slice(&c),
        (Pipe::Err, Some(c)) => stderr.extend_from_slice(&c),
        (_, None) => *open -= 1,
    };
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if start.elapsed() >= timeout => break None,
            Ok(None) => {}
            Err(_) => break None,
        }
        // Drain while waiting, so a child that writes more than a pipe buffer is never blocked on it.
        if let Ok(msg) = rx.recv_timeout(Duration::from_millis(15)) {
            take(msg, &mut open);
        }
    };
    let Some(status) = status else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(RunError::Timeout);
    };
    let deadline = Instant::now() + DRAIN_AFTER_EXIT;
    while open > 0 {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(msg) => take(msg, &mut open),
            Err(_) => break,
        }
    }
    Ok(Finished {
        success: status.success(),
        code: status.code(),
        stdout,
        stderr,
    })
}

/// Starts the child in a process group of its own on Unix (the group's ID is the child's PID), so [`kill_tree`]
/// kills the group: every process the child started that did not leave it. Windows needs nothing: `taskkill /T`
/// follows the parent links.
pub(crate) fn own_process_group(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

/// Kills a child and, best effort, the processes it started: on Windows its tree (`taskkill /T /F`), on Unix its
/// process group, which [`own_process_group`] gave it.
pub(crate) fn kill_tree(child: &mut std::process::Child) {
    kill_pid_tree(child.id());
    let _ = child.kill();
}

/// [`kill_tree`] by pid, for a process this one did not start (a step an earlier engine started, docs/design/
/// engine.md §8): its tree on Windows, its process group on Unix.
pub(crate) fn kill_pid_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    let pid = pid.to_string();
    #[cfg(windows)]
    let tree = ("taskkill", ["/PID".to_string(), pid, "/T".into(), "/F".into()]);
    #[cfg(not(windows))]
    let tree = (
        "kill",
        ["-s".to_string(), "KILL".into(), "--".into(), format!("-{pid}")],
    );
    let mut cmd = Command::new(tree.0);
    cmd.args(&tree.1)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_window(&mut cmd);
    if let Ok(mut killer) = cmd.spawn() {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match killer.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        let _ = killer.kill();
        let _ = killer.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_proc_missing_program_is_a_spawn_error() {
        let cmd = Command::new("caster-claude-no-such-program-for-tests");
        assert_eq!(run(cmd, Duration::from_secs(5)).unwrap_err(), RunError::Spawn);
    }
}
