//! The app's side of the launch handshake (docs/design/app.md §4.1).
//!
//! `caster app` runs the CLI's full owner check, starts the app with a piped stdin and stdout, writes one line
//! `{"launch":"caster","owner":<bool>,"nonce":"<random>"}` and waits up to 10 s for the nonce to come back. While it
//! waits its pid cannot be reused, so the app checks that its parent process is alive and is the `caster`
//! executable found beside the app or on PATH; only then does it accept `owner`. With no line within 1 s, a parent
//! that is Windows Explorer (the Start menu, a shortcut, a double click) is a launch proof too. Any other start
//! gives a read-only app.
//!
//! The app answers only once it knows it can start: [`receive`] reads the line and decides, the app then resolves its
//! data dir and loads the user config, and [`reply`] echoes the nonce with the startup error, if any, so `caster app`
//! can print why an app it started exits at once (a release build has no console to show it).
//!
//! [`decide`] is pure and takes the process facts as data; [`receive`] gathers them.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// How long the app waits for the handshake line before it looks for Explorer.
pub const LINE_WAIT: Duration = Duration::from_secs(1);

/// The line `caster app` writes to the app's stdin.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handshake {
    pub launch: String,
    pub owner: bool,
    pub nonce: String,
}

/// The line the app writes back on stdout: the nonce, whether the launch was accepted, and why the app could not
/// start (one line, empty when it starts).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Echo {
    pub nonce: String,
    pub accepted: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

/// The longest startup error an echo carries.
pub const ERROR_MAX: usize = 300;

/// The app's parent process, as the OS reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParentFacts {
    pub pid: Option<u32>,
    pub alive: bool,
    /// The parent's executable path, when readable.
    pub exe: Option<PathBuf>,
    /// The parent's program name, lowercase (`explorer.exe`).
    pub name: String,
}

/// How the app was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchProof {
    /// By `caster app`, whose owner check gave `owner`.
    Caster { owner: bool },
    /// By Windows Explorer.
    Explorer,
    /// Any other way; the reason is a fixed string.
    None(&'static str),
}

impl LaunchProof {
    /// Whether the launch proof of §4.1 holds.
    pub fn holds(&self) -> bool {
        matches!(self, LaunchProof::Caster { owner: true } | LaunchProof::Explorer)
    }

    /// The word shown in `OwnerCheck.launch`.
    pub fn word(&self) -> &'static str {
        match self {
            LaunchProof::Caster { .. } => "caster app",
            LaunchProof::Explorer => "explorer",
            LaunchProof::None(_) => "other",
        }
    }

    /// The owner check's reason when the proof does not hold.
    pub fn reason(&self) -> Option<&'static str> {
        match self {
            LaunchProof::Caster { owner: true } | LaunchProof::Explorer => None,
            LaunchProof::Caster { owner: false } => {
                Some("`caster app` did not pass the owner check (a terminal with no agent around it)")
            }
            LaunchProof::None(r) => Some(r),
        }
    }
}

/// The reason for an app started neither by `caster app` nor by Explorer.
pub const OUTSIDE: &str = "started outside `caster app` and the Start menu";

/// Parses the handshake line; anything but a `caster` launch with a nonce is no handshake.
pub fn parse_line(line: &str) -> Option<Handshake> {
    let h: Handshake = serde_json::from_str(line.trim()).ok()?;
    (h.launch == "caster" && !h.nonce.is_empty() && h.nonce.len() <= 128).then_some(h)
}

/// Whether two paths name the same file, case-insensitively on Windows.
fn same_file(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (a, b) = (canon(a), canon(b));
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// The launch proof from the handshake line (if one came), the parent's facts and the `caster` binaries that may
/// have started the app (beside it, then on PATH).
pub fn decide(line: Option<&Handshake>, parent: &ParentFacts, casters: &[PathBuf]) -> LaunchProof {
    match line {
        Some(h) => {
            let from_caster = parent.alive
                && parent
                    .exe
                    .as_deref()
                    .is_some_and(|exe| casters.iter().any(|c| same_file(exe, c)));
            if from_caster {
                LaunchProof::Caster { owner: h.owner }
            } else {
                LaunchProof::None("the launch line did not come from the `caster` found beside the app or on PATH")
            }
        }
        None if parent.alive && parent.name == "explorer.exe" => LaunchProof::Explorer,
        None => LaunchProof::None(OUTSIDE),
    }
}

/// The parent of this process, read with sysinfo.
pub fn parent_facts() -> ParentFacts {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let Ok(mut sys) = System::new() else {
        return ParentFacts::default();
    };
    let me = Pid::from_u32(std::process::id());
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[me]), true, ProcessRefreshKind::nothing());
    let Some(parent) = sys.process(me).and_then(|p| p.parent()) else {
        return ParentFacts::default();
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[parent]),
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );
    match sys.process(parent) {
        Some(p) => ParentFacts {
            pid: Some(parent.as_u32()),
            alive: true,
            exe: p.exe().map(Path::to_path_buf),
            name: p.name().to_string_lossy().to_lowercase(),
        },
        None => ParentFacts {
            pid: Some(parent.as_u32()),
            ..ParentFacts::default()
        },
    }
}

/// Reads one line from stdin within [`LINE_WAIT`]. The reader thread is left behind when nothing comes; it ends
/// with the process.
fn read_line() -> Option<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let n = std::io::stdin().lock().read_line(&mut line).unwrap_or(0);
        let _ = tx.send((n > 0).then_some(line));
    });
    rx.recv_timeout(LINE_WAIT).ok().flatten()
}

/// What the app received at launch: the proof, and the line to answer when one came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    pub proof: LaunchProof,
    line: Option<Handshake>,
}

impl Received {
    /// A launch with the given line (tests).
    pub fn new(proof: LaunchProof, line: Option<Handshake>) -> Self {
        Self { proof, line }
    }
}

/// The app's side of the handshake, first half: reads the line within [`LINE_WAIT`] and decides. Nothing is
/// answered yet; [`reply`] does that once the app knows whether it can start.
pub fn receive(casters: &[PathBuf]) -> Received {
    let line = read_line().and_then(|l| parse_line(&l));
    let parent = parent_facts();
    Received {
        proof: decide(line.as_ref(), &parent, casters),
        line,
    }
}

/// The echo for `received`, with the startup error on one line, clipped; `None` when no line came.
pub fn echo(received: &Received, error: Option<&str>) -> Option<Echo> {
    let h = received.line.as_ref()?;
    let error = error
        .map(|e| {
            let one: String = e.split_whitespace().collect::<Vec<_>>().join(" ");
            one.chars().take(ERROR_MAX).collect()
        })
        .unwrap_or_default();
    Some(Echo {
        nonce: h.nonce.clone(),
        accepted: matches!(received.proof, LaunchProof::Caster { .. }),
        error,
    })
}

/// The second half: writes the echo line to `out` when a line came. `error` says why the app is not starting.
pub fn reply<W: Write>(mut out: W, received: &Received, error: Option<&str>) {
    if let Some(e) = echo(received, error) {
        let _ = writeln!(out, "{}", serde_json::to_string(&e).unwrap_or_default());
        let _ = out.flush();
    }
}

/// [`reply`] on the app's stdout.
pub fn reply_stdout(received: &Received, error: Option<&str>) {
    reply(std::io::stdout().lock(), received, error);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent(exe: Option<&Path>, name: &str, alive: bool) -> ParentFacts {
        ParentFacts {
            pid: Some(42),
            alive,
            exe: exe.map(Path::to_path_buf),
            name: name.into(),
        }
    }

    #[test]
    fn launch_proof_needs_the_line_from_the_real_caster() {
        let tmp = tempfile::tempdir().unwrap();
        let caster = tmp.path().join("caster.exe");
        let other = tmp.path().join("powershell.exe");
        std::fs::write(&caster, b"").unwrap();
        std::fs::write(&other, b"").unwrap();
        let casters = vec![caster.clone()];
        let line = parse_line(r#"{"launch":"caster","owner":true,"nonce":"n1"}"#).unwrap();

        let p = decide(Some(&line), &parent(Some(&caster), "caster.exe", true), &casters);
        assert_eq!(p, LaunchProof::Caster { owner: true });
        assert!(p.holds());

        let mut refused = line.clone();
        refused.owner = false;
        let p = decide(Some(&refused), &parent(Some(&caster), "caster.exe", true), &casters);
        assert!(!p.holds() && p.reason().is_some());

        // A line written by anything else, or by a parent that already exited, proves nothing.
        assert!(!decide(Some(&line), &parent(Some(&other), "powershell.exe", true), &casters).holds());
        assert!(!decide(Some(&line), &parent(Some(&caster), "caster.exe", false), &casters).holds());

        assert_eq!(
            decide(None, &parent(None, "explorer.exe", true), &casters),
            LaunchProof::Explorer
        );
        assert_eq!(
            decide(None, &parent(None, "cmd.exe", true), &casters),
            LaunchProof::None(OUTSIDE)
        );
    }

    #[test]
    fn launch_line_parses_strictly() {
        assert!(parse_line("").is_none());
        assert!(parse_line(r#"{"launch":"other","owner":true,"nonce":"x"}"#).is_none());
        assert!(parse_line(r#"{"launch":"caster","owner":true,"nonce":""}"#).is_none());
        let h = parse_line("{\"launch\":\"caster\",\"owner\":false,\"nonce\":\"abc\"}\r\n").unwrap();
        assert_eq!((h.owner, h.nonce.as_str()), (false, "abc"));
    }

    #[test]
    fn launch_reply_carries_the_startup_error() {
        let line = parse_line(r#"{"launch":"caster","owner":true,"nonce":"n1"}"#).unwrap();
        let r = Received::new(LaunchProof::Caster { owner: true }, Some(line));
        let mut out = Vec::new();
        reply(&mut out, &r, None);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text, "{\"nonce\":\"n1\",\"accepted\":true}\n");

        let mut out = Vec::new();
        let long = format!("cannot load the user config:\n  line 1\n{}", "x".repeat(400));
        reply(&mut out, &r, Some(&long));
        let e: Echo = serde_json::from_slice(&out).unwrap();
        assert!(e.error.starts_with("cannot load the user config: line 1 x"), "{e:?}");
        assert!(!e.error.contains('\n') && e.error.chars().count() == ERROR_MAX);

        // No line came (Explorer, a dev mode): nothing is written.
        let mut out = Vec::new();
        reply(&mut out, &Received::new(LaunchProof::Explorer, None), Some("x"));
        assert!(out.is_empty());
    }
}
