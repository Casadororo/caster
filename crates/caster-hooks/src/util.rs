//! Small helpers shared by the handlers: the ops dir, paths, canonical forms, reading a worktree's branch and
//! head without spawning git, the git environment of the few git spawns, and text.

use caster_io::gitx::GitEnv;
use caster_op::{EnvFacts, ProjectHandle};
use serde_json::Value;
use std::any::Any;
use std::path::{Path, PathBuf};

/// The ops dir of a project; `None` when the project has no ID (a known project whose config did not load and
/// whose repository the user config does not list), so nothing is written to the ops root itself.
pub(crate) fn ops_dir(p: &ProjectHandle) -> Option<&Path> {
    (!p.id.trim().is_empty() && !p.ops_dir.as_os_str().is_empty()).then_some(p.ops_dir.as_path())
}

/// A panic's message, as a reason; the payload is a `&str` or a `String` for `panic!` and `todo!`.
pub(crate) fn panic_reason(panic: &(dyn Any + Send)) -> String {
    let msg = panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown".into());
    format!("internal error: {}", one_line_redacted(&msg, 200))
}

/// One line of at most `n` characters, with anything that looks like a secret replaced by its class.
pub(crate) fn one_line_redacted(s: &str, n: usize) -> String {
    caster_io::text::one_line(&caster_formats::secrets::redact(s), n)
}

/// The integration worktree of a project: `git.integration_worktree` (absolute, or relative to the main root), or
/// the main root.
pub(crate) fn integration_dir(p: &ProjectHandle) -> PathBuf {
    let w = p.config.git.integration_worktree.trim();
    if w.is_empty() {
        return p.main_root.clone();
    }
    let path = PathBuf::from(w);
    if path.is_absolute() {
        path
    } else {
        p.main_root.join(path)
    }
}

/// A repository-relative path joined onto a root, with `/` or `\` separators.
pub(crate) fn join_rel(root: &Path, rel: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for part in rel.trim().split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".") {
        out.push(part);
    }
    out
}

/// A project path: `@ops/<rest>` lives in the ops dir, anything else in the integration worktree.
pub(crate) fn project_path(p: &ProjectHandle, rel: &str) -> PathBuf {
    match rel.trim().strip_prefix("@ops/") {
        Some(rest) => join_rel(&p.ops_dir, rest),
        None => join_rel(&integration_dir(p), rel),
    }
}

/// The canonical form of an existing path, without the Windows verbatim prefix; `None` when it does not exist.
/// It is the canonicalisation callback the policy checks take, so a junction or symlink inside a worktree cannot
/// point out of it.
pub(crate) fn canon(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok().map(|c| strip_verbatim(&c))
}

/// A root in the form the checks compare: canonical when it exists, else as given.
pub(crate) fn canon_or(p: &Path) -> PathBuf {
    canon(p).unwrap_or_else(|| p.to_path_buf())
}

/// `\\?\C:\x` → `C:\x`, `\\?\UNC\host\share` → `\\host\share`; anything else unchanged.
pub(crate) fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if let Some(unc) = rest.strip_prefix(r"UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        return PathBuf::from(rest);
    }
    p.to_path_buf()
}

/// Whether two paths name the same place, compared through their canonical forms.
pub(crate) fn same_place(a: &Path, b: &Path) -> bool {
    caster_op::same_path(&canon_or(a), &canon_or(b))
}

/// Whether `child` is `root` or lies below it, compared through canonical forms.
pub(crate) fn within(child: &Path, root: &Path) -> bool {
    caster_op::is_within(&canon_or(child), &canon_or(root))
}

/// The git dir of the worktree rooted at `root`: `.git` itself, or the `gitdir:` a `.git` file names.
pub(crate) fn git_dir(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    let meta = std::fs::symlink_metadata(&dot).ok()?;
    if meta.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let target = text.lines().find_map(|l| l.trim().strip_prefix("gitdir:"))?.trim();
    let path = PathBuf::from(target);
    Some(if path.is_absolute() { path } else { root.join(path) })
}

/// The common dir of a git dir: the one its `commondir` file names, else itself.
pub(crate) fn common_dir(git_dir: &Path) -> PathBuf {
    match std::fs::read_to_string(git_dir.join("commondir")) {
        Ok(text) if !text.trim().is_empty() => {
            let path = PathBuf::from(text.trim());
            if path.is_absolute() { path } else { git_dir.join(path) }
        }
        _ => git_dir.to_path_buf(),
    }
}

/// The branch and head commit of the worktree rooted at `root`, read from its `HEAD` without spawning git. The
/// branch is `None` on a detached head; the head is `None` when the ref cannot be resolved (an unborn branch, or
/// a ref store this reader does not know).
pub(crate) fn head_of(root: &Path) -> (Option<String>, Option<String>) {
    let Some(gd) = git_dir(root) else {
        return (None, None);
    };
    let Ok(text) = std::fs::read_to_string(gd.join("HEAD")) else {
        return (None, None);
    };
    let text = text.trim();
    match text.strip_prefix("ref:") {
        Some(r) => {
            let r = r.trim();
            let branch = r.strip_prefix("refs/heads/").map(str::to_string);
            let head = resolve_ref(&gd, r);
            (branch, head)
        }
        None if is_sha(text) => (None, Some(text.to_string())),
        None => (None, None),
    }
}

fn is_sha(s: &str) -> bool {
    (40..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A ref's SHA: the worktree's own loose ref, then the common dir's, then `packed-refs`.
fn resolve_ref(git_dir: &Path, name: &str) -> Option<String> {
    let common = common_dir(git_dir);
    for dir in [git_dir, common.as_path()] {
        if let Ok(t) = std::fs::read_to_string(join_rel(dir, name)) {
            let t = t.trim();
            if is_sha(t) {
                return Some(t.to_string());
            }
        }
    }
    let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
    packed.lines().find_map(|l| {
        let (sha, r) = l.trim().split_once(' ')?;
        (r.trim() == name && is_sha(sha)).then(|| sha.to_string())
    })
}

/// The variables a git child gets from the captured environment: every `GIT_*` variable, and the ones git reads
/// its user-level files and locale from. In production these equal the inherited values; a test that builds its
/// `EnvFacts` from the hermetic git environment (architecture §17) makes every git spawn of this crate hermetic.
const GIT_PASS: &[&str] = &["HOME", "XDG_CONFIG_HOME", "LC_ALL"];

/// The inherited variables that redirect git or inject config; a child does not inherit one the captured
/// environment lacks.
const GIT_REDIRECTS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CEILING_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_QUARANTINE_PATH",
];

/// The git environment of a context (see [`GIT_PASS`] and [`GIT_REDIRECTS`]).
pub(crate) fn git_env(env: &EnvFacts) -> GitEnv {
    let (set, remove) = git_overlay(env);
    GitEnv::new(set, remove)
}

/// [`git_env`] as the overlay of a plain `git` spawn: the variables to set and the ones to remove.
pub(crate) fn git_overlay(env: &EnvFacts) -> (Vec<(String, String)>, Vec<String>) {
    let set: Vec<(String, String)> = env
        .vars
        .iter()
        .filter(|(k, _)| k.starts_with("GIT_") || GIT_PASS.iter().any(|p| p.eq_ignore_ascii_case(k)))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let remove: Vec<String> = GIT_REDIRECTS
        .iter()
        .filter(|k| env.get(k).is_none())
        .map(|k| (*k).to_string())
        .collect();
    (set, remove)
}

/// Runs `git <args>` in `dir` with the context's git environment, `LC_ALL=C`, no terminal prompt and no optional
/// locks, bounded by `timeout`.
pub(crate) fn git(
    env: &EnvFacts,
    dir: &Path,
    args: &[&str],
    timeout: std::time::Duration,
) -> Result<caster_io::proc::Output, caster_contracts::CasterError> {
    use caster_io::proc::{EnvPolicy, RunOpts};
    let (mut set, remove) = git_overlay(env);
    set.retain(|(k, _)| !k.eq_ignore_ascii_case("LC_ALL") && !k.eq_ignore_ascii_case("GIT_TERMINAL_PROMPT"));
    set.push(("LC_ALL".into(), "C".into()));
    set.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
    let mut full: Vec<&str> = vec!["--no-optional-locks", "-c", "core.quotePath=false"];
    full.extend_from_slice(args);
    let opts = RunOpts {
        cwd: Some(dir.to_path_buf()),
        timeout: Some(timeout),
        env: EnvPolicy::Overlay { set, remove },
        stdin: None,
    };
    caster_io::proc::run("git", &full, &opts)
}

/// The first of `keys` whose value is a non-blank string, trimmed.
pub(crate) fn str_field<'a>(v: Option<&'a Value>, keys: &[&str]) -> Option<&'a str> {
    let obj = v?.as_object()?;
    keys.iter()
        .filter_map(|k| obj.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .find(|s| !s.is_empty())
}

/// A boolean field of a JSON object (`true`, or the string `"true"`).
pub(crate) fn bool_field(v: Option<&Value>, key: &str) -> bool {
    match v.and_then(|v| v.get(key)) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// A lowercase hex SHA-256.
pub(crate) fn sha256(bytes: &[u8]) -> String {
    caster_io::fsx::sha256_hex(bytes)
}

/// The first seven characters of a SHA.
pub(crate) fn sha7(s: &str) -> &str {
    &s[..s.len().min(7)]
}

/// A path for messages: forward slashes.
pub(crate) fn display(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The path of `p` relative to `root` for messages, or `p` itself when it is elsewhere.
pub(crate) fn rel_display(p: &Path, root: &Path) -> String {
    let (cp, cr) = (canon_or(p), canon_or(root));
    match cp.strip_prefix(&cr) {
        Ok(rest) if !rest.as_os_str().is_empty() => display(rest),
        _ => display(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_prefixes_are_stripped() {
        assert_eq!(strip_verbatim(Path::new(r"\\?\C:\x\y")), PathBuf::from(r"C:\x\y"));
        assert_eq!(strip_verbatim(Path::new(r"\\?\UNC\h\s")), PathBuf::from(r"\\h\s"));
        assert_eq!(strip_verbatim(Path::new("/a/b")), PathBuf::from("/a/b"));
    }

    #[test]
    fn head_is_read_from_a_worktree_git_file_and_packed_refs() {
        let tmp = tempfile::tempdir().unwrap();
        let common = tmp.path().join("main").join(".git");
        let wt_git = common.join("worktrees").join("lane");
        std::fs::create_dir_all(&wt_git).unwrap();
        std::fs::create_dir_all(common.join("refs").join("heads")).unwrap();
        let sha = "0123456789abcdef0123456789abcdef01234567";
        std::fs::write(
            common.join("packed-refs"),
            format!("# pack\n{sha} refs/heads/feature\n"),
        )
        .unwrap();
        std::fs::write(wt_git.join("commondir"), "../..\n").unwrap();
        std::fs::write(wt_git.join("HEAD"), "ref: refs/heads/feature\n").unwrap();
        let wt = tmp.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", wt_git.display())).unwrap();
        let (branch, head) = head_of(&wt);
        assert_eq!(branch.as_deref(), Some("feature"));
        assert_eq!(head.as_deref(), Some(sha));
        // A loose ref wins over the packed one.
        let newer = "fedcba9876543210fedcba9876543210fedcba98";
        std::fs::write(common.join("refs").join("heads").join("feature"), format!("{newer}\n")).unwrap();
        assert_eq!(head_of(&wt).1.as_deref(), Some(newer));
        // A detached head names no branch.
        std::fs::write(wt_git.join("HEAD"), format!("{sha}\n")).unwrap();
        assert_eq!(head_of(&wt), (None, Some(sha.to_string())));
    }

    #[test]
    fn json_fields_are_trimmed() {
        let v = serde_json::json!({"a": "  x ", "b": "", "flag": true, "s": "true"});
        assert_eq!(str_field(Some(&v), &["b", "a"]), Some("x"));
        assert_eq!(str_field(Some(&v), &["b"]), None);
        assert!(bool_field(Some(&v), "flag"));
        assert!(bool_field(Some(&v), "s"));
        assert!(!bool_field(Some(&v), "none"));
    }
}
