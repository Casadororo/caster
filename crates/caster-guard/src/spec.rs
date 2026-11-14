//! The guard policy: a [`GuardSpec`] in JSON, written next to the guard by the installer, outside the clone.
//!
//! Loading is strict, because anything the guard cannot read blocks: the file must parse as a spec and name an
//! absolute clone, and every readable directory must be absolute.
//!
//! [`Sandbox`] adds the file system. The roots are canonicalised once, so a clone reached through a link or a
//! short name still matches the canonical paths the checks compute. The checks then canonicalise only paths
//! inside those roots: a path outside them is denied without touching the file system, so a call cannot make
//! the guard open a remote share.

use caster_policy::GuardSpec;
use caster_policy::paths;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The largest policy file the guard reads.
const POLICY_LIMIT: u64 = 1 << 20;

/// Why a policy cannot be used.
#[derive(Debug)]
pub(crate) enum LoadError {
    Read(std::io::Error),
    TooLarge,
    Parse(serde_json::Error),
    Invalid(&'static str),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Read(e) => write!(f, "the policy file cannot be read: {e}"),
            LoadError::TooLarge => write!(f, "the policy file is larger than 1 MiB"),
            LoadError::Parse(e) => write!(f, "the policy file is not a guard policy: {e}"),
            LoadError::Invalid(what) => write!(f, "the policy is invalid: {what}"),
        }
    }
}

/// Reads and validates the policy file.
pub(crate) fn load(path: &Path) -> Result<GuardSpec, LoadError> {
    let file = std::fs::File::open(path).map_err(LoadError::Read)?;
    let mut bytes = Vec::new();
    file.take(POLICY_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(LoadError::Read)?;
    if bytes.len() as u64 > POLICY_LIMIT {
        return Err(LoadError::TooLarge);
    }
    parse(&bytes)
}

/// Parses and validates a policy's bytes (a leading UTF-8 byte order mark is ignored).
pub(crate) fn parse(bytes: &[u8]) -> Result<GuardSpec, LoadError> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let spec: GuardSpec = serde_json::from_slice(bytes).map_err(LoadError::Parse)?;
    validate(&spec)?;
    Ok(spec)
}

fn validate(spec: &GuardSpec) -> Result<(), LoadError> {
    if spec.clone.as_os_str().is_empty() {
        return Err(LoadError::Invalid("it names no clone"));
    }
    if !spec.clone.is_absolute() {
        return Err(LoadError::Invalid("the clone is not an absolute path"));
    }
    if spec.read_also.iter().any(|p| !p.is_absolute()) {
        return Err(LoadError::Invalid("a readable directory is not an absolute path"));
    }
    Ok(())
}

/// A canonicalisation callback, as the policy crate takes it.
pub(crate) type Canon<'a> = &'a dyn Fn(&Path) -> Option<PathBuf>;

/// The file system's canonical form of an existing path.
pub(crate) fn fs_canon(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok()
}

/// A loaded policy with its roots resolved.
#[derive(Debug, Clone)]
pub(crate) struct Sandbox {
    /// The spec the checks run on: the clone in its canonical form, each readable directory in its written and
    /// its canonical form.
    pub spec: GuardSpec,
    /// The comparison keys of every root, written and canonical: the only places paths are canonicalised.
    roots: Vec<String>,
}

impl Sandbox {
    /// Resolves the roots of `spec` with `canon` (the file system's, outside tests).
    pub(crate) fn new(spec: GuardSpec, canon: Canon) -> Sandbox {
        let real = |p: &Path| paths::normalize(&p.to_string_lossy(), p, None, canon);
        let mut roots = Vec::new();
        let mut effective = spec.clone();
        let clone = real(&spec.clone);
        roots.push(key(&spec.clone.to_string_lossy()));
        roots.push(key(&clone.to_string_lossy()));
        effective.clone = clone;
        let mut read_also = Vec::new();
        for dir in &spec.read_also {
            let resolved = real(dir);
            roots.push(key(&dir.to_string_lossy()));
            roots.push(key(&resolved.to_string_lossy()));
            if !read_also.contains(dir) {
                read_also.push(dir.clone());
            }
            if !read_also.contains(&resolved) {
                read_also.push(resolved);
            }
        }
        effective.read_also = read_also;
        roots.sort();
        roots.dedup();
        roots.retain(|r| !r.is_empty());
        Sandbox { spec: effective, roots }
    }

    /// `canon(p)` when `p` lies inside one of the roots, else `None`: the checks follow links inside the
    /// sandbox and leave every other path as written (and so outside it).
    pub(crate) fn canon(&self, p: &Path, canon: Canon) -> Option<PathBuf> {
        let k = key(&p.to_string_lossy());
        if self.roots.iter().any(|r| inside(&k, r)) {
            canon(p)
        } else {
            None
        }
    }
}

/// The comparison form of a path, as the policy crate compares them: forward slashes, no trailing slash,
/// lowercase on Windows.
fn key(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    if cfg!(windows) {
        s = s.to_lowercase();
    }
    while s.len() > 1 && s.ends_with('/') && !s.ends_with(":/") {
        s.pop();
    }
    s
}

/// `child` is `root` or lies below it (both keys).
fn inside(child: &str, root: &str) -> bool {
    if root.is_empty() {
        return false;
    }
    child == root
        || (child.len() > root.len()
            && child.starts_with(root)
            && (root.ends_with('/') || child.as_bytes()[root.len()] == b'/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn root() -> &'static str {
        if cfg!(windows) { "C:/w" } else { "/w" }
    }

    fn native(p: &str) -> PathBuf {
        PathBuf::from(if cfg!(windows) {
            p.replace('/', "\\")
        } else {
            p.to_string()
        })
    }

    fn policy(clone: &str, read_also: &[&str]) -> Vec<u8> {
        serde_json::json!({
            "clone": native(clone),
            "read_also": read_also.iter().map(|p| native(p)).collect::<Vec<_>>(),
            "remote": "origin",
            "integration": "main",
            "hooks_path": ".hooks",
            "fail": "closed",
            "denied_commands": [{ "kind": "sha256", "basename_sha256": "00" }],
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn guard_bin_policy_parses_and_validates() {
        let r = root();
        let spec = parse(&policy(&format!("{r}/clone"), &[&format!("{r}/tmp")])).expect("valid");
        assert_eq!(spec.clone, native(&format!("{r}/clone")));
        assert_eq!(spec.read_also.len(), 1);
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend(policy(&format!("{r}/clone"), &[]));
        assert!(parse(&bom).is_ok(), "a byte order mark is ignored");
        for (bytes, what) in [
            (b"".to_vec(), "empty"),
            (b"not json".to_vec(), "text"),
            (b"[]".to_vec(), "an array"),
            (br#"{"clone": 5}"#.to_vec(), "a mistyped field"),
            (br#"{"remote": "origin"}"#.to_vec(), "no clone"),
            (policy("relative/clone", &[]), "a relative clone"),
            (policy(&format!("{r}/clone"), &["tmp"]), "a relative readable dir"),
        ] {
            assert!(parse(&bytes).is_err(), "{what}");
        }
        let err = parse(br#"{"clone": "x"}"#).expect_err("relative");
        assert!(err.to_string().starts_with("the policy is invalid"), "{err}");
    }

    #[test]
    fn guard_bin_policy_file_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            load(&dir.path().join("missing.json")),
            Err(LoadError::Read(_))
        ));
        let big = dir.path().join("big.json");
        std::fs::write(&big, vec![b' '; (POLICY_LIMIT + 1) as usize]).expect("write");
        assert!(matches!(load(&big), Err(LoadError::TooLarge)));
        let ok = dir.path().join("ok.json");
        let clone = dir.path().join("clone");
        std::fs::write(&ok, serde_json::json!({ "clone": clone }).to_string()).expect("write");
        assert_eq!(load(&ok).expect("loads").clone, clone);
    }

    /// The roots resolve through the callback, and only paths inside a root are ever canonicalised.
    #[test]
    fn guard_bin_sandbox_resolves_roots_and_confines_canon() {
        let r = root();
        let short = native(&format!("{r}/short/clone"));
        let long = native(&format!("{r}/long/clone"));
        let spec = parse(&policy(&format!("{r}/short/clone"), &[&format!("{r}/tmp")])).expect("valid");
        let (s, l) = (key(&short.to_string_lossy()), long.clone());
        let resolve = move |p: &Path| (key(&p.to_string_lossy()) == s).then(|| l.clone());
        let sandbox = Sandbox::new(spec, &resolve);
        assert_eq!(sandbox.spec.clone, long, "the clone in its canonical form");
        assert_eq!(sandbox.spec.read_also, vec![native(&format!("{r}/tmp"))]);
        let asked = RefCell::new(Vec::new());
        let probe = |p: &Path| {
            asked.borrow_mut().push(p.to_path_buf());
            Some(p.to_path_buf())
        };
        for inside_path in [
            format!("{r}/short/clone/src/a.rs"),
            format!("{r}/long/clone"),
            format!("{r}/tmp/x"),
        ] {
            assert!(sandbox.canon(&native(&inside_path), &probe).is_some(), "{inside_path}");
        }
        for outside in [
            format!("{r}/short"),
            format!("{r}/long/clone2/x"),
            format!("{r}/etc/hosts"),
            "//server/share/x".to_string(),
        ] {
            assert!(sandbox.canon(&native(&outside), &probe).is_none(), "{outside}");
        }
        assert_eq!(
            asked.borrow().len(),
            3,
            "only paths inside a root reach the file system"
        );
    }

    #[test]
    fn guard_bin_keys_compare_like_the_policy() {
        assert_eq!(key("/a/b/"), "/a/b");
        assert_eq!(key("/"), "/");
        assert!(inside("/a/b/c", "/a/b"));
        assert!(inside("/a/b", "/a/b"));
        assert!(!inside("/a/bc", "/a/b"));
        assert!(!inside("/a", ""));
        if cfg!(windows) {
            assert_eq!(key("C:\\W\\Clone\\"), "c:/w/clone");
            assert_eq!(key("C:\\"), "c:/");
            assert!(inside("c:/x", "c:/"));
        }
    }
}
