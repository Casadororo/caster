//! The scrubbed environment of an executor child (architecture §12.2, layer 3).
//!
//! The child gets a cleared environment holding only:
//!
//! - a few system variables when the primary has them (`SYSTEMROOT`, `WINDIR`, `COMSPEC`, `PATHEXT`, `LANG`,
//!   `TERM`), and the names in `env_pass`, except agent and caster variables and the ones set below;
//! - `HOME` and `USERPROFILE` (and on Windows `APPDATA` and `LOCALAPPDATA`, elsewhere the `XDG_*` dirs) inside
//!   `<exec home>/user/`, never the real home;
//! - `TEMP`, `TMP` and `TMPDIR` in `<exec home>/user/tmp/`, so no temp path leads into the real home either;
//! - the vendor's home variable, `CASTER_SANDBOX=1`, `PYTHONIOENCODING=utf-8` and `GIT_CONFIG_NOSYSTEM=1`;
//! - `PATH`, built from an allowlist: the OS system directories, `path_extra`, the directories of tools the
//!   shim puts on the PATH whole (Windows), then the shim dir.

use crate::paths::{kind_of, shim_dir, tmp_dir, user_dir};
use crate::shim::read_manifest;
use crate::{ChildEnv, ExecEnv};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::Ctx;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// System variables a child keeps when the primary has them. None holds a path into the user's files;
/// `PATHEXT` is how Windows shells resolve a bare command name.
const KEEP: &[&str] = &["SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "LANG", "TERM"];

/// Name prefixes that never pass, whatever `env_pass` says: the agent side's and caster's own.
const NEVER_PREFIXES: &[&str] = &["CLAUDE", "ANTHROPIC", "CASTER_"];

/// The home variable of each adapter's vendor CLI.
pub(crate) fn vendor_home_var(kind: &str) -> Option<&'static str> {
    match kind {
        "kimi" => Some("KIMI_CODE_HOME"),
        "codex" => Some("CODEX_HOME"),
        _ => None,
    }
}

/// Whether a variable name may pass into a child at all.
fn passable(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    !name.is_empty() && !name.contains(['=', '\0']) && !NEVER_PREFIXES.iter().any(|p| up.starts_with(p))
}

/// The OS system directories of the allowlisted PATH.
fn system_dirs(ctx: &Ctx) -> Vec<PathBuf> {
    if cfg!(windows) {
        let root = ctx
            .env
            .get("SYSTEMROOT")
            .or_else(|| ctx.env.get("WINDIR"))
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .unwrap_or(r"C:\Windows");
        let root = PathBuf::from(root);
        vec![
            root.join("System32"),
            root.clone(),
            root.join("System32").join("Wbem"),
            root.join("System32").join("WindowsPowerShell").join("v1.0"),
        ]
    } else {
        ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]
            .iter()
            .map(PathBuf::from)
            .collect()
    }
}

/// See the module docs.
pub(crate) fn child_env(ctx: &Ctx, env: &ExecEnv) -> Result<ChildEnv, CasterError> {
    child_env_with(ctx, env, None)
}

/// [`child_env`] with the shim's tool directories given (`executor install` knows them before it writes the
/// manifest); `None` reads them from the manifest.
pub(crate) fn child_env_with(
    ctx: &Ctx,
    env: &ExecEnv,
    tool_dirs: Option<Vec<PathBuf>>,
) -> Result<ChildEnv, CasterError> {
    if !env.home.is_absolute() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("executor {}: its home must be an absolute path", env.name),
        ));
    }
    let home = env.home.as_path();
    let user = user_dir(home);
    let tmp = tmp_dir(home);
    let shim = shim_dir(home);
    let mut vars: BTreeMap<String, String> = BTreeMap::new();
    for k in KEEP {
        if let Some(v) = ctx.env.get(k) {
            vars.insert((*k).to_string(), v.to_string());
        }
    }
    let mut set: Vec<(String, String)> = vec![
        ("HOME".into(), text(&user)),
        ("USERPROFILE".into(), text(&user)),
        ("TEMP".into(), text(&tmp)),
        ("TMP".into(), text(&tmp)),
        ("TMPDIR".into(), text(&tmp)),
        ("CASTER_SANDBOX".into(), "1".into()),
        ("PYTHONIOENCODING".into(), "utf-8".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ];
    if cfg!(windows) {
        let app = user.join("AppData");
        set.push(("APPDATA".into(), text(&app.join("Roaming"))));
        set.push(("LOCALAPPDATA".into(), text(&app.join("Local"))));
    } else {
        set.push(("XDG_CONFIG_HOME".into(), text(&user.join(".config"))));
        set.push(("XDG_DATA_HOME".into(), text(&user.join(".local").join("share"))));
        set.push(("XDG_STATE_HOME".into(), text(&user.join(".local").join("state"))));
        set.push(("XDG_CACHE_HOME".into(), text(&user.join(".cache"))));
    }
    if let Some(var) = vendor_home_var(&kind_of(ctx, &env.name)) {
        set.push((var.into(), text(home)));
    }
    let fixed: Vec<String> = set
        .iter()
        .map(|(k, _)| k.to_ascii_uppercase())
        .chain(["PATH".to_string()])
        .collect();
    for name in &env.env_pass {
        let name = name.trim();
        if !passable(name) || fixed.contains(&name.to_ascii_uppercase()) {
            continue;
        }
        if let Some(v) = ctx.env.get(name) {
            vars.insert(name.to_string(), v.to_string());
        }
    }
    for (k, v) in set {
        vars.insert(k, v);
    }
    let mut path: Vec<PathBuf> = system_dirs(ctx);
    path.extend(env.path_extra.iter().filter(|p| p.is_absolute()).cloned());
    path.extend(tool_dirs.unwrap_or_else(|| read_manifest(home).dirs()));
    path.push(shim.clone());
    let mut seen: Vec<PathBuf> = Vec::new();
    path.retain(|p| {
        let fresh = !seen.contains(p);
        seen.push(p.clone());
        fresh
    });
    let sep = if cfg!(windows) { ";" } else { ":" };
    vars.insert(
        "PATH".into(),
        path.iter().map(|p| text(p)).collect::<Vec<_>>().join(sep),
    );
    Ok(ChildEnv {
        vars,
        path,
        shim_dir: shim,
        home: user,
    })
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_env_never_passes_agent_or_caster_names() {
        assert!(passable("RUSTUP_HOME"));
        assert!(!passable("CLAUDECODE"));
        assert!(!passable("anthropic_key"));
        assert!(!passable("CASTER_ROLE"));
        assert!(!passable("A=B"));
        assert!(!passable(""));
    }

    #[test]
    fn child_env_names_each_vendor_home() {
        assert_eq!(vendor_home_var("kimi"), Some("KIMI_CODE_HOME"));
        assert_eq!(vendor_home_var("codex"), Some("CODEX_HOME"));
        assert_eq!(vendor_home_var("generic"), None);
    }
}
