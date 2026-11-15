//! Path normalisation (architecture §11): expand `~`, convert `/c/Users/...` to `C:\Users\...` on Windows, strip
//! the `\\?\` prefix, resolve against cwd, resolve `..` lexically, and canonicalise the parent when it exists, so
//! that a junction or symlink inside a worktree cannot point out of it. Comparisons are case-insensitive on
//! Windows.
//!
//! Comparisons go through a comparison key: forward slashes, no trailing slash, lowercase on Windows. Every root
//! and pattern the rules compare against is turned into the same form.

use globset::{GlobBuilder, GlobMatcher};
use std::path::{Component, Path, PathBuf};

/// The absolute, normalised form of `raw`. `home` expands `~`; `canon` canonicalises an existing directory.
pub fn normalize(raw: &str, cwd: &Path, home: Option<&Path>, canon: &dyn Fn(&Path) -> Option<PathBuf>) -> PathBuf {
    let raw = raw.trim();
    let expanded = expand_home(raw, home);
    let text = strip_verbatim(&expanded);
    let text = msys_to_native(&text);
    let path = Path::new(&text);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    let lexical = lexical(&joined);
    resolve_existing(&lexical, canon)
}

/// `~` and `~/rest` (or `~\rest`) against `home`; anything else unchanged.
pub(crate) fn expand_home(raw: &str, home: Option<&Path>) -> String {
    let Some(home) = home else {
        return raw.to_string();
    };
    if raw == "~" {
        return home.to_string_lossy().into_owned();
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return home.join(rest).to_string_lossy().into_owned();
    }
    raw.to_string()
}

/// Drops the Windows verbatim and device prefixes and maps an administrative share to its drive: `\\?\C:\x` and
/// `\\.\C:\x` → `C:\x`, `\\?\UNC\host\C$\x` and `\\host\C$\x` → `C:\x`, `\\?\UNC\host\share` → `\\host\share`.
/// A device path without a drive (`\\?\GLOBALROOT\...`, `\\?\Volume{...}\...`) stays as it is; see [`opaque_key`].
pub(crate) fn strip_verbatim(raw: &str) -> String {
    if !cfg!(windows) {
        return raw.to_string();
    }
    for prefix in ["\\\\?\\", "//?/", "\\??\\", "\\\\.\\", "//./"] {
        if let Some(rest) = raw.strip_prefix(prefix) {
            let unc = ["UNC\\", "UNC/", "unc\\", "unc/"]
                .iter()
                .find_map(|u| rest.strip_prefix(u));
            if let Some(unc) = unc {
                return admin_share(&format!("\\\\{unc}"));
            }
            let b = rest.as_bytes();
            if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                return rest.to_string();
            }
            return raw.to_string();
        }
    }
    admin_share(raw)
}

/// `\\host\X$\rest` (any host, either slash) becomes `X:\rest`: an administrative share is the drive itself.
fn admin_share(raw: &str) -> String {
    let t = raw.replace('/', "\\");
    let Some(rest) = t.strip_prefix("\\\\") else {
        return raw.to_string();
    };
    let mut parts = rest.splitn(3, '\\');
    let (Some(host), Some(share)) = (parts.next(), parts.next()) else {
        return raw.to_string();
    };
    let sb = share.as_bytes();
    if host.is_empty() || sb.len() != 2 || !sb[0].is_ascii_alphabetic() || sb[1] != b'$' {
        return raw.to_string();
    }
    let drive = char::from(sb[0]).to_ascii_uppercase();
    format!("{drive}:\\{}", parts.next().unwrap_or(""))
}

/// Whether a key names a Windows path the rules cannot place: a device path without a drive
/// (`//?/globalroot/...`, `//?/volume{...}/...`) or a share served by this machine (`//localhost/...`,
/// `//127.0.0.1/...`, `//[::1]/...`), which can expose any local directory under another name.
pub(crate) fn opaque_key(k: &str) -> bool {
    if !cfg!(windows) {
        return false;
    }
    if k.starts_with("//?/") || k.starts_with("//./") || k.starts_with("//??/") {
        return true;
    }
    let Some(rest) = k.strip_prefix("//") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    host == "localhost" || host.starts_with("127.") || matches!(host, "::1" | "[::1]" | "0:0:0:0:0:0:0:1")
}

/// On Windows, the Git Bash and WSL drive forms `/c/x`, `/cygdrive/c/x` and `/mnt/c/x` become `C:\x`.
pub(crate) fn msys_to_native(raw: &str) -> String {
    if !cfg!(windows) {
        return raw.to_string();
    }
    let rest = raw
        .strip_prefix("/cygdrive")
        .or_else(|| raw.strip_prefix("/mnt"))
        .filter(|r| r.starts_with('/'))
        .unwrap_or(raw);
    let bytes = rest.as_bytes();
    if bytes.len() >= 2
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && (bytes.len() == 2 || bytes[2] == b'/' || bytes[2] == b'\\')
    {
        let drive = char::from(bytes[1]).to_ascii_uppercase();
        let tail = &rest[2..];
        let tail = if tail.is_empty() { "\\" } else { tail };
        return format!("{drive}:{}", tail.replace('/', "\\"));
    }
    raw.to_string()
}

/// Resolves `.` and `..` without touching the file system; `..` never climbs above the root.
pub(crate) fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    let mut normals = 0usize;
    for comp in path.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if normals > 0 {
                    out.pop();
                    normals -= 1;
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            Component::Normal(part) => {
                out.push(part);
                normals += 1;
            }
        }
    }
    out
}

/// Canonicalises the deepest existing ancestor of `path` (the path itself first) and re-appends the rest, so a
/// link anywhere along the path is followed.
fn resolve_existing(path: &Path, canon: &dyn Fn(&Path) -> Option<PathBuf>) -> PathBuf {
    let comps: Vec<Component> = path.components().collect();
    for n in (1..=comps.len()).rev() {
        let prefix: PathBuf = comps[..n].iter().collect();
        if let Some(real) = canon(&prefix) {
            let mut out = PathBuf::from(strip_verbatim(&real.to_string_lossy()));
            for comp in &comps[n..] {
                out.push(comp.as_os_str());
            }
            return lexical(&out);
        }
    }
    path.to_path_buf()
}

/// The comparison form of a path: forward slashes, no trailing slash, lowercase on Windows.
pub(crate) fn key(path: &Path) -> String {
    key_str(&path.to_string_lossy())
}

/// [`key`] for a path held as text.
pub(crate) fn key_str(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    if cfg!(windows) {
        s = s.to_lowercase();
    }
    while s.len() > 1 && s.ends_with('/') && !s.ends_with(":/") {
        s.pop();
    }
    s
}

/// `child` is `root` or lies below it (both in key form).
pub(crate) fn inside(child: &str, root: &str) -> bool {
    if root.is_empty() {
        return false;
    }
    if child == root {
        return true;
    }
    child.len() > root.len() && child.starts_with(root) && (root.ends_with('/') || child.as_bytes()[root.len()] == b'/')
}

/// The part of `child` below `root`, when `child` is inside it ("" for the root itself).
#[cfg_attr(not(feature = "primary"), allow(dead_code))]
pub(crate) fn relative<'a>(child: &'a str, root: &str) -> Option<&'a str> {
    inside(child, root).then(|| child[root.len()..].trim_start_matches('/'))
}

/// Device files: never a path any rule protects.
pub(crate) fn is_device(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "/dev/null"
            | "/dev/stdout"
            | "/dev/stderr"
            | "/dev/stdin"
            | "/dev/tty"
            | "/dev/zero"
            | "/dev/random"
            | "/dev/urandom"
            | "nul"
            | "nul:"
            | "con"
            | "con:"
            | "$null"
    ) || lower.starts_with("/dev/fd/")
}

/// Glob metacharacters, as globset reads them.
pub(crate) fn has_glob_meta(s: &str) -> bool {
    s.contains(['*', '?', '[', '{'])
}

/// A glob matcher over keys: `*` stops at `/`, `**` crosses it.
pub(crate) fn matcher(pattern: &str) -> Option<GlobMatcher> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .case_insensitive(cfg!(windows))
        .build()
        .ok()
        .map(|g| g.compile_matcher())
}

/// The directory part of a pattern before its first metacharacter (`a/b/**` → `a/b`); a pattern without
/// metacharacters is its own literal.
fn literal_prefix(pattern: &str) -> String {
    match pattern.find(['*', '?', '[', '{']) {
        None => pattern.to_string(),
        Some(i) => match pattern[..i].rfind('/') {
            Some(slash) => pattern[..slash].to_string(),
            None => String::new(),
        },
    }
}

/// How much of the tree a write can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    /// The path itself.
    File,
    /// The path and everything below it (`rm -r`, `mv`, the destination of `cp -r`).
    Tree,
}

/// Absolute glob patterns in key form, each with its literal prefix.
#[derive(Debug, Default)]
pub(crate) struct PatternSet {
    entries: Vec<(GlobMatcher, String, bool)>,
}

impl PatternSet {
    /// Whether a pattern that names a file wherever it is (`**/.env`, `**/.credentials.json`) names `base`, a
    /// path's last component.
    pub(crate) fn basename_hits(&self, base: &str) -> bool {
        let probe = key_str(&format!("x/{base}"));
        self.entries
            .iter()
            .any(|(m, literal, _)| literal.is_empty() && m.is_match(&probe))
    }

    /// Whether the set names nothing.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Adds an absolute pattern in key form. A pattern also covers everything below what it names.
    pub(crate) fn add(&mut self, pattern: &str) {
        let pattern = key_str(pattern);
        let literal = literal_prefix(&pattern);
        let has_meta = has_glob_meta(&pattern);
        for p in [pattern.clone(), format!("{}/**", pattern.trim_end_matches('/'))] {
            if let Some(m) = matcher(&p) {
                self.entries.push((m, literal.clone(), has_meta));
            }
        }
    }

    /// Adds a pattern relative to `root` (a key), escaping the root's own metacharacters.
    pub(crate) fn add_under(&mut self, root: &str, pattern: &str) {
        let pattern = pattern.trim().replace('\\', "/");
        let pattern = pattern.trim_start_matches("./").trim_start_matches('/');
        if pattern.is_empty() {
            return;
        }
        let root = root.trim_end_matches('/');
        self.add(&format!("{}/{}", globset::escape(root), pattern));
    }

    /// Whether a write that reaches `target` (a key; a glob when `target_glob`) can touch a path the set names.
    pub(crate) fn hits(&self, target: &str, reach: Reach, target_glob: bool) -> bool {
        if self.entries.iter().any(|(m, _, _)| m.is_match(target)) {
            return true;
        }
        let tg = if target_glob { matcher(target) } else { None };
        for (_, literal, has_meta) in &self.entries {
            if literal.is_empty() {
                // A pattern such as `**/.env` names a file wherever it is: it matches the target itself (above),
                // not every tree that might hold one, else no recursive write would pass.
                continue;
            }
            if reach == Reach::Tree && inside(literal, target) {
                return true;
            }
            if let Some(tg) = &tg {
                if !has_meta && tg.is_match(literal) {
                    return true;
                }
                if reach == Reach::Tree || *has_meta {
                    let mut anc = literal.as_str();
                    loop {
                        if tg.is_match(anc) && (reach == Reach::Tree || anc != literal) {
                            return true;
                        }
                        match anc.rfind('/') {
                            Some(i) if i > 0 => anc = &anc[..i],
                            _ => break,
                        }
                    }
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &Path) -> Option<PathBuf> {
        None
    }

    #[cfg(windows)]
    #[test]
    fn normalize_windows_forms() {
        let cwd = Path::new("C:\\w\\repo");
        let home = Path::new("C:\\Users\\me");
        assert_eq!(key(&normalize("/c/w/repo/a.txt", cwd, None, &none)), "c:/w/repo/a.txt");
        assert_eq!(key(&normalize("/cygdrive/d/x", cwd, None, &none)), "d:/x");
        assert_eq!(key(&normalize("\\\\?\\C:\\w\\x", cwd, None, &none)), "c:/w/x");
        assert_eq!(
            key(&normalize("~/.ssh/id", cwd, Some(home), &none)),
            "c:/users/me/.ssh/id"
        );
        assert_eq!(key(&normalize("..\\other\\..\\b", cwd, None, &none)), "c:/w/b");
        assert_eq!(key(&normalize("/tmp/x", cwd, None, &none)), "c:/tmp/x");
        assert_eq!(key(&normalize("C:/W/Repo/A", cwd, None, &none)), "c:/w/repo/a");
    }

    #[cfg(not(windows))]
    #[test]
    fn normalize_unix_forms() {
        let cwd = Path::new("/w/repo");
        let home = Path::new("/home/me");
        assert_eq!(key(&normalize("a/../b/./c", cwd, None, &none)), "/w/repo/b/c");
        assert_eq!(key(&normalize("~/.ssh/id", cwd, Some(home), &none)), "/home/me/.ssh/id");
        assert_eq!(key(&normalize("/../../etc", cwd, None, &none)), "/etc");
        assert_eq!(key(&normalize("/c/x", cwd, None, &none)), "/c/x");
    }

    #[test]
    fn normalize_follows_a_link_in_an_existing_parent() {
        let root = if cfg!(windows) { "C:\\w" } else { "/w" };
        let cwd = Path::new(root).join("lane");
        let link = Path::new(root).join("lane").join("link");
        let target = Path::new(root).join("secret");
        let canon = move |p: &Path| -> Option<PathBuf> { (key(p) == key(&link)).then(|| target.clone()) };
        let got = normalize("link/new/file.txt", &cwd, None, &canon);
        assert_eq!(
            key(&got),
            key(&Path::new(root).join("secret").join("new").join("file.txt"))
        );
    }

    #[test]
    fn inside_and_relative() {
        assert!(inside("/a/b", "/a"));
        assert!(inside("/a", "/a"));
        assert!(!inside("/ab", "/a"));
        assert!(inside("/x", "/"));
        assert!(inside("c:/x", "c:/"));
        assert_eq!(relative("/a/b/c", "/a"), Some("b/c"));
        assert_eq!(relative("/a", "/a"), Some(""));
        assert_eq!(relative("/b", "/a"), None);
    }

    #[test]
    fn pattern_set_reach() {
        let mut set = PatternSet::default();
        set.add_under("/r", ".caster/**");
        set.add_under("/r", "caster.toml");
        set.add_under("/r", "docs/process/briefs/**");
        assert!(set.hits("/r/caster.toml", Reach::File, false));
        assert!(set.hits("/r/.caster/hooks/pre-commit", Reach::File, false));
        assert!(!set.hits("/r/src/main.rs", Reach::File, false));
        // Removing a directory that holds protected files.
        assert!(set.hits("/r/.caster", Reach::Tree, false));
        assert!(set.hits("/r/docs", Reach::Tree, false));
        assert!(set.hits("/r", Reach::Tree, false));
        assert!(!set.hits("/r/src", Reach::Tree, false));
        // Globs in the target.
        assert!(set.hits("/r/*.toml", Reach::File, true));
        assert!(set.hits("/r/.c*", Reach::Tree, true));
        assert!(!set.hits("/r/*.tmp", Reach::File, true));
        assert!(!set.hits("/r/*.tmp", Reach::Tree, true));
    }

    #[test]
    fn devices_are_not_paths() {
        for d in ["/dev/null", "NUL", "$null", "/dev/fd/3"] {
            assert!(is_device(d), "{d}");
        }
        assert!(!is_device("/dev/sda"));
    }
}
