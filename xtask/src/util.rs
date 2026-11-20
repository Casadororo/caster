//! Shared helpers of the xtask checks: the workspace root, findings and their report, file walking, Rust source
//! lines without comments, and child processes.

use anyhow::{Context, Result, bail};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Exit code: the check ran and found something.
pub const EXIT_FINDINGS: u8 = 1;
/// Exit code: the check could not run.
pub const EXIT_ERROR: u8 = 2;

/// This workspace's root, from xtask's own manifest dir.
pub fn workspace_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .map_or_else(|| manifest.to_path_buf(), Path::to_path_buf)
}

/// The root a command works on: `--root` when given, else this workspace.
pub fn root_or_default(root: Option<&Path>) -> PathBuf {
    root.map_or_else(workspace_root, Path::to_path_buf)
}

/// One problem a check found. `line` is 0 when the finding is about a whole file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub path: String,
    pub line: usize,
    pub rule: String,
    pub message: String,
}

impl Finding {
    pub fn new(path: impl Into<String>, line: usize, rule: &str, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            line,
            rule: rule.to_string(),
            message: message.into(),
        }
    }

    /// A finding about a whole file (or the whole tree, with an empty path).
    pub fn file(path: impl Into<String>, rule: &str, message: impl Into<String>) -> Self {
        Self::new(path, 0, rule, message)
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.path.is_empty(), self.line) {
            (true, _) => write!(f, "[{}] {}", self.rule, self.message),
            (false, 0) => write!(f, "{}: [{}] {}", self.path, self.rule, self.message),
            (false, n) => write!(f, "{}:{n}: [{}] {}", self.path, self.rule, self.message),
        }
    }
}

/// Prints the findings and a summary line, and turns them into the exit code: 0 clean, 1 findings.
pub fn report(name: &str, mut findings: Vec<Finding>, summary: &str) -> ExitCode {
    findings.sort();
    findings.dedup();
    for f in &findings {
        println!("{f}");
    }
    if findings.is_empty() {
        println!(
            "{name}: ok{}",
            if summary.is_empty() {
                String::new()
            } else {
                format!(" ({summary})")
            }
        );
        ExitCode::SUCCESS
    } else {
        println!(
            "{name}: {} finding(s){}",
            findings.len(),
            if summary.is_empty() {
                String::new()
            } else {
                format!(" ({summary})")
            }
        );
        ExitCode::from(EXIT_FINDINGS)
    }
}

/// Prints an error that kept a check from running and returns exit code 2.
pub fn fail(name: &str, err: &anyhow::Error) -> ExitCode {
    eprintln!("{name}: cannot run: {err:#}");
    ExitCode::from(EXIT_ERROR)
}

/// `path` relative to `root`, with forward slashes.
pub fn rel(root: &Path, path: &Path) -> String {
    let r = path.strip_prefix(root).unwrap_or(path);
    r.to_string_lossy().replace('\\', "/")
}

/// Every file under `dir` with extension `ext` (no leading dot), sorted, skipping `target`, `build` and hidden
/// directories.
pub fn files_with_ext(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            e.depth() == 0
                || !(e.file_type().is_dir() && (name == "target" || name == "build" || name.starts_with('.')))
        })
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x == ext))
        .map(|e| e.into_path())
        .collect();
    out.sort();
    out
}

/// Reads a text file; a missing file is `Ok(None)`.
pub fn read_optional(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// The lines of Rust source with comments blanked out (line comments, doc comments and nested block comments),
/// so that a pattern check sees code and string literals only. Line numbers are kept; strings, raw strings and
/// char literals are understood, and strings may span lines.
pub fn code_lines(src: &str) -> Vec<String> {
    #[derive(Clone, Copy, PartialEq)]
    enum St {
        Code,
        Line,
        Block(usize),
        Str,
        Raw(usize),
    }
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut st = St::Code;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '\n' {
            let line = std::mem::take(&mut cur);
            out.push(line.trim_end_matches('\r').to_string());
            if st == St::Line {
                st = St::Code;
            }
            i += 1;
            continue;
        }
        match st {
            St::Line => i += 1,
            St::Block(depth) => {
                if c == '*' && next == Some('/') {
                    st = if depth == 1 { St::Code } else { St::Block(depth - 1) };
                    i += 2;
                } else if c == '/' && next == Some('*') {
                    st = St::Block(depth + 1);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            St::Str => {
                cur.push(c);
                i += 1;
                if c == '\\' {
                    if let Some(n) = next.filter(|n| *n != '\n') {
                        cur.push(n);
                        i += 1;
                    }
                } else if c == '"' {
                    st = St::Code;
                }
            }
            St::Raw(hashes) => {
                cur.push(c);
                i += 1;
                if c == '"' && chars[i..].iter().take(hashes).filter(|h| **h == '#').count() == hashes {
                    cur.extend(std::iter::repeat_n('#', hashes));
                    i += hashes;
                    st = St::Code;
                }
            }
            St::Code => {
                let ident_before = i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
                if c == '/' && next == Some('/') {
                    st = St::Line;
                    i += 2;
                } else if c == '/' && next == Some('*') {
                    st = St::Block(1);
                    i += 2;
                } else if c == '"' {
                    st = St::Str;
                    cur.push(c);
                    i += 1;
                } else if c == 'r' && !ident_before && matches!(next, Some('"') | Some('#')) {
                    let hashes = chars[i + 1..].iter().take_while(|h| **h == '#').count();
                    if chars.get(i + 1 + hashes) == Some(&'"') {
                        cur.extend(&chars[i..i + 2 + hashes]);
                        i += 2 + hashes;
                        st = St::Raw(hashes);
                    } else {
                        cur.push(c);
                        i += 1;
                    }
                } else if c == '\'' {
                    // A char literal ('x', '\n', '\u{..}'), or a lifetime, which has no closing quote.
                    let close = if next == Some('\\') {
                        chars[i + 2..]
                            .iter()
                            .take(10)
                            .position(|ch| *ch == '\'')
                            .map(|p| i + 2 + p)
                    } else if chars.get(i + 2) == Some(&'\'') {
                        Some(i + 2)
                    } else {
                        None
                    };
                    match close {
                        Some(end) => {
                            cur.extend(&chars[i..=end]);
                            i = end + 1;
                        }
                        None => {
                            cur.push(c);
                            i += 1;
                        }
                    }
                } else {
                    cur.push(c);
                    i += 1;
                }
            }
        }
    }
    if !src.is_empty() && !src.ends_with('\n') {
        out.push(cur.trim_end_matches('\r').to_string());
    }
    out
}

/// Runs a command to completion and returns its stdout; fails with stderr on a non-zero exit.
pub fn output(cmd: &mut Command, what: &str) -> Result<String> {
    let out = cmd.output().with_context(|| format!("cannot run {what}"))?;
    if !out.status.success() {
        bail!(
            "{what} failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `cargo`, as the running cargo names it (`CARGO`), else from PATH.
pub fn cargo() -> Command {
    Command::new(cargo_program())
}

/// The cargo program [`cargo`] runs: `CARGO`, else `cargo` from PATH.
pub fn cargo_program() -> PathBuf {
    std::env::var_os("CARGO")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("cargo"), PathBuf::from)
}

/// The first file named `name` (with the platform's executable suffix) in a `PATH` dir, without running it.
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(&file))
        .find(|p| p.is_file())
}

/// The POSIX shell for the repository's scripts: `sh` on PATH, else the `sh.exe` that Git for Windows installs
/// next to git (Git Bash). `None` when there is neither.
pub fn sh_program() -> Option<PathBuf> {
    if let Some(sh) = find_on_path("sh") {
        return Some(sh);
    }
    let out = Command::new("git").arg("--exec-path").output().ok()?;
    if !out.status.success() {
        return None;
    }
    // `<root>/mingw64/libexec/git-core` on Git for Windows.
    let exec = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    let root = exec.ancestors().nth(3)?.to_path_buf();
    ["usr/bin/sh.exe", "bin/sh.exe"]
        .iter()
        .map(|rel| rel.split('/').fold(root.clone(), |p, s| p.join(s)))
        .find(|p| p.is_file())
}

/// Whether `path` is `dir` or lies below it. Both are compared canonically: the longest part of each that
/// exists is canonicalized and the rest kept as written.
pub fn is_within(path: &Path, dir: &Path) -> bool {
    canonical_prefix(path).starts_with(canonical_prefix(dir))
}

fn canonical_prefix(p: &Path) -> PathBuf {
    let mut existing = p;
    let mut rest = Vec::new();
    loop {
        if let Ok(c) = std::fs::canonicalize(existing) {
            return rest.iter().rev().fold(c, |acc: PathBuf, name| acc.join(name));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// A duration as `12s` or `3m 05s`.
pub fn human_duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {:02}s", s / 60, s % 60)
    }
}

/// Where a demo repository is built (the smoke's, the screenshots'): `inside`, under the checkout, unless the
/// checkout is a linked worktree (a lane). caster's trust rule (architecture §4.3) gives a repository nested
/// anywhere in a linked worktree of a caster project that project's trusted config, so a demo built inside a lane
/// would run under caster's own `caster.toml` and its lane commits would be refused. In a linked worktree the demo
/// goes to the system temp dir instead, under a name keyed by the checkout's path and `leaf`.
pub fn demo_dir(root: &Path, inside: PathBuf, leaf: &str) -> PathBuf {
    if !root.join(".git").is_file() {
        return inside;
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    root.to_string_lossy().to_lowercase().hash(&mut h);
    std::env::temp_dir()
        .join("caster-xtask")
        .join(format!("{:016x}", h.finish()))
        .join(leaf)
}

/// The target dir a cargo build for this workspace writes to: `CARGO_TARGET_DIR` (relative to `root` when
/// relative), else `<root>/target`.
pub fn target_dir(root: &Path) -> PathBuf {
    match std::env::var_os("CARGO_TARGET_DIR") {
        Some(t) if !t.is_empty() => {
            let t = PathBuf::from(t);
            if t.is_absolute() { t } else { root.join(t) }
        }
        _ => root.join("target"),
    }
}

/// A built workspace binary: the profile dir xtask itself runs from, then the target dir's `debug` and
/// `release`. `None` when it is not built.
pub fn workspace_bin(root: &Path, name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs.push(dir.to_path_buf());
    }
    let target = target_dir(root);
    dirs.push(target.join("debug"));
    dirs.push(target.join("release"));
    dirs.into_iter().map(|d| d.join(&file)).find(|p| p.is_file())
}

/// A fresh directory under the system temp dir, removed when dropped.
#[derive(Debug)]
pub struct ScratchDir {
    path: PathBuf,
}

impl ScratchDir {
    pub fn new(prefix: &str) -> Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).with_context(|| format!("cannot create {}", path.display()))?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Writes `text` to `path` when it differs; returns whether it wrote.
pub fn write_if_changed(path: &Path, text: &str) -> Result<bool> {
    if read_optional(path)?.as_deref() == Some(text) {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    }
    std::fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(true)
}

/// Replaces the text between two marker lines of `doc` (markers kept). `None` when a marker is missing.
pub fn replace_block(doc: &str, begin: &str, end: &str, body: &str) -> Option<String> {
    let b = doc.find(begin)?;
    let after_begin = b + doc[b..].find('\n')? + 1;
    let e = after_begin + doc[after_begin..].find(end)?;
    let line_start = doc[..e].rfind('\n').map_or(0, |i| i + 1);
    let mut out = String::with_capacity(doc.len() + body.len());
    out.push_str(&doc[..after_begin]);
    out.push_str(body);
    if !body.is_empty() && !body.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&doc[line_start..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn util_code_lines_drop_comments_and_keep_strings() {
        let src = concat!(
            "let a = 1; // env::var\n",
            "/* env::var\n",
            " still */ let b = \"// not a comment\";\n",
            "/// doc env::var\n",
            "let c = '\"'; let d = r#\"x \" // y\"#; // z\n",
            "let e = \"multi\n",
            "// line\"; fn f<'a>() {} /* a /* nested */ b */ let g = 1;\n",
        );
        let lines = code_lines(src);
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[0].trim(), "let a = 1;");
        assert_eq!(lines[1], "");
        assert_eq!(lines[2].trim(), "let b = \"// not a comment\";");
        assert_eq!(lines[3], "");
        assert_eq!(lines[4].trim(), "let c = '\"'; let d = r#\"x \" // y\"#;");
        assert_eq!(lines[5], "let e = \"multi");
        assert_eq!(lines[6], "// line\"; fn f<'a>() {}  let g = 1;");
    }

    #[test]
    fn util_replace_block_keeps_markers() {
        let doc = "a\n<!-- b -->\nold\n<!-- e -->\nz\n";
        assert_eq!(
            replace_block(doc, "<!-- b -->", "<!-- e -->", "new\n").unwrap(),
            "a\n<!-- b -->\nnew\n<!-- e -->\nz\n"
        );
        assert!(replace_block(doc, "<!-- x -->", "<!-- e -->", "").is_none());
    }

    #[test]
    fn util_human_duration_forms() {
        use std::time::Duration;
        assert_eq!(human_duration(Duration::from_millis(900)), "0s");
        assert_eq!(human_duration(Duration::from_secs(59)), "59s");
        assert_eq!(human_duration(Duration::from_secs(65)), "1m 05s");
        assert_eq!(human_duration(Duration::from_secs(3600)), "60m 00s");
    }

    #[test]
    fn util_is_within_compares_components() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("target").join("debug");
        std::fs::create_dir_all(&inner).unwrap();
        assert!(is_within(&inner, &dir.path().join("target")));
        assert!(is_within(&dir.path().join("target"), &dir.path().join("target")));
        assert!(!is_within(&dir.path().join("targets"), &dir.path().join("target")));
        assert!(!is_within(dir.path(), &inner));
        // A path that does not exist yet compares by its existing parent.
        assert!(is_within(&inner.join("xtask.exe"), &dir.path().join("target")));
    }

    #[test]
    fn util_finding_display_forms() {
        assert_eq!(Finding::new("a.rs", 3, "R", "m").to_string(), "a.rs:3: [R] m");
        assert_eq!(Finding::file("a.rs", "R", "m").to_string(), "a.rs: [R] m");
        assert_eq!(Finding::file("", "R", "m").to_string(), "[R] m");
    }
}
