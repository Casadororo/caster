//! Keep-awake (docs/design/specialists.md §8): while a night job is queued or running, the engine holds the operating
//! system's request that the machine not sleep, through a child process, with no dependency and no `unsafe`:
//!
//! - **Windows**: `powershell -NoProfile -NonInteractive -EncodedCommand <WINDOWS_SCRIPT>`. The fixed script calls
//!   `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` through `Add-Type` and waits on its stdin; the
//!   request lasts while its thread does, so the holder's end releases it. The script goes encoded (UTF-16LE in
//!   base64) so no quoting of the command line can change it.
//! - **macOS**: `caffeinate -i -w <engine pid>`: idle sleep is held until the holder is killed or the engine ends.
//! - **Linux**: `systemd-inhibit --what=idle:sleep --mode=block ... cat`: `cat` waits on stdin.
//! - Elsewhere, nothing: the night job runs without the request.
//!
//! The holder is fixed text with no data in it: it reads no file and no variable of its own, and contacts nothing
//! (CAP005, CAP008). It runs with no window (`caster_io::proc::hide_window`) and its stdout and stderr discarded. Its
//! stdin is a pipe the engine holds: a release closes the pipe (the Windows script and `cat` end at its end), then
//! kills the holder with its tree if it is still there; an engine that dies closes the pipe too. Best effort: a holder that cannot
//! start, or that ends on its own while it is wanted, is noted once, and no other is tried in this engine run.

use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

/// The Windows holder's script: the request that the system not sleep (`ES_CONTINUOUS | ES_SYSTEM_REQUIRED`,
/// `0x80000001`) on its own thread, then a wait for the end of its stdin. It stops at the first error, so a request
/// that cannot be made ends the holder.
pub const WINDOWS_SCRIPT: &str = "$ErrorActionPreference = 'Stop'\n\
$k = Add-Type -Name Awake -Namespace CasterEngine -PassThru -MemberDefinition \
'[DllImport(\"kernel32.dll\")] public static extern uint SetThreadExecutionState(uint flags);'\n\
[void]$k::SetThreadExecutionState([uint32]2147483649)\n\
[void][Console]::In.ReadToEnd()\n";

/// How long a release waits for the holder to end on its closed stdin before it kills it.
const RELEASE_WAIT: Duration = Duration::from_secs(1);

/// The program that holds the request.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Holder {
    /// This system's holder (module docs).
    System,
    /// Another program, for tests: it holds while it runs.
    Program { program: String, args: Vec<String> },
    /// None.
    Off,
}

/// The keep-awake holder of one engine run (module docs).
#[derive(Debug)]
pub struct Awake {
    holder: Holder,
    /// The holder while it runs, with the write end of its stdin.
    child: Option<(Child, Option<ChildStdin>)>,
    /// A holder could not start, or ended on its own while wanted: none is tried again in this run.
    broken: bool,
}

impl Awake {
    /// This system's holder (module docs).
    pub fn system() -> Self {
        Self::with(Holder::System)
    }

    /// `program` with `args` as the holder (a test's), started and released as this system's would be.
    pub fn program(program: &str, args: &[&str]) -> Self {
        Self::with(Holder::Program {
            program: program.to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
        })
    }

    /// No holder.
    pub fn off() -> Self {
        Self::with(Holder::Off)
    }

    fn with(holder: Holder) -> Self {
        Self {
            holder,
            child: None,
            broken: false,
        }
    }

    /// The holder's pid while it runs.
    pub fn pid(&mut self) -> Option<u32> {
        self.reap();
        self.child.as_ref().map(|(c, _)| c.id())
    }

    /// Holds the request while `want`, else releases it. Returns a note to log when the holder could not start or
    /// ended on its own (once per engine run).
    pub fn hold(&mut self, want: bool, engine_pid: u32) -> Option<String> {
        let ended = self.reap();
        if !want {
            self.release();
            return None;
        }
        if let Some(how) = ended {
            self.broken = true;
            return Some(format!(
                "keep-awake: the holder ended on its own ({how}); the night job goes on without it"
            ));
        }
        if self.child.is_some() || self.broken {
            return None;
        }
        let Some((program, args)) = self.command(engine_pid) else {
            if self.holder == Holder::System {
                self.broken = true;
                return Some("keep-awake: this system has no holder; the night job goes on without it".into());
            }
            return None;
        };
        let mut cmd = Command::new(&program);
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        caster_io::proc::hide_window(&mut cmd);
        // On Unix the holder leads its own process group, so a release kills its tree (`systemd-inhibit` and `cat`).
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        match cmd.spawn() {
            Ok(mut child) => {
                let stdin = child.stdin.take();
                self.child = Some((child, stdin));
                None
            }
            Err(e) => {
                self.broken = true;
                Some(format!(
                    "keep-awake: {program} could not start ({}); the night job goes on without it",
                    e.kind()
                ))
            }
        }
    }

    /// Releases the request: the holder's stdin closed, then the holder killed with its tree when it has not ended
    /// within [`RELEASE_WAIT`], and reaped.
    pub fn release(&mut self) {
        let Some((mut child, stdin)) = self.child.take() else {
            return;
        };
        drop(stdin);
        let deadline = Instant::now() + RELEASE_WAIT;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                _ => break,
            }
        }
        // Still this engine's child (not reaped), so its pid is its own.
        caster_claude::headless::kill_tree(child.id());
        let _ = child.kill();
        let _ = child.wait();
    }

    /// Forgets a holder that ended: how it ended, when it did.
    fn reap(&mut self) -> Option<String> {
        let (child, _) = self.child.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => {
                self.child = None;
                Some(match status.code() {
                    Some(code) => format!("exit {code}"),
                    None => "killed".to_string(),
                })
            }
            _ => None,
        }
    }

    /// The program and arguments of the holder.
    fn command(&self, engine_pid: u32) -> Option<(String, Vec<String>)> {
        match &self.holder {
            Holder::Program { program, args } => Some((program.clone(), args.clone())),
            Holder::Off => None,
            Holder::System => system_command(engine_pid),
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        self.release();
    }
}

/// This system's holder (module docs), or `None` where there is none.
fn system_command(engine_pid: u32) -> Option<(String, Vec<String>)> {
    let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    if cfg!(windows) {
        let mut args = words(&["-NoProfile", "-NonInteractive", "-EncodedCommand"]);
        args.push(encoded_command(WINDOWS_SCRIPT));
        Some(("powershell".into(), args))
    } else if cfg!(target_os = "macos") {
        let mut args = words(&["-i", "-w"]);
        args.push(engine_pid.to_string());
        Some(("caffeinate".into(), args))
    } else if cfg!(target_os = "linux") {
        let args = words(&[
            "--what=idle:sleep",
            "--who=caster",
            "--why=a night job is queued or running",
            "--mode=block",
            "cat",
        ]);
        Some(("systemd-inhibit".into(), args))
    } else {
        None
    }
}

/// PowerShell's `-EncodedCommand` form of `script`: its UTF-16LE bytes in standard base64.
pub fn encoded_command(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&bytes)
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_awake_encodes_its_script_as_utf16_base64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Many hands"), "TWFueSBoYW5kcw==");
        // PowerShell's own `[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes('ab'))`.
        assert_eq!(encoded_command("ab"), "YQBiAA==");
        // The script is fixed text: the request, the wait on stdin, and nothing read or sent.
        let s = WINDOWS_SCRIPT;
        assert!(s.contains("SetThreadExecutionState([uint32]2147483649)"), "{s}");
        assert_eq!(2_147_483_649_u32, 0x8000_0001, "ES_CONTINUOUS | ES_SYSTEM_REQUIRED");
        assert!(s.contains("[Console]::In.ReadToEnd()"), "{s}");
        for absent in ["$env:", "Get-Content", "Invoke-", "Net.", "Start-Process"] {
            assert!(!s.contains(absent), "{absent} in {s}");
        }
        let encoded = encoded_command(s);
        assert!(
            encoded
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        );
    }

    #[test]
    fn keep_awake_holder_off_starts_nothing() {
        let mut a = Awake::off();
        assert_eq!(a.hold(true, 1), None);
        assert_eq!(a.pid(), None);
        a.release();
    }

    /// Waits up to `secs` for `ok`.
    fn wait(secs: u64, ok: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            if ok() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        ok()
    }

    #[test]
    fn keep_awake_release_kills_a_holder_deaf_to_its_stdin() {
        // A holder that never reads its stdin: the release kills it (and the `sleep` it started) after its wait.
        let mut a = Awake::program("sh", &["-c", "sleep 60"]);
        assert_eq!(a.hold(true, std::process::id()), None);
        let pid = a.pid().expect("the holder runs");
        assert!(caster_io::proc::pid_alive(pid));
        let started = Instant::now();
        assert_eq!(a.hold(false, std::process::id()), None);
        assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
        assert_eq!(a.pid(), None);
        assert!(
            wait(10, || !caster_io::proc::pid_alive(pid)),
            "the holder {pid} still runs"
        );
    }

    #[test]
    fn keep_awake_holder_that_ends_is_noted_once_and_not_restarted() {
        let mut a = Awake::program("sh", &["-c", "exit 3"]);
        assert_eq!(a.hold(true, std::process::id()), None);
        let deadline = Instant::now() + Duration::from_secs(10);
        while a.child.as_mut().is_some_and(|(c, _)| matches!(c.try_wait(), Ok(None))) {
            assert!(Instant::now() < deadline, "the holder did not end");
            std::thread::sleep(Duration::from_millis(50));
        }
        let note = a.hold(true, std::process::id()).expect("noted");
        assert!(
            note.starts_with("keep-awake: the holder ended on its own (exit 3)"),
            "{note}"
        );
        // Once: no other holder in this run, and no other note.
        assert_eq!(a.hold(true, std::process::id()), None);
        assert_eq!(a.pid(), None);
        // A program that cannot start: noted once too.
        let mut b = Awake::program("caster-no-such-holder", &[]);
        let note = b.hold(true, std::process::id()).expect("noted");
        assert!(
            note.starts_with("keep-awake: caster-no-such-holder could not start"),
            "{note}"
        );
        assert_eq!(b.hold(true, std::process::id()), None);
    }
}
