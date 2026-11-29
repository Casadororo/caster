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
    normalize_checked(raw, cwd, home, canon).0
}

/// [`normalize`], and why its result may not be the path the OS opens, when it may not. A `..` is resolved where
/// the directory before it really is: after an existing one (a link may point elsewhere, so `l/..` is the parent of
/// the link's target, not the directory holding `l`) its canonical form, after the cwd as given, and lexically after
/// a directory of the text that does not exist yet, which is then the reason (an earlier command may create it as a
/// link). On Windows each component of the text is read as Windows reads it: an NTFS stream suffix (`x::$DATA`,
/// `x:alt`) and trailing dots and spaces dropped (`caster.toml.` is `caster.toml`), and a component with nothing
/// left (`...`, `. .`) is a reason.
pub(crate) fn normalize_checked(
    raw: &str,
    cwd: &Path,
    home: Option<&Path>,
    canon: &dyn Fn(&Path) -> Option<PathBuf>,
) -> (PathBuf, Option<&'static str>) {
    let raw = raw.trim();
    let expanded = expand_home(raw, home);
    let text = strip_verbatim(&expanded);
    let text = msys_to_native(&text);
    let path = Path::new(&text);
    let mut out = PathBuf::new();
    // The normal components of `out`, and how many of the last ones come from the text with no lookup since.
    let (mut normals, mut typed) = (0usize, 0usize);
    let mut unsure = None;
    // The first component that may be a Windows short (8.3) name, `CASTER~1` for `.caster`, with what precedes it.
    let mut short: Option<PathBuf> = None;
    let prefixed = matches!(path.components().next(), Some(Component::Prefix(_)));
    if !path.is_absolute() && !prefixed {
        // Relative to the cwd; a root-relative `\x` keeps only the cwd's drive.
        for comp in cwd.components() {
            match comp {
                Component::Prefix(_) => out.push(comp.as_os_str()),
                _ if path.has_root() => {}
                Component::RootDir => out.push(comp.as_os_str()),
                Component::CurDir => {}
                Component::ParentDir => {
                    if normals > 0 {
                        out.pop();
                        normals -= 1;
                    }
                }
                Component::Normal(part) => {
                    out.push(part);
                    normals += 1;
                }
            }
        }
    }
    for comp in path.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if normals == 0 {
                    if !out.has_root() {
                        out.push("..");
                    }
                    continue;
                }
                if let Some(real) = canon(&out) {
                    out = PathBuf::from(strip_verbatim(&real.to_string_lossy()));
                    normals = out.components().filter(|c| matches!(c, Component::Normal(_))).count();
                    typed = 0;
                    if normals == 0 {
                        continue;
                    }
                } else if typed > 0 {
                    unsure.get_or_insert("`..` after a directory that does not exist yet");
                    typed -= 1;
                }
                out.pop();
                normals -= 1;
            }
            Component::Normal(part) => match windows_name(part) {
                Some(name) => {
                    let alias = cfg!(windows) && short_alias(&name);
                    out.push(name);
                    if alias && short.is_none() {
                        short = Some(out.clone());
                    }
                    normals += 1;
                    typed += 1;
                }
                None => {
                    unsure.get_or_insert("a name Windows reads as another directory");
                }
            },
        }
    }
    // An existing one is read through its long name below; one that is not there yet cannot be.
    if short.is_some_and(|s| canon(&s).is_none()) {
        unsure.get_or_insert("a short (8.3) name that does not exist yet");
    }
    (resolve_existing(&out, canon), unsure)
}

/// [`normalize`] as a shell's `cd` places a directory by default (`cd -L`): `..` removes the component before it
/// whatever that is, and only then is the result looked up.
pub(crate) fn normalize_logical(
    raw: &str,
    cwd: &Path,
    home: Option<&Path>,
    canon: &dyn Fn(&Path) -> Option<PathBuf>,
) -> PathBuf {
    let expanded = expand_home(raw.trim(), home);
    let text = msys_to_native(&strip_verbatim(&expanded));
    let path = Path::new(&text);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    resolve_existing(&lexical(&joined), canon)
}

/// A path component as Windows reads it (elsewhere, as written): its NTFS stream suffix and trailing dots and
/// spaces dropped. `None` when nothing is left.
fn windows_name(part: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    if !cfg!(windows) {
        return Some(part.to_os_string());
    }
    let Some(s) = part.to_str() else {
        return Some(part.to_os_string());
    };
    let read = s.split(':').next().unwrap_or("").trim_end_matches(['.', ' ']);
    (!read.is_empty()).then(|| read.into())
}

/// Whether a name may be a Windows short (8.3) name: a `~` and a digit (`CASTER~1`, `AGENTS~1.MD`).
fn short_alias(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|s| {
        s.char_indices()
            .any(|(i, c)| c == '~' && s[i + 1..].starts_with(|d: char| d.is_ascii_digit()))
    })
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

/// One pattern of a [`PatternSet`]: its matcher, its literal prefix, and whether the pattern holds a metacharacter.
type Entry = (GlobMatcher, String, bool);

/// Absolute glob patterns in key form, each with its literal prefix.
#[derive(Debug, Default)]
pub(crate) struct PatternSet {
    entries: Vec<Entry>,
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
        let tg = if target_glob { matcher(target) } else { None };
        self.entries.iter().any(|e| entry_hits(e, target, reach, tg.as_ref()))
    }

    /// Whether one of the set's patterns names `k` itself.
    fn names(&self, k: &str) -> bool {
        self.entries.iter().any(|(m, _, _)| m.is_match(k))
    }
}

/// One entry's part of [`PatternSet::hits`]; `tg` is the target's matcher when the target is a glob.
fn entry_hits(entry: &Entry, target: &str, reach: Reach, tg: Option<&GlobMatcher>) -> bool {
    let (m, literal, has_meta) = entry;
    if m.is_match(target) {
        return true;
    }
    if literal.is_empty() {
        // A pattern such as `**/.env` names a file wherever it is: it matches the target itself (above),
        // not every tree that might hold one, else no recursive write would pass.
        return false;
    }
    if reach == Reach::Tree && inside(literal, target) {
        return true;
    }
    if let Some(tg) = tg {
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
    // Below the literal of a pattern with a metacharacter, a directory may hold what it names (`rm -rf
    // specialists/x` against `specialists/*/canon/**`, for a directory no config declares), and a glob may match
    // it: compared component by component.
    let glob_target = tg.is_some() && has_glob_meta(target);
    if (*has_meta && reach == Reach::Tree && inside(target, literal)) || (glob_target && same_branch(target, literal)) {
        let pattern: Vec<&str> = m.glob().glob().split('/').collect();
        let target: Vec<&str> = target.split('/').collect();
        return components_meet(&pattern, &target, reach == Reach::Tree, glob_target);
    }
    false
}

/// Whether a glob target's literal prefix and a pattern's literal lie on one branch of the tree.
fn same_branch(target: &str, literal: &str) -> bool {
    let prefix = literal_prefix(target);
    inside(&prefix, literal) || inside(literal, &prefix)
}

/// Whether a path the pattern names, component by component, is the target's or lies below it (`tree`); the target
/// may be a glob (`glob`). Errs towards yes: `**` on either side meets anything, and two components that are both
/// globs meet.
fn components_meet(pattern: &[&str], target: &[&str], tree: bool, glob: bool) -> bool {
    match (pattern.first(), target.first()) {
        (Some(&"**"), _) => true,
        (_, Some(&"**")) if glob => true,
        (None, None) => true,
        // Below what the pattern names: the pattern's own `/**` entry answers for that.
        (None, Some(_)) => false,
        // Above it: a tree reaches it, a file does not.
        (Some(_), None) => tree,
        (Some(p), Some(t)) => {
            let meets = match (has_glob_meta(p), glob && has_glob_meta(t)) {
                (true, true) => true,
                (true, false) => matcher(p).is_some_and(|m| m.is_match(t)),
                (false, true) => matcher(t).is_some_and(|m| m.is_match(p)),
                (false, false) => p == t,
            };
            meets && components_meet(&pattern[1..], &target[1..], tree, glob)
        }
    }
}

/// The paths a write can change, as the exemption reads them: never fewer than the write reaches.
enum Span<'a> {
    /// The key itself: a [`Reach::File`] write that is not a glob changes that one path and nothing below it, so
    /// the exemption needs only the key to be exempt. A writer that can change more is classed [`Reach::Tree`].
    One(&'a str),
    /// The key and everything below it (a tree, or a glob that lost its metacharacters to `..`).
    Below(&'a str),
    /// Paths strictly below the key: every match of a glob starts with its literal prefix and a `/`.
    Under(String),
    /// Anywhere: a glob with no literal prefix.
    Anywhere,
}

impl<'a> Span<'a> {
    fn of(target: &'a str, reach: Reach, target_glob: bool) -> Self {
        if target_glob && has_glob_meta(target) {
            let prefix = literal_prefix(target);
            return if prefix.is_empty() {
                Span::Anywhere
            } else {
                Span::Under(prefix)
            };
        }
        if target_glob || reach == Reach::Tree {
            Span::Below(target)
        } else {
            Span::One(target)
        }
    }

    /// Whether the span may hold a path `entry` names: true whenever [`entry_hits`] is, and wherever the two may
    /// meet. A pattern's matches lie at its literal, or below it once the pattern holds a metacharacter (an empty
    /// literal: anywhere), so a span and an entry on different branches of the tree never meet.
    fn meets(&self, entry: &Entry, target: &str, reach: Reach, tg: Option<&GlobMatcher>) -> bool {
        if entry_hits(entry, target, reach, tg) {
            return true;
        }
        let (m, literal, has_meta) = entry;
        match self {
            Span::One(k) => m.is_match(k),
            Span::Below(k) => {
                m.is_match(k) || literal.is_empty() || inside(literal, k) || (*has_meta && inside(k, literal))
            }
            Span::Under(prefix) => literal.is_empty() || inside(literal, prefix) || inside(prefix, literal),
            Span::Anywhere => true,
        }
    }
}

/// Protected paths an actor may change after all (specialists §9.3): a path is exempt when an allowing pattern names
/// it and no `!` pattern does. Patterns sit under each root as `[guard] protected_paths` do, with the same keys: `/`
/// separators, and case folded on Windows.
#[derive(Debug, Default)]
pub(crate) struct ExemptSet {
    allow: PatternSet,
    /// The trees the allowing patterns name whole, in key form: `<dir>/**` (everything below `<dir>`) or a bare
    /// `<dir>` (itself too), when `<dir>` is a plain path with no metacharacter, `.` or `..`.
    trees: Vec<String>,
    except: PatternSet,
}

impl ExemptSet {
    /// Adds a pattern relative to `root` (a key); a leading `!` takes the paths it names back out.
    pub(crate) fn add_under(&mut self, root: &str, pattern: &str) {
        let pattern = pattern.trim();
        if let Some(rest) = pattern.strip_prefix('!') {
            // An empty `!` pattern takes nothing out; `PatternSet::add_under` skips it.
            self.except.add_under(root, rest);
            return;
        }
        // The same relative form `PatternSet::add_under` builds.
        let rel = pattern.replace('\\', "/");
        let rel = rel.trim_start_matches("./").trim_start_matches('/');
        if rel.is_empty() {
            return;
        }
        let dir = rel.strip_suffix("/**").unwrap_or(rel);
        let plain =
            !dir.is_empty() && !has_glob_meta(dir) && dir.split('/').all(|c| !c.is_empty() && c != "." && c != "..");
        if plain {
            let root = root.trim_end_matches('/');
            let tree = key_str(&format!("{root}/{dir}"));
            // A tree counts only where its allowing pattern names what lies below it: a pattern globset cannot
            // compile names nothing.
            let names_below = matcher(&key_str(&format!("{}/{dir}/**", globset::escape(root))))
                .is_some_and(|m| m.is_match(format!("{tree}/x")));
            if names_below && !self.trees.contains(&tree) {
                self.trees.push(tree);
            }
        }
        self.allow.add_under(root, rel);
    }

    /// Whether the set names nothing.
    pub(crate) fn is_empty(&self) -> bool {
        self.allow.is_empty()
    }

    /// Strict containment: whether every path of `protected` that a write reaching `target` (a key; a glob when
    /// `target_glob`) can change is exempt. Not [`PatternSet::hits`] on the exempt set, which is true for a tree
    /// whenever an exempt path lies inside it, so `rm -r` of a directory holding exempt and other protected paths
    /// would pass. Where it cannot tell, the answer is no: the write is then refused as before.
    ///
    /// Each protected pattern the write may meet must be exempt in full (every path it names lies below an exempt
    /// tree), or everything the write reaches must be: a file the allowing patterns name, a directory below an
    /// exempt tree (or the tree's own directory, when no protected pattern names that directory itself or an
    /// allowing pattern does), a glob whose literal prefix lies inside an exempt tree. A write that may meet a `!`
    /// pattern is never exempt; a `!` pattern with a metacharacter meets every tree or glob below its literal.
    pub(crate) fn covers(&self, protected: &PatternSet, target: &str, reach: Reach, target_glob: bool) -> bool {
        if self.allow.is_empty() {
            return false;
        }
        let tg = if target_glob { matcher(target) } else { None };
        let span = Span::of(target, reach, target_glob);
        if self
            .except
            .entries
            .iter()
            .any(|e| span.meets(e, target, reach, tg.as_ref()))
        {
            return false;
        }
        // `dir` is an exempt tree or lies below one.
        let within = |dir: &str| self.trees.iter().any(|t| inside(dir, t));
        // `dir` lies strictly below an exempt tree.
        let below = |dir: &str| self.trees.iter().any(|t| inside(dir, t) && dir != t);
        protected
            .entries
            .iter()
            .filter(|e| span.meets(e, target, reach, tg.as_ref()))
            .all(|entry| {
                let (m, literal, has_meta) = entry;
                let whole = !literal.is_empty() && if *has_meta { within(literal) } else { below(literal) };
                let reached = match &span {
                    Span::One(k) => self.allow.names(k),
                    Span::Below(k) => {
                        below(k) || (self.trees.iter().any(|t| t == k) && (!m.is_match(k) || self.allow.names(k)))
                    }
                    Span::Under(prefix) => within(prefix),
                    Span::Anywhere => false,
                };
                whole || reached
            })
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

    /// `..` is resolved where the directory before it really is: through a link to its target's parent, from the cwd
    /// as given, and lexically after a directory of the text that does not exist yet, which makes the key unsure.
    /// A `cd` takes the logical form.
    #[test]
    fn normalize_resolves_dotdot_where_the_directory_is() {
        let root = Path::new(if cfg!(windows) { "C:\\w" } else { "/w" });
        let cwd = root.join("lane");
        let (link, target, here) = (cwd.join("l"), root.join("out").join("deep"), cwd.clone());
        let canon = move |p: &Path| -> Option<PathBuf> {
            if key(p) == key(&link) {
                Some(target.clone())
            } else {
                (key(p) == key(&here)).then(|| here.clone())
            }
        };
        let (p, unsure) = normalize_checked("l/../x", &cwd, None, &canon);
        assert_eq!((key(&p), unsure), (key(&root.join("out").join("x")), None));
        let (p, unsure) = normalize_checked("../x", &cwd, None, &canon);
        assert_eq!((key(&p), unsure), (key(&root.join("x")), None));
        let (p, unsure) = normalize_checked("new/../x", &cwd, None, &canon);
        assert_eq!(key(&p), key(&cwd.join("x")));
        assert!(unsure.is_some());
        assert_eq!(key(&normalize_logical("l/..", &cwd, None, &canon)), key(&cwd));
        assert_eq!(
            key(&normalize("l/../x", &cwd, None, &canon)),
            key(&root.join("out").join("x"))
        );
    }

    /// On Windows a component is read as Windows reads it; a component with nothing left makes the key unsure.
    #[cfg(windows)]
    #[test]
    fn normalize_reads_names_as_windows_does() {
        let cwd = Path::new("C:\\w\\lane");
        for (raw, want) in [
            ("caster.toml.", "c:/w/lane/caster.toml"),
            ("caster.toml::$DATA", "c:/w/lane/caster.toml"),
            ("notes.md:alt:$DATA", "c:/w/lane/notes.md"),
            ("docs. /process/plan.toml", "c:/w/lane/docs/process/plan.toml"),
            ("C:\\w\\lane\\AGENTS.md . ", "c:/w/lane/agents.md"),
        ] {
            let (p, unsure) = normalize_checked(raw, cwd, None, &none);
            assert_eq!((key(&p).as_str(), unsure), (want, None), "{raw}");
        }
        for raw in [
            "x/.../y",
            "x/. ./y",
            "CASTER~1/a",
            "specialists/zz/CANON~1/a",
            "AGENTS~1.MD",
        ] {
            assert!(normalize_checked(raw, cwd, None, &none).1.is_some(), "{raw}");
        }
    }

    /// A directory below a pattern's literal may hold what the pattern names, configured or not, and a glob there
    /// may match it; another branch of the tree does not.
    #[test]
    fn pattern_set_reaches_below_a_literal() {
        let mut set = PatternSet::default();
        set.add_under("/r", "s/*/canon/**");
        set.add_under("/r", "top.toml");
        assert!(set.hits("/r/s/zzz", Reach::Tree, false));
        assert!(!set.hits("/r/s/zzz", Reach::File, false));
        assert!(!set.hits("/r/s/zzz/other", Reach::Tree, false));
        assert!(!set.hits("/r/b/s/zzz", Reach::Tree, false));
        assert!(set.hits("/r/s/z*", Reach::Tree, true));
        assert!(set.hits("/r/s/*/canon", Reach::Tree, true));
        assert!(set.hits("/r/s/z?/c?non/x", Reach::File, true));
        assert!(!set.hits("/r/s/z?/d?non/x", Reach::File, true));
        assert!(!set.hits("/r/s/z?", Reach::File, true));
        assert!(set.hits("/r/s/**", Reach::File, true));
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

    /// `ExemptSet::covers` for each reach kind: a file, a tree, a glob, a tree's own directory, a `!` pattern.
    #[test]
    fn exempt_covers_each_reach_kind() {
        let mut protected = PatternSet::default();
        for p in [
            "s/*/c/**", "s/*/p/**", "s/a/c/**", "s/a/p/**", "s/b/p/**", "s/a/lit", "top.toml",
        ] {
            protected.add_under("/r", p);
        }
        let mut exempt = ExemptSet::default();
        for p in ["s/a/c/**", "!s/a/c/keep.md", "s/a/p/**", "s/a/lit"] {
            exempt.add_under("/r", p);
        }
        let covers = |t: &str, reach: Reach, glob: bool| {
            assert!(protected.hits(t, reach, glob), "{t} is protected");
            exempt.covers(&protected, t, reach, glob)
        };
        // A file.
        assert!(covers("/r/s/a/p/x", Reach::File, false));
        assert!(covers("/r/s/a/c/sub/y", Reach::File, false));
        assert!(!covers("/r/s/b/p/x", Reach::File, false));
        assert!(!covers("/r/s/a/c/keep.md", Reach::File, false));
        assert!(!covers("/r/top.toml", Reach::File, false));
        // A tree: inside an exempt tree, its directory, or wider.
        assert!(covers("/r/s/a/p/golden", Reach::Tree, false));
        assert!(covers("/r/s/a/p", Reach::Tree, false));
        assert!(covers("/r/s/a/c/sub", Reach::Tree, false));
        assert!(!covers("/r/s/a/c", Reach::Tree, false), "holds keep.md");
        assert!(!covers("/r/s/a", Reach::Tree, false));
        assert!(!covers("/r/s", Reach::Tree, false));
        assert!(!covers("/r", Reach::Tree, false));
        assert!(!covers("/r/s/b/p", Reach::Tree, false));
        // A bare exempt path is a tree with its own directory.
        assert!(covers("/r/s/a/lit", Reach::Tree, false));
        assert!(covers("/r/s/a/lit/deep", Reach::File, false));
        // A glob: its literal prefix must lie in an exempt tree, and it must not reach a `!` path.
        assert!(covers("/r/s/a/p/*.toml", Reach::File, true));
        assert!(covers("/r/s/a/p/*", Reach::Tree, true));
        assert!(covers("/r/s/a/c/sub/*.md", Reach::File, true));
        assert!(!covers("/r/s/a/c/*.md", Reach::File, true));
        assert!(!covers("/r/s/a/c/k*", Reach::File, true));
        assert!(!covers("/r/s/*/p/x", Reach::File, true));
        assert!(!covers("/r/s/*", Reach::Tree, true));
        assert!(!covers("/r/s/a/*", Reach::Tree, true));
        // A tree's own directory that a protected pattern names itself is exempt only when an allowing one does.
        let mut named = PatternSet::default();
        named.add_under("/r", "s/a/p");
        let mut only_below = ExemptSet::default();
        only_below.add_under("/r", "s/a/p/**");
        assert!(named.hits("/r/s/a/p", Reach::Tree, false));
        assert!(!only_below.covers(&named, "/r/s/a/p", Reach::Tree, false));
        assert!(only_below.covers(&named, "/r/s/a/p/x", Reach::Tree, false));
        // Nothing exempt, nothing covered.
        assert!(!ExemptSet::default().covers(&protected, "/r/s/a/p/x", Reach::File, false));
    }

    /// An exempt pattern names paths with the keys `protected_paths` use: `/` for `\`, case folded on Windows.
    #[test]
    fn exempt_keys_follow_protected_keys() {
        let root = if cfg!(windows) { "c:/w" } else { "/w" };
        let mut protected = PatternSet::default();
        protected.add_under(root, "Spec\\A\\P\\**");
        protected.add_under(root, "Spec/B/P/**");
        let mut exempt = ExemptSet::default();
        exempt.add_under(root, ".\\Spec\\A\\P\\**");
        let file = format!("{root}/Spec/A/P/x");
        let tree = format!("{root}/Spec/A/P/sub");
        assert!(protected.hits(&key_str(&file), Reach::File, false));
        assert!(exempt.covers(&protected, &key_str(&file), Reach::File, false));
        assert!(exempt.covers(&protected, &key_str(&tree), Reach::Tree, false));
        let lower = key_str(&format!("{root}/spec/a/p/x"));
        // Windows folds case for both sets; elsewhere a path in another case is a different, unprotected path.
        assert_eq!(protected.hits(&lower, Reach::File, false), cfg!(windows));
        if cfg!(windows) {
            assert!(exempt.covers(&protected, &lower, Reach::File, false));
            assert!(!exempt.covers(&protected, &key_str(&format!("{root}/SPEC/B/P/x")), Reach::File, false));
        }
    }

    /// A root that holds glob metacharacters is escaped in the patterns and kept as it is in the trees: files and
    /// trees below an exempt tree pass, and a glob, whose literal prefix then stops inside the root, is refused.
    #[test]
    fn exempt_root_with_metacharacters() {
        let root = if cfg!(windows) {
            "c:/tmp/a[1]{x}"
        } else {
            "/tmp/a[1]{x}"
        };
        let mut protected = PatternSet::default();
        let mut exempt = ExemptSet::default();
        for p in ["s/*/p/**", "s/a/p/**", "s/b/p/**"] {
            protected.add_under(root, p);
        }
        exempt.add_under(root, "s/a/p/**");
        let at = |rel: &str| format!("{root}/{rel}");
        assert!(exempt.covers(&protected, &at("s/a/p/x"), Reach::File, false));
        assert!(exempt.covers(&protected, &at("s/a/p/sub"), Reach::Tree, false));
        assert!(exempt.covers(&protected, &at("s/a/p"), Reach::Tree, false));
        assert!(protected.hits(&at("s/b/p/x"), Reach::File, false));
        assert!(!exempt.covers(&protected, &at("s/b/p/x"), Reach::File, false));
        assert!(!exempt.covers(&protected, &at("s/a"), Reach::Tree, false));
        assert!(!exempt.covers(&protected, &at("s/a/p/*.toml"), Reach::File, true));
    }

    #[test]
    fn devices_are_not_paths() {
        for d in ["/dev/null", "NUL", "$null", "/dev/fd/3"] {
            assert!(is_device(d), "{d}");
        }
        assert!(!is_device("/dev/sda"));
    }
}
