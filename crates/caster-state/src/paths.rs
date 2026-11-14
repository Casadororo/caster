//! Where the state lives: the integration worktree, project files and ops files, the quota cache, and the
//! environment every git call of this crate runs with.

use caster_contracts::config::UserConfig;
use caster_io::gitx::GitEnv;
use caster_op::{EnvFacts, ProjectHandle};
use std::path::{Path, PathBuf};

/// The variables a git child gets from the captured environment: every `GIT_*` variable, and the ones git reads its
/// user-level files and locale from. In production these equal the inherited values; a test that builds its
/// `EnvFacts` from the hermetic git environment (architecture §17) makes every git call of this crate hermetic.
const GIT_PASS: &[&str] = &["HOME", "XDG_CONFIG_HOME", "LC_ALL"];

/// The inherited variables that redirect git to another repository or inject config. A child does not inherit
/// one the captured environment lacks (a test run from inside a git hook inherits `GIT_DIR` and `GIT_INDEX_FILE`).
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
pub fn git_env(env: &EnvFacts) -> GitEnv {
    let set: Vec<(String, String)> = env
        .vars
        .iter()
        .filter(|(k, _)| k.starts_with("GIT_") || GIT_PASS.iter().any(|p| p.eq_ignore_ascii_case(k)))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let remove: Vec<&str> = GIT_REDIRECTS.iter().copied().filter(|k| env.get(k).is_none()).collect();
    GitEnv::new(set, remove)
}

/// The directory of the integration branch: `git.integration_worktree` when set (relative to the main root), else
/// the main checkout.
pub fn integration_dir(p: &ProjectHandle) -> PathBuf {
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

/// A configured project path: `@ops/<rest>` lives in the ops dir, anything else in the integration worktree.
pub fn project_path(p: &ProjectHandle, rel: &str) -> PathBuf {
    let rel = rel.trim();
    match rel.strip_prefix("@ops/") {
        Some(rest) => join_rel(&p.ops_dir, rest),
        None => join_rel(&integration_dir(p), rel),
    }
}

/// `base` joined with a `/`-separated relative path.
pub(crate) fn join_rel(base: &Path, rel: &str) -> PathBuf {
    rel.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .fold(base.to_path_buf(), |p, s| p.join(s))
}

/// The quota cache, numbers only (architecture §5): `<data_local_dir>/caster/quota`, the sibling of the default ops
/// root. With a configured `ops.root` it is `<ops.root>/.quota` (a dot dir, which no project ID can name).
pub fn quota_dir(user: &UserConfig) -> PathBuf {
    let root = caster_core::config::ops_root(user);
    if user.ops.root.trim().is_empty() {
        match root.parent() {
            Some(parent) => parent.join("quota"),
            None => root.join(".quota"),
        }
    } else {
        root.join(".quota")
    }
}

/// This machine's name, as run locks record it.
pub(crate) fn host(env: &EnvFacts) -> String {
    ["COMPUTERNAME", "HOSTNAME", "HOST"]
        .iter()
        .filter_map(|k| env.get(k))
        .map(str::trim)
        .find(|v| !v.is_empty())
        .unwrap_or("")
        .to_string()
}

/// The owner's login name, for a TTY provenance.
pub(crate) fn user_name(env: &EnvFacts) -> String {
    ["USERNAME", "USER", "LOGNAME"]
        .iter()
        .filter_map(|k| env.get(k))
        .map(str::trim)
        .find(|v| !v.is_empty())
        .unwrap_or("owner")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn state_git_env_passes_git_vars_and_drops_redirects() {
        let mut vars = BTreeMap::new();
        vars.insert("GIT_CONFIG_GLOBAL".to_string(), "/dev/null".to_string());
        vars.insert("HOME".to_string(), "/tmp/h".to_string());
        vars.insert("PATH".to_string(), "/bin".to_string());
        let env = EnvFacts::from_vars(vars, false, false);
        let g = git_env(&env);
        let mut cmd = std::process::Command::new("git");
        g.apply(&mut cmd);
        let envs: BTreeMap<String, Option<String>> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(envs.get("GIT_CONFIG_GLOBAL"), Some(&Some("/dev/null".to_string())));
        assert_eq!(envs.get("HOME"), Some(&Some("/tmp/h".to_string())));
        assert_eq!(envs.get("GIT_DIR"), Some(&None), "a redirect the facts lack is removed");
        assert!(!envs.contains_key("PATH"));
    }

    #[test]
    fn state_project_paths_resolve_ops_and_repo() {
        let mut cfg = caster_contracts::config::ProjectConfig::default();
        cfg.project.id = "p".into();
        let h = ProjectHandle::new(
            cfg,
            caster_op::ConfigSource::MainRoot,
            PathBuf::from("/r"),
            PathBuf::from("/r"),
            PathBuf::from("/ops/p"),
        );
        assert_eq!(
            project_path(&h, "@ops/questions.md"),
            Path::new("/ops/p").join("questions.md")
        );
        assert_eq!(
            project_path(&h, "docs/process/plan.toml"),
            Path::new("/r").join("docs").join("process").join("plan.toml")
        );
    }
}
