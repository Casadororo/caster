//! Running processes: no console window, UTF-8 decoded lossily, timeouts, a cleared environment for engine steps,
//! and detached children.

use crate::err;
use caster_contracts::{CasterError, ErrorCode};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// How a child process runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunOpts {
    pub cwd: Option<PathBuf>,
    pub timeout: Option<Duration>,
    pub env: EnvPolicy,
    /// Bytes written to the child's stdin, which is then closed.
    pub stdin: Option<Vec<u8>>,
}

/// The child's environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EnvPolicy {
    /// This process's environment.
    #[default]
    Inherit,
    /// This process's environment without `remove`, plus `set`.
    Overlay {
        set: Vec<(String, String)>,
        remove: Vec<String>,
    },
    /// Only the variables named in `keep` (when present), plus `set` (architecture §12.2).
    ///
    /// `keep` passes this process's own values through. A caller that holds `EnvFacts` can instead resolve the
    /// values there and put them in `set`, which tests control (architecture §2).
    Clear {
        keep: Vec<String>,
        set: Vec<(String, String)>,
    },
}

/// A finished child.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// The exit code; `None` when the child was killed (or timed out).
    pub code: Option<i32>,
    /// Decoded lossily as UTF-8.
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl Output {
    /// Exit code 0 within the timeout.
    pub fn success(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
}

/// How long the output pipes may stay open after a timed-out child is killed (a grandchild may still hold them).
const PIPE_GRACE: Duration = Duration::from_secs(2);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(windows)]
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
#[cfg(windows)]
const ERROR_ACCESS_DENIED: i32 = 5;

/// Runs a program to completion.
///
/// A nonzero exit is not an error: the caller reads [`Output::code`]. The error cases are a program that cannot
/// be started (`IO`) and a working directory that does not exist (`IO`). With a timeout, the child (and, best
/// effort, its own children) is killed at the deadline and the output read so far is returned with `timed_out`.
pub fn run(program: &str, args: &[&str], o: &RunOpts) -> Result<Output, CasterError> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    if let Some(dir) = &o.cwd {
        if !dir.is_dir() {
            return Err(CasterError::new(
                ErrorCode::Io,
                format!("cannot start {program}: no directory {}", dir.display()),
            ));
        }
        cmd.current_dir(dir);
    }
    apply_env(&mut cmd, &o.env);
    execute(cmd, program, o.stdin.as_deref(), o.timeout)
}

/// Runs a program to completion as the root of a process tree that dies with it (a proof instrument, docs/design/
/// specialists.md §7.3 step 6), its stdout and stderr written to `log` (created or truncated) instead of captured:
/// the [`Output`] has no text. Its stdin is the null device; `o.stdin` is `USAGE`.
///
/// On Unix the child leads a process group of its own, killed whole at the timeout and again once the child has
/// ended, so a process it left running ends with it. On Windows its tree is killed at the timeout (`taskkill /T
/// /F`, while the child is not yet reaped, so its pid is still its own); a process that left the tree, or one still
/// running when the child ends on its own, survives: that needs a Job Object, which safe Rust does not offer.
/// Errors as [`run`]'s, and `IO` when `log` cannot be written.
pub fn run_tree(program: &Path, args: &[String], o: &RunOpts, log: &Path) -> Result<Output, CasterError> {
    run_tree_noting(program, args, o, log, &mut |_| {})
}

/// [`run_tree`], telling `started` the child's pid once it runs, before it is waited for: a caller that may itself
/// be killed records it, so whoever finds the caller gone can kill the tree (the engine's proof worker writes it
/// where a restarted worker and the engine look).
pub fn run_tree_noting(
    program: &Path,
    args: &[String],
    o: &RunOpts,
    log: &Path,
    started: &mut dyn FnMut(u32),
) -> Result<Output, CasterError> {
    let what = program.to_string_lossy();
    if o.stdin.is_some() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("{what}: a process tree run takes no stdin"),
        ));
    }
    if let Some(dir) = &o.cwd
        && !dir.is_dir()
    {
        return Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot start {what}: no directory {}", dir.display()),
        ));
    }
    let out = File::create(log).map_err(|e| err::io("cannot write", log, &e))?;
    let errs = out.try_clone().map_err(|e| err::io("cannot write", log, &e))?;
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(out).stderr(errs);
    if let Some(dir) = &o.cwd {
        cmd.current_dir(dir);
    }
    apply_env(&mut cmd, &o.env);
    hide_window(&mut cmd);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let spawned = cmd.spawn();
    // Closes this process's copies of the log handles.
    drop(cmd);
    let mut child = spawned.map_err(|e| spawn_error(&what, &e))?;
    let pid = child.id();
    started(pid);
    let waited = wait_tree(&mut child, o.timeout);
    // A member of the group still running ends now. While one is left the group's ID stays taken; when none is,
    // the ID is free again only after the reap just done, and a new group would have to take it in between.
    #[cfg(unix)]
    kill_group(pid);
    #[cfg(not(unix))]
    let _ = pid;
    let (status, timed_out) = waited?;
    Ok(Output {
        code: if timed_out { None } else { status.and_then(|s| s.code()) },
        stdout: String::new(),
        stderr: String::new(),
        timed_out,
    })
}

/// Waits for [`run_tree`]'s child, killing its tree at the deadline. Returns its status (none when killed) and
/// whether it timed out. When it cannot be waited for, its tree is killed before the error returns.
fn wait_tree(child: &mut Child, timeout: Option<Duration>) -> Result<(Option<ExitStatus>, bool), CasterError> {
    let failed = |child: &mut Child, e: std::io::Error| {
        #[cfg(unix)]
        kill_group(child.id());
        kill_tree(child);
        let _ = child.wait();
        CasterError::new(ErrorCode::Io, format!("cannot wait for a child: {}", err::kind(&e)))
    };
    let Some(timeout) = timeout else {
        return match child.wait() {
            Ok(s) => Ok((Some(s), false)),
            Err(e) => Err(failed(child, e)),
        };
    };
    let deadline = Instant::now() + timeout;
    let mut nap = Duration::from_millis(1);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok((Some(status), false)),
            Ok(None) => {}
            Err(e) => return Err(failed(child, e)),
        }
        let now = Instant::now();
        if now >= deadline {
            #[cfg(unix)]
            kill_group(child.id());
            kill_tree(child);
            let _ = child.wait();
            return Ok((None, true));
        }
        thread::sleep(nap.min(deadline - now));
        nap = (nap * 2).min(Duration::from_millis(50));
    }
}

/// Kills the process group `pid` leads ([`run_tree`]'s child), best effort.
#[cfg(unix)]
fn kill_group(pid: u32) {
    let group = format!("-{pid}");
    let mut cmd = Command::new("kill");
    cmd.args(["-s", "KILL", "--", group.as_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut killer) = cmd.spawn() {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match killer.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => thread::sleep(Duration::from_millis(10)),
            }
        }
        let _ = killer.kill();
        let _ = killer.wait();
    }
}

/// The operating system and its build, for a proof receipt's fingerprint: `<name>; kernel <version>; <arch>`
/// (`Windows 11 Pro; kernel 26300; x86_64`), `unknown` for a part the system does not give. Read from the system,
/// no process started.
pub fn os_build() -> String {
    use sysinfo::System;
    let name = System::long_os_version().unwrap_or_else(|_| "unknown".into());
    let kernel = System::kernel_version().unwrap_or_else(|_| "unknown".into());
    format!("{name}; kernel {kernel}; {}", std::env::consts::ARCH)
}

/// Starts a program that outlives this process, with stdout and stderr appended to `log`, and returns its pid.
/// Unix: a process group of its own (`setpgid`, the part of `setsid` that safe Rust offers). Windows:
/// `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB`, retried without breakaway when the
/// job forbids it (V14). `CREATE_NO_WINDOW` gives the child a console of its own that has no window: the caller's
/// console (its Ctrl-C, its closing) does not reach it, and every console program it starts (a gate's `sh` and
/// what that runs, an engine's tools) shares that hidden console instead of opening a window of its own, which a
/// child without any console (`DETACHED_PROCESS`) makes each of them do.
///
/// On unix the child leads a background process group of this session: a terminal's Ctrl-C, the parent's exit
/// and a terminal hang-up (which signals the session leader and the foreground group only) do not reach it. Its
/// stdin is the null device unless `o.stdin` is set; those bytes are written to a new file next to the log, which
/// the child reads as its stdin and which is deleted as soon as the child holds it open, so they never outlive the
/// child on disk (on Windows the name can stay listed until the child closes the file). `o.timeout` does not
/// apply: nothing waits for a detached child.
///
/// On Windows the child also inherits every handle this process holds as inheritable, as with any child that
/// std starts: notably the pipes this process was given as stdout and stderr. A reader that waits for the end of
/// such a pipe (rather than for this process to exit) therefore waits for the child too. Narrowing the inherited
/// handles needs `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`, which safe Rust does not offer; this belongs to fact V14.
pub fn spawn_detached(program: &str, args: &[&str], o: &RunOpts, log: &Path) -> Result<u32, CasterError> {
    if let Some(dir) = &o.cwd
        && !dir.is_dir()
    {
        return Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot start {program}: no directory {}", dir.display()),
        ));
    }
    if let Some(parent) = log.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| err::io("cannot create", parent, &e))?;
    }
    let out = open_log(log).map_err(|e| err::io("cannot open", log, &e))?;
    let errs = out.try_clone().map_err(|e| err::io("cannot open", log, &e))?;
    let (stdin, stdin_path) = match &o.stdin {
        None => (Stdio::null(), None),
        Some(bytes) => {
            let (path, file) = stdin_file(log, bytes)?;
            (Stdio::from(file), Some(path))
        }
    };
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(stdin).stdout(out).stderr(errs);
    if let Some(dir) = &o.cwd {
        cmd.current_dir(dir);
    }
    apply_env(&mut cmd, &o.env);
    let spawned = spawn_detached_child(&mut cmd);
    // Closes this process's copies of the log and stdin handles.
    drop(cmd);
    // The child holds the stdin file open now, or never will: its name goes either way. A delete that fails is
    // retried once the child has ended.
    let leftover = stdin_path.filter(|p| fs::remove_file(p).is_err());
    let mut child = spawned.map_err(|e| spawn_error(program, &e))?;
    let pid = child.id();
    // Reap the child when it ends, so a long-lived caller collects no zombie; the thread dies with this process.
    thread::spawn(move || {
        let _ = child.wait();
        if let Some(p) = leftover {
            let _ = fs::remove_file(p);
        }
    });
    Ok(pid)
}

/// Opens a detached child's log for appending. Unix: `O_APPEND`. Windows: std's append mode grants
/// `FILE_APPEND_DATA` without `FILE_WRITE_DATA`, and Git's `sh` (an MSYS process) cannot write through such a
/// handle, so the file is opened for writing and positioned at its end instead.
fn open_log(log: &Path) -> std::io::Result<File> {
    #[cfg(windows)]
    {
        let mut f = OpenOptions::new().create(true).write(true).truncate(false).open(log)?;
        f.seek(SeekFrom::End(0))?;
        Ok(f)
    }
    #[cfg(not(windows))]
    {
        OpenOptions::new().create(true).append(true).open(log)
    }
}

/// Writes a detached child's stdin to a new file next to its log (`<log>.<pid>-<n>.stdin`, never one a running
/// child still reads) and returns the file rewound to its start.
fn stdin_file(log: &Path, bytes: &[u8]) -> Result<(PathBuf, File), CasterError> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let name = log.file_name().unwrap_or_default().to_string_lossy().into_owned();
    loop {
        let path = log.with_file_name(format!(
            "{name}.{}-{}.stdin",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = match OpenOptions::new().read(true).write(true).create_new(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(err::io("cannot write", &path, &e)),
        };
        if let Err(e) = file.write_all(bytes).and_then(|()| file.seek(SeekFrom::Start(0))) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(err::io("cannot write", &path, &e));
        }
        return Ok((path, file));
    }
}

#[cfg(windows)]
fn spawn_detached_child(cmd: &mut Command) -> std::io::Result<Child> {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
    match cmd.spawn() {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) => {
            // The job this process runs in forbids breakaway: the child stays in the job, but still outlives us.
            cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
            cmd.spawn()
        }
        other => other,
    }
}

#[cfg(unix)]
fn spawn_detached_child(cmd: &mut Command) -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
    cmd.spawn()
}

#[cfg(not(any(unix, windows)))]
fn spawn_detached_child(cmd: &mut Command) -> std::io::Result<Child> {
    cmd.spawn()
}

/// Whether a process with this pid is alive. A zombie (ended, not yet reaped) counts as dead. When the process
/// table cannot be read at all, the answer is `true`: callers use it to decide whether a lock or a run may be
/// taken over, and a wrong "dead" would take over a live one.
pub fn pid_alive(pid: u32) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    let Ok(mut sys) = System::new() else {
        return true;
    };
    let p = Pid::from_u32(pid);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), true, ProcessRefreshKind::nothing());
    match sys.process(p) {
        None => false,
        Some(proc) => !matches!(proc.status(), ProcessStatus::Zombie | ProcessStatus::Dead),
    }
}

/// The start time a process recorded at its spawn and its start time now may differ by this much (seconds), as
/// `caster-claude`'s process watch allows.
const START_SKEW_SECS: u64 = 2;

/// When a process started, in Unix seconds; `None` when it does not run (or is a zombie) or the process table
/// cannot be read. With the pid it tells one process from a later one that reuses the pid.
pub fn process_started(pid: u32) -> Option<u64> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};
    if pid == 0 {
        return None;
    }
    let mut sys = System::new().ok()?;
    let p = Pid::from_u32(pid);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), true, ProcessRefreshKind::nothing());
    let proc = sys.process(p)?;
    (!matches!(proc.status(), ProcessStatus::Zombie | ProcessStatus::Dead)).then(|| proc.start_time())
}

/// Whether `pid` runs and started at `started` (Unix seconds, within 2 s): the engine's check of a job's worker and
/// item (`caster-engine`'s `process_matches`), for readers below it. A start time of 0 never matches.
pub fn process_matches(pid: u32, started: u64) -> bool {
    started != 0 && process_started(pid).is_some_and(|at| at.abs_diff(started) <= START_SKEW_SECS)
}

/// The program names of agent hosts: a process below one of them runs for an agent, whatever its environment
/// says. `node` and `bun` count only when their command line names the agent's npm package.
const AGENT_HOSTS: &[&str] = &["claude", "claude-code", "codex", "kimi"];
const AGENT_PACKAGE_MARKS: &[&str] = &["claude-code", "@anthropic-ai", "@openai/codex"];

/// The first agent host among this process's ancestors (architecture §7.2), by program name; `None` when the
/// chain holds none or the process table cannot be read. A heuristic, not a boundary: a process whose parent
/// already exited has no visible chain, so owner acts stay a soft guarantee (R-OWN-02).
pub fn agent_ancestor() -> Option<String> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new().ok()?;
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let mut pid = Pid::from_u32(std::process::id());
    let mut seen = std::collections::HashSet::new();
    for _ in 0..64 {
        let parent = sys.process(pid)?.parent()?;
        if !seen.insert(parent) {
            return None;
        }
        let name = sys.process(parent)?.name().to_string_lossy().to_lowercase();
        let stem = name.strip_suffix(".exe").unwrap_or(&name).to_string();
        if AGENT_HOSTS.contains(&stem.as_str()) {
            return Some(stem);
        }
        if matches!(stem.as_str(), "node" | "bun") {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[parent]),
                false,
                ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
            );
            let cmd = sys.process(parent).map(|p| {
                p.cmd()
                    .iter()
                    .map(|a| a.to_string_lossy().to_lowercase())
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            if cmd.is_some_and(|c| AGENT_PACKAGE_MARKS.iter().any(|m| c.contains(m))) {
                return Some(stem);
            }
        }
        pid = parent;
    }
    None
}

/// Keeps a child from opening a console window on Windows; a no-op elsewhere.
pub fn hide_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Applies an environment policy to a command.
pub(crate) fn apply_env(cmd: &mut Command, env: &EnvPolicy) {
    match env {
        EnvPolicy::Inherit => {}
        EnvPolicy::Overlay { set, remove } => {
            for k in remove {
                cmd.env_remove(k);
            }
            for (k, v) in set {
                cmd.env(k, v);
            }
        }
        EnvPolicy::Clear { keep, set } => {
            let kept: Vec<(&String, OsString)> = keep.iter().filter_map(|k| inherited(k).map(|v| (k, v))).collect();
            cmd.env_clear();
            for (k, v) in kept {
                cmd.env(k, v);
            }
            for (k, v) in set {
                cmd.env(k, v);
            }
        }
    }
}

/// The value this process passes on for `name`, for [`EnvPolicy::Clear`]'s `keep` list: a filtered form of
/// inheriting, which passes the value through unread. No decision is taken on it.
fn inherited(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// Runs a prepared command to completion, with stdin fed from `stdin`, stdout and stderr captured, the window
/// hidden and an optional deadline. `what` names the program in errors.
pub(crate) fn execute(
    cmd: Command,
    what: &str,
    stdin: Option<&[u8]>,
    timeout: Option<Duration>,
) -> Result<Output, CasterError> {
    let (mut out, stdout) = execute_bytes(cmd, what, stdin, timeout)?;
    out.stdout = String::from_utf8_lossy(&stdout).into_owned();
    Ok(out)
}

/// [`execute`] with stdout kept as bytes (the returned [`Output`]'s `stdout` is empty): a binary blob.
pub(crate) fn execute_bytes(
    mut cmd: Command,
    what: &str,
    stdin: Option<&[u8]>,
    timeout: Option<Duration>,
) -> Result<(Output, Vec<u8>), CasterError> {
    hide_window(&mut cmd);
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let mut child = cmd.spawn().map_err(|e| spawn_error(what, &e))?;
    if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let bytes = bytes.to_vec();
        // A child that never reads its stdin must not block us: the writer is never joined.
        thread::spawn(move || {
            let _ = pipe.write_all(&bytes);
        });
    }
    let out = Reader::start(child.stdout.take());
    let errs = Reader::start(child.stderr.take());
    let (status, timed_out) = wait(&mut child, timeout)?;
    // Without a timeout the pipes are read to their end, as `Command::output` does. With one, a grandchild that
    // keeps them open is given until the deadline plus a short grace.
    let left = || timeout.map(|t| (started + t + PIPE_GRACE).saturating_duration_since(Instant::now()));
    let stdout = out.finish(left());
    let stderr = errs.finish(left());
    let out = Output {
        code: if timed_out { None } else { status.and_then(|s| s.code()) },
        stdout: String::new(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        timed_out,
    };
    Ok((out, stdout))
}

fn spawn_error(what: &str, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("cannot start {what}: {}", err::kind(e)))
}

/// Waits for the child, killing it at the deadline. Returns its status (none when killed) and whether it timed out.
fn wait(child: &mut Child, timeout: Option<Duration>) -> Result<(Option<ExitStatus>, bool), CasterError> {
    let failed =
        |e: std::io::Error| CasterError::new(ErrorCode::Io, format!("cannot wait for a child: {}", err::kind(&e)));
    let Some(timeout) = timeout else {
        return child.wait().map(|s| (Some(s), false)).map_err(failed);
    };
    let deadline = Instant::now() + timeout;
    let mut nap = Duration::from_millis(1);
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            return Ok((Some(status), false));
        }
        let now = Instant::now();
        if now >= deadline {
            kill_tree(child);
            let _ = child.wait();
            return Ok((None, true));
        }
        thread::sleep(nap.min(deadline - now));
        nap = (nap * 2).min(Duration::from_millis(50));
    }
}

/// Kills a child and, best effort, the processes it started.
fn kill_tree(child: &mut Child) {
    let pid = child.id().to_string();
    #[cfg(windows)]
    let tree = ("taskkill", vec!["/PID", pid.as_str(), "/T", "/F"]);
    #[cfg(not(windows))]
    let tree = ("pkill", vec!["-KILL", "-P", pid.as_str()]);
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
                Ok(None) => thread::sleep(Duration::from_millis(10)),
            }
        }
        let _ = killer.kill();
    }
    let _ = child.kill();
}

/// A pipe drained on its own thread, so a full stdout cannot block a child that is also writing stderr.
struct Reader {
    done: mpsc::Receiver<()>,
    buf: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
}

impl Reader {
    fn start<R: Read + Send + 'static>(pipe: Option<R>) -> Self {
        let (tx, done) = mpsc::channel();
        let buf = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = buf.clone();
        thread::spawn(move || {
            if let Some(mut pipe) = pipe {
                let mut chunk = [0u8; 8192];
                loop {
                    match pipe.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => sink
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .extend_from_slice(&chunk[..n]),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
            }
            let _ = tx.send(());
        });
        Self { done, buf }
    }

    /// The bytes read: all of them when `limit` is `None`, else those read by the time the limit passes.
    fn finish(self, limit: Option<Duration>) -> Vec<u8> {
        match limit {
            None => {
                let _ = self.done.recv();
            }
            Some(d) => {
                let _ = self.done.recv_timeout(d);
            }
        }
        std::mem::take(&mut *self.buf.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shell command line for the platform's own shell.
    fn shell(script: &str) -> (String, Vec<String>) {
        if cfg!(windows) {
            let cmd = which::which("cmd").expect("cmd.exe");
            (cmd.to_string_lossy().into_owned(), vec!["/C".into(), script.into()])
        } else {
            ("/bin/sh".into(), vec!["-c".into(), script.into()])
        }
    }

    fn run_shell(script: &str, o: &RunOpts) -> Output {
        let (prog, args) = shell(script);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run(&prog, &args, o).unwrap()
    }

    /// Prints the environment: `cmd /C set` or `env`, resolved before any environment is cleared.
    fn env_dump(o: &RunOpts) -> Output {
        if cfg!(windows) {
            run_shell("set", o)
        } else {
            let env = which::which("env").expect("env");
            run(&env.to_string_lossy(), &[], o).unwrap()
        }
    }

    #[test]
    fn io_run_captures_output_and_exit_code() {
        let out = run_shell("echo out&& echo err 1>&2&& exit 3", &RunOpts::default());
        assert_eq!(out.code, Some(3));
        assert!(!out.success());
        assert_eq!(out.stdout.trim(), "out");
        assert_eq!(out.stderr.trim(), "err");
    }

    #[test]
    fn io_run_feeds_stdin() {
        let o = RunOpts {
            stdin: Some(b"first line\nsecond\n".to_vec()),
            ..RunOpts::default()
        };
        let out = run_shell(if cfg!(windows) { "findstr line" } else { "grep line" }, &o);
        assert!(out.success(), "{out:?}");
        assert_eq!(out.stdout.trim(), "first line");
    }

    #[test]
    fn io_run_decodes_output_lossily() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("bytes.txt");
        std::fs::write(&file, b"caf\xff ok\n").unwrap();
        let o = RunOpts {
            cwd: Some(tmp.path().to_path_buf()),
            ..RunOpts::default()
        };
        let out = run_shell(
            if cfg!(windows) {
                "type bytes.txt"
            } else {
                "cat bytes.txt"
            },
            &o,
        );
        assert!(out.success(), "{out:?}");
        assert!(out.stdout.contains("caf\u{fffd} ok"), "{:?}", out.stdout);
    }

    #[test]
    fn io_run_times_out_and_kills() {
        let o = RunOpts {
            timeout: Some(Duration::from_millis(300)),
            ..RunOpts::default()
        };
        let started = Instant::now();
        let out = run_shell(
            if cfg!(windows) {
                "ping -n 30 127.0.0.1 >NUL"
            } else {
                "sleep 30"
            },
            &o,
        );
        assert!(out.timed_out);
        assert_eq!(out.code, None);
        assert!(!out.success());
        assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
    }

    #[test]
    fn io_run_tree_logs_output_and_kills_at_timeout() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("out.log");
        let (prog, args) = shell("echo logged&& exit 2");
        let out = run_tree(Path::new(&prog), &args, &RunOpts::default(), &log).unwrap();
        assert_eq!((out.code, out.timed_out), (Some(2), false));
        assert!(out.stdout.is_empty());
        assert!(fs::read_to_string(&log).unwrap().contains("logged"));

        let (prog, args) = shell(if cfg!(windows) {
            "ping -n 30 127.0.0.1 >NUL"
        } else {
            "sleep 30"
        });
        let o = RunOpts {
            timeout: Some(Duration::from_millis(300)),
            ..RunOpts::default()
        };
        let started = Instant::now();
        let out = run_tree(Path::new(&prog), &args, &o, &log).unwrap();
        assert!(out.timed_out && out.code.is_none(), "{out:?}");
        assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
        let fed = RunOpts {
            stdin: Some(Vec::new()),
            ..RunOpts::default()
        };
        assert_eq!(
            run_tree(Path::new(&prog), &args, &fed, &log).unwrap_err().code,
            ErrorCode::Usage
        );
    }

    #[test]
    fn io_run_clear_env_keeps_only_named_and_set() {
        let o = RunOpts {
            env: EnvPolicy::Clear {
                keep: vec!["SYSTEMROOT".into()],
                set: vec![("CASTER_IO_PROBE".into(), "on".into())],
            },
            ..RunOpts::default()
        };
        let out = env_dump(&o);
        assert!(out.success(), "{out:?}");
        assert!(out.stdout.lines().any(|l| l == "CASTER_IO_PROBE=on"), "{}", out.stdout);
        let names: Vec<String> = out
            .stdout
            .lines()
            .filter_map(|l| l.split_once('=').map(|(k, _)| k.to_ascii_uppercase()))
            .collect();
        assert!(
            !names.iter().any(|k| k == "PATH"),
            "PATH survived a cleared env: {names:?}"
        );
    }

    #[test]
    fn io_run_overlay_removes_and_sets() {
        let o = RunOpts {
            env: EnvPolicy::Overlay {
                set: vec![("CASTER_IO_OVERLAY".into(), "yes".into())],
                remove: vec!["PATH".into()],
            },
            ..RunOpts::default()
        };
        let out = env_dump(&o);
        assert!(
            out.stdout.lines().any(|l| l == "CASTER_IO_OVERLAY=yes"),
            "{}",
            out.stdout
        );
        assert!(
            !out.stdout.lines().any(|l| l.to_ascii_uppercase().starts_with("PATH=")),
            "{}",
            out.stdout
        );
    }

    #[test]
    fn io_run_refuses_missing_program_and_dir() {
        let e = run("caster-no-such-program-xyz", &[], &RunOpts::default()).unwrap_err();
        assert_eq!(e.code, ErrorCode::Io);
        let o = RunOpts {
            cwd: Some(PathBuf::from("/caster/no/such/dir")),
            ..RunOpts::default()
        };
        let (prog, args) = shell("echo hi");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        assert_eq!(run(&prog, &args, &o).unwrap_err().code, ErrorCode::Io);
    }

    #[test]
    fn io_pid_alive_sees_self_and_not_a_finished_child() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
        let (prog, args) = shell("exit 0");
        let mut child = Command::new(prog).args(args).spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        drop(child);
        assert!(!pid_alive(pid));
    }
}
