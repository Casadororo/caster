//! Files: atomic writes, managed blocks, worktree roots, the JSON settings merge (§16) and transactions.

mod json;
mod txn;

pub use json::{json_merge, json_unmerge};
pub use txn::{Txn, WriteMode};

use crate::err;
use caster_contracts::CasterError;
use chrono::{DateTime, Utc};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Writes a temp file next to `p`, then renames it over `p`.
///
/// The temp file is flushed to disk before the rename, takes the permissions of the file it replaces, and is
/// removed when anything fails. Missing parent directories are created. On Windows a rename that meets a
/// sharing violation (another process has the file open) is retried for about half a second.
pub fn atomic_write(p: &Path, bytes: &[u8]) -> Result<(), CasterError> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&dir).map_err(|e| err::io("cannot create", &dir, &e))?;
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        if let Ok(meta) = fs::metadata(p) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        Ok::<(), std::io::Error>(())
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(err::io("cannot write", p, &e));
    }
    if let Err(e) = rename_retrying(&tmp, p) {
        let _ = fs::remove_file(&tmp);
        return Err(err::io("cannot replace", p, &e));
    }
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(&dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// `fs::rename`, retried while Windows reports the target as in use.
fn rename_retrying(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempt = 0u32;
    loop {
        match fs::rename(from, to) {
            Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied && attempt < 10 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(10 * u64::from(attempt)));
            }
            other => return other,
        }
    }
}

/// The marker lines of a managed block. A comment that opens a block comment (`<!--`, `/*`) is closed on the
/// same line, so the markers stay invisible in Markdown and C-like files.
fn markers(name: &str, comment: &str) -> (String, String) {
    let close = match comment.trim() {
        "<!--" => " -->",
        "/*" => " */",
        _ => "",
    };
    let open = if comment.trim().is_empty() {
        String::new()
    } else {
        format!("{} ", comment.trim())
    };
    (
        format!("{open}>>> caster {name}{close}"),
        format!("{open}<<< caster {name}{close}"),
    )
}

/// The line ending a text uses: CRLF when its first line ends so, else LF.
fn eol_of(text: &str) -> &'static str {
    match text.find('\n') {
        Some(i) if i > 0 && text.as_bytes()[i - 1] == b'\r' => "\r\n",
        _ => "\n",
    }
}

/// Byte ranges of the lines of a text, each with its line ending.
fn line_spans(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            spans.push((start, i + 1));
            start = i + 1;
        }
    }
    if start < text.len() {
        spans.push((start, text.len()));
    }
    spans
}

/// A line's byte range in a text, line ending included.
type Span = (usize, usize);

/// The line spans of the start marker and of its end marker, when present.
fn find_block(text: &str, start: &str, end: &str) -> Option<(Span, Option<Span>)> {
    let spans = line_spans(text);
    let is = |span: &Span, m: &str| text[span.0..span.1].trim() == m;
    let i = spans.iter().position(|s| is(s, start))?;
    let j = spans[i + 1..].iter().position(|s| is(s, end)).map(|k| spans[i + 1 + k]);
    Some((spans[i], j))
}

/// `text` with the block `name` set to `body`, between `<comment> >>> caster <name>` and
/// `<comment> <<< caster <name>` markers; added at the end when absent.
///
/// Only the lines between the markers change. The block uses the text's line ending. A start marker without
/// its end marker is replaced by the whole block, so content after it is never taken into the block.
pub fn managed_block(text: &str, name: &str, comment: &str, body: &str) -> String {
    let (start, end) = markers(name, comment);
    let eol = eol_of(text);
    let mut inner = String::new();
    for line in body.lines() {
        inner.push_str(line);
        inner.push_str(eol);
    }
    let block = format!("{start}{eol}{inner}{end}{eol}");
    match find_block(text, &start, &end) {
        Some((s, Some(e))) => format!("{}{start}{eol}{inner}{}", &text[..s.0], &text[e.0..]),
        Some((s, None)) => format!("{}{block}{}", &text[..s.0], &text[s.1..]),
        None if text.is_empty() => block,
        None => {
            let mut out = text.to_string();
            if !out.ends_with('\n') {
                out.push_str(eol);
            }
            if !out.ends_with(&format!("{eol}{eol}")) && out != eol {
                out.push_str(eol);
            }
            out.push_str(&block);
            out
        }
    }
}

/// `text` without the block `name` (its markers and body). One blank line that separated it from the content
/// before it goes too. Text without the block comes back unchanged.
pub fn remove_managed_block(text: &str, name: &str, comment: &str) -> String {
    let (start, end) = markers(name, comment);
    let Some((s, Some(e))) = find_block(text, &start, &end) else {
        return text.to_string();
    };
    let mut head = text[..s.0].to_string();
    let tail = &text[e.1..];
    let eol = eol_of(text);
    if tail.is_empty() && head.ends_with(&format!("{eol}{eol}")) {
        head.truncate(head.len() - eol.len());
    }
    head + tail
}

/// The blocks of a text written with markers: `(name, comment, body)` for each complete block, in order.
pub fn managed_blocks(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let t = line.trim();
        let Some(at) = t.find(">>> caster ") else {
            continue;
        };
        let comment = t[..at].trim().to_string();
        let rest = &t[at + ">>> caster ".len()..];
        let name = rest.split_whitespace().next().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        let (_, end) = markers(&name, &comment);
        let mut body = String::new();
        let mut closed = false;
        for inner in lines.by_ref() {
            if inner.trim() == end {
                closed = true;
                break;
            }
            body.push_str(inner);
            body.push('\n');
        }
        if closed {
            out.push((name, comment, body));
        }
    }
    out
}

/// Walks up from `cwd` to a directory holding a `.git` file or directory, without calling git.
pub fn worktree_root(cwd: &Path) -> Option<PathBuf> {
    let start = std::path::absolute(cwd).ok()?;
    start
        .ancestors()
        .find(|d| fs::symlink_metadata(d.join(".git")).is_ok())
        .map(Path::to_path_buf)
}

/// A link: a symbolic link, or on Windows any reparse point (a junction, a mount point).
pub fn is_link(m: &fs::Metadata) -> bool {
    if m.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// A real directory: one that exists and is not a link to one ([`is_link`]).
pub fn real_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !is_link(&m))
}

/// The first link ([`is_link`]: a symbolic link, a junction, any reparse point) on `path` below `root`: a directory
/// between the root and the path, or the path itself; `None` when there is none, or when `path` is not below `root`.
/// The root itself is the caller's trusted place and is not looked at. A path spelled differently from its root (a
/// verbatim `\\?\` prefix, another letter case, an 8.3 short name) is matched by the root's canonical form
/// ([`below_root`]), so it is checked all the same.
pub fn link_below(root: &Path, path: &Path) -> Option<PathBuf> {
    let (mut at, rel) = below_root(root, path)?;
    for comp in rel.components() {
        at.push(comp);
        if fs::symlink_metadata(&at).is_ok_and(|m| is_link(&m)) {
            return Some(at);
        }
    }
    None
}

/// Where `path` enters `root`: the directory of `path`'s own spelling that is the root, and the rest of `path`
/// below it. The plain prefix is tried first; otherwise each ancestor of `path`, shallowest first, is compared
/// with the root by its canonical form. Only the ancestor is canonicalised, never the part below it, so a link
/// below the root still shows up in the rest; the shallowest match is the root's real place in the path.
fn below_root(root: &Path, path: &Path) -> Option<(PathBuf, PathBuf)> {
    if let Ok(rel) = path.strip_prefix(root) {
        return Some((root.to_path_buf(), rel.to_path_buf()));
    }
    let real_root = fs::canonicalize(root).ok()?;
    let abs = std::path::absolute(path).ok()?;
    let comps: Vec<std::path::Component<'_>> = abs.components().collect();
    let mut base = PathBuf::new();
    for (n, comp) in comps.iter().enumerate() {
        base.push(comp);
        // A drive or root alone is never the root (`C:` canonicalises to that drive's current directory).
        if matches!(comp, std::path::Component::Normal(_)) && fs::canonicalize(&base).is_ok_and(|b| b == real_root) {
            return Some((base, comps[n + 1..].iter().collect()));
        }
    }
    None
}

/// The lowercase hex sha256 of some bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    err::sha256_hex(bytes)
}

/// The last `bytes` of a file, starting at a line boundary.
pub fn tail(p: &Path, bytes: u64) -> std::io::Result<String> {
    let mut f = fs::File::open(p)?;
    let len = f.metadata()?.len();
    let start = len.saturating_sub(bytes);
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Ok(if start > 0 {
        text.split_once('\n').map(|(_, r)| r.to_string()).unwrap_or_default()
    } else {
        text
    })
}

/// The first line of a file (reads at most 64 KiB).
pub fn first_line(p: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(p)?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf)?;
    let text = String::from_utf8_lossy(&buf[..n]);
    Ok(text.lines().next().unwrap_or("").to_string())
}

/// A file's modification time.
pub fn mtime(p: &Path) -> Option<DateTime<Utc>> {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .map(DateTime::<Utc>::from)
}

/// The size of a directory tree: the bytes of its regular files, and whether every entry was counted. Symbolic
/// links and junctions are not followed (nor counted). The walk stops at `deadline`, if one is given, and the
/// count is then a lower bound (`false`); an entry that cannot be read is skipped the same way.
pub fn dir_size(p: &Path, deadline: Option<std::time::Instant>) -> (u64, bool) {
    let mut bytes = 0u64;
    let mut complete = true;
    let mut stack = vec![p.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            return (bytes, false);
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            complete = false;
            continue;
        };
        for e in rd {
            let Ok(e) = e else {
                complete = false;
                continue;
            };
            let Ok(ft) = e.file_type() else {
                complete = false;
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                match e.metadata() {
                    Ok(m) => bytes += m.len(),
                    Err(_) => complete = false,
                }
            }
        }
    }
    (bytes, complete)
}

/// A byte count for people: `812 B`, `3.4 KB` … `1.2 TB` (powers of 1024).
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_dir_size_counts_files_and_stops_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("t");
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("one"), [0u8; 10]).unwrap();
        std::fs::write(root.join("a/two"), [0u8; 20]).unwrap();
        std::fs::write(root.join("a/b/three"), [0u8; 30]).unwrap();
        assert_eq!(dir_size(&root, None), (60, true));
        let past = std::time::Instant::now();
        assert_eq!(
            dir_size(&root, Some(past)),
            (0, false),
            "a spent deadline counts nothing"
        );
        assert_eq!(dir_size(&dir.path().join("missing"), None), (0, false));
        assert_eq!(human_bytes(812), "812 B");
        assert_eq!(human_bytes(3 * 1024 + 400), "3.4 KB");
        assert_eq!(human_bytes(8 * 1024 * 1024 * 1024), "8.0 GB");
    }

    #[test]
    fn tail_starts_on_a_line() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("t.txt");
        std::fs::write(&f, "first line\nsecond\nthird\n").unwrap();
        assert_eq!(tail(&f, 9).unwrap(), "third\n");
        assert_eq!(first_line(&f).unwrap(), "first line");
    }

    #[test]
    fn io_managed_block_appends_then_replaces_in_place() {
        let text = "# mine\nkeep = 1\n";
        let once = managed_block(text, "rules", "#", "a = 1\nb = 2");
        assert_eq!(
            once,
            "# mine\nkeep = 1\n\n# >>> caster rules\na = 1\nb = 2\n# <<< caster rules\n"
        );
        let edited = once.replace("keep = 1", "keep = 2") + "after = 3\n";
        let twice = managed_block(&edited, "rules", "#", "c = 3\n");
        assert_eq!(
            twice,
            "# mine\nkeep = 2\n\n# >>> caster rules\nc = 3\n# <<< caster rules\nafter = 3\n"
        );
        assert_eq!(managed_block(&twice, "rules", "#", "c = 3\n"), twice, "idempotent");
        assert_eq!(managed_block("", "x", "#", "y"), "# >>> caster x\ny\n# <<< caster x\n");
    }

    #[test]
    fn io_managed_block_keeps_crlf_and_closes_html_comments() {
        let md = "Title\r\nText\r\n";
        let out = managed_block(md, "rules", "<!--", "- one\n- two\n");
        assert_eq!(
            out,
            "Title\r\nText\r\n\r\n<!-- >>> caster rules -->\r\n- one\r\n- two\r\n<!-- <<< caster rules -->\r\n"
        );
        assert_eq!(remove_managed_block(&out, "rules", "<!--"), md);
        assert_eq!(remove_managed_block(md, "rules", "<!--"), md);
    }

    #[test]
    fn io_managed_block_orphan_start_does_not_swallow_content() {
        let text = "a\n# >>> caster x\nuser line\n";
        let out = managed_block(text, "x", "#", "body");
        assert_eq!(out, "a\n# >>> caster x\nbody\n# <<< caster x\nuser line\n");
    }

    #[test]
    fn io_managed_blocks_lists_complete_blocks() {
        let text =
            "x\n# >>> caster a\n1\n# <<< caster a\n<!-- >>> caster b -->\n2\n<!-- <<< caster b -->\n# >>> caster c\n";
        let blocks = managed_blocks(text);
        assert_eq!(
            blocks,
            vec![
                ("a".to_string(), "#".to_string(), "1\n".to_string()),
                ("b".to_string(), "<!--".to_string(), "2\n".to_string()),
            ]
        );
    }

    #[test]
    fn io_atomic_write_replaces_and_creates_parents() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a").join("b").join("f.json");
        atomic_write(&p, b"one").unwrap();
        atomic_write(&p, b"two").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        let leftovers: Vec<_> = fs::read_dir(p.parent().unwrap()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "no temp file left behind");
    }

    #[cfg(unix)]
    #[test]
    fn io_atomic_write_keeps_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hook");
        fs::write(&p, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        atomic_write(&p, b"#!/bin/sh\nexit 0\n").unwrap();
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o755);
    }

    #[test]
    fn io_worktree_root_finds_git_file_or_dir() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let deep = repo.join("src").join("x");
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();
        assert_eq!(worktree_root(&deep).unwrap(), repo);
        let wt = dir.path().join("wt");
        fs::create_dir_all(wt.join("a")).unwrap();
        fs::write(wt.join(".git"), "gitdir: ../repo/.git/worktrees/wt\n").unwrap();
        assert_eq!(worktree_root(&wt.join("a")).unwrap(), wt);
    }
}
