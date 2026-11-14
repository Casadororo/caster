//! Where adoption writes, and the environment of the git calls it makes.
//!
//! - The project's transactions are journaled in `<ops>/txn/` and the machine's in `<data_local_dir>/caster/txn/`
//!   (architecture §5). With a configured `ops.root`, the machine dir is `<ops.root>/.machine` (a dot dir, which
//!   no project ID can name), so a test or a portable setup keeps everything under one root.
//! - What `init` and `setup` added is recorded beside the journals, in `adopt/` (see [`crate::record`]), so
//!   `uninstall` removes exactly that.

use caster_contracts::config::{ProjectConfig, UserConfig};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::PROJECT_FILE;
use caster_io::gitx::GitEnv;
use caster_io::proc::{self, EnvPolicy, Output, RunOpts};
use caster_op::{Ctx, EnvFacts};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The variables a git child gets from the captured environment besides every `GIT_*` one: those git reads its
/// user-level files and locale from. In production they equal the inherited values; a test that builds its
/// `EnvFacts` from the hermetic git environment (architecture §17) makes every git call of this crate hermetic.
const GIT_PASS: &[&str] = &["HOME", "XDG_CONFIG_HOME", "LC_ALL"];

/// The inherited variables that redirect git to another repository or inject config. A child does not inherit
/// one the captured environment lacks (a test run from inside a git hook inherits `GIT_DIR`).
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

/// How long one git call of this crate may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(60);

/// The git variables of an environment: the ones to set and the ones to remove.
fn git_overlay(env: &EnvFacts) -> (Vec<(String, String)>, Vec<String>) {
    let set = env
        .vars
        .iter()
        .filter(|(k, _)| {
            let up = k.to_ascii_uppercase();
            up.starts_with("GIT_") || GIT_PASS.iter().any(|p| p.eq_ignore_ascii_case(k))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let remove = GIT_REDIRECTS
        .iter()
        .filter(|k| env.get(k).is_none())
        .map(|k| (*k).to_string())
        .collect();
    (set, remove)
}

/// The [`GitEnv`] of an environment, for `Git` handles and transaction git config steps.
pub(crate) fn git_env(env: &EnvFacts) -> GitEnv {
    let (set, remove) = git_overlay(env);
    GitEnv::new(set, remove)
}

/// Runs `git <args>` in `dir` with the environment's git variables, `LC_ALL=C` and no terminal prompt.
pub(crate) fn git(env: &EnvFacts, dir: &Path, args: &[&str]) -> Result<Output, CasterError> {
    let (mut set, remove) = git_overlay(env);
    set.retain(|(k, _)| !k.eq_ignore_ascii_case("LC_ALL") && !k.eq_ignore_ascii_case("GIT_TERMINAL_PROMPT"));
    set.push(("LC_ALL".into(), "C".into()));
    set.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
    let mut all = vec!["--no-optional-locks", "-c", "core.quotePath=false"];
    all.extend_from_slice(args);
    let opts = RunOpts {
        cwd: Some(dir.to_path_buf()),
        timeout: Some(GIT_TIMEOUT),
        env: EnvPolicy::Overlay { set, remove },
        ..RunOpts::default()
    };
    proc::run("git", &all, &opts).map_err(|e| CasterError::new(ErrorCode::GitFailed, e.message))
}

/// The single value of a git config key in a config file; `None` when unset.
pub(crate) fn config_get(env: &EnvFacts, file: &Path, key: &str) -> Result<Option<String>, CasterError> {
    let dir = file.parent().unwrap_or(Path::new("."));
    let path = file.to_string_lossy();
    let out = git(env, dir, &["config", "--file", &path, "--get", key])?;
    match out.code {
        Some(0) => Ok(Some(out.stdout.trim_end_matches(['\r', '\n']).to_string())),
        Some(1) => Ok(None),
        _ => Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("git config --get {key} failed: {}", first_line(&out.stderr)),
        )),
    }
}

/// Unsets a git config key in a config file; an unset key is no error.
// CR: caster-io::fsx::Txn::git_config_unset — until a transaction can journal an unset, `uninstall` unsets the
// keys `init` added after its own transaction applied.
pub(crate) fn config_unset(env: &EnvFacts, file: &Path, key: &str) -> Result<(), CasterError> {
    let dir = file.parent().unwrap_or(Path::new("."));
    let path = file.to_string_lossy();
    let out = git(env, dir, &["config", "--file", &path, "--unset", key])?;
    if out.success() || out.code == Some(5) {
        Ok(())
    } else {
        Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("git config --unset {key} failed: {}", first_line(&out.stderr)),
        ))
    }
}

/// Sets a git config key in a config file.
// CR: caster-io::fsx::Txn::git_config_unset — the other half of the shim above: `rollback` of an `uninstall`
// sets again the keys that uninstall unset outside its transaction.
pub(crate) fn config_set(env: &EnvFacts, file: &Path, key: &str, value: &str) -> Result<(), CasterError> {
    let dir = file.parent().unwrap_or(Path::new("."));
    let path = file.to_string_lossy();
    let out = git(env, dir, &["config", "--file", &path, key, value])?;
    if out.success() {
        Ok(())
    } else {
        Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("git config {key} failed: {}", first_line(&out.stderr)),
        ))
    }
}

/// The effective value of a path-valued git config key in a repository (every scope, `~/` expanded as git
/// expands it); `None` when unset.
pub(crate) fn config_effective_path(env: &EnvFacts, dir: &Path, key: &str) -> Result<Option<String>, CasterError> {
    let out = git(env, dir, &["config", "--type=path", "--get", key])?;
    match out.code {
        Some(0) => Ok(Some(out.stdout.trim_end_matches(['\r', '\n']).to_string())),
        Some(1) => Ok(None),
        _ => Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("git config --get {key} failed: {}", first_line(&out.stderr)),
        )),
    }
}

fn first_line(s: &str) -> String {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("no output")
        .to_string()
}

/// The machine's caster dir: `<data_local_dir>/caster` (the parent of the default ops root), or
/// `<ops.root>/.machine` when `ops.root` is configured.
pub fn machine_dir(user: &UserConfig) -> PathBuf {
    let root = caster_core::config::ops_root(user);
    if user.ops.root.trim().is_empty() {
        match root.parent() {
            Some(parent) => parent.to_path_buf(),
            None => root.join(".machine"),
        }
    } else {
        root.join(".machine")
    }
}

/// The local marketplace the embedded plugin is materialised in (architecture §10.1).
pub fn marketplace_dir(user: &UserConfig) -> PathBuf {
    machine_dir(user).join("marketplace")
}

/// The journal of machine transactions (`setup`, `uninstall --scope machine`).
pub fn machine_journal(user: &UserConfig) -> PathBuf {
    machine_dir(user).join("txn")
}

/// The journal of a project's transactions (`init`, `uninstall --scope project`).
pub fn project_journal(ops_dir: &Path) -> PathBuf {
    ops_dir.join("txn")
}

/// A project's ops dir: `<ops.root>/<id>/`.
pub(crate) fn ops_dir_of(user: &UserConfig, id: &str) -> PathBuf {
    caster_core::config::ops_root(user).join(id)
}

/// The project of a context, even when its config does not validate: the handle's main root and ops dir, or the
/// `caster.toml` found by walking up from `cwd`, read leniently (an `init` with an empty `gate.verify` leaves a
/// config the strict loader refuses, and `uninstall` and `rollback` must still find its ops dir). Without any
/// `caster.toml` (after a rollback of `init`), the repository's project is the one the user config lists for it,
/// else the ID `init` gives its directory when that ops dir exists.
pub(crate) fn lenient_project(ctx: &Ctx) -> Option<(PathBuf, String, PathBuf)> {
    if let Some(p) = &ctx.project {
        return Some((p.main_root.clone(), p.id.clone(), p.ops_dir.clone()));
    }
    let start = std::path::absolute(&ctx.cwd).ok()?;
    let top = caster_io::fsx::worktree_root(&start);
    for dir in start.ancestors() {
        let file = dir.join(PROJECT_FILE);
        if file.is_file() {
            let cfg = read_config_lenient(&file).ok()?;
            let id = cfg.project.id.trim().to_string();
            if id.is_empty() {
                return None;
            }
            let ops = ops_dir_of(&ctx.user, &id);
            return Some((dir.to_path_buf(), id, ops));
        }
        if top.as_deref() == Some(dir) {
            break;
        }
    }
    let top = top?;
    if let Some((id, _)) = ctx
        .user
        .projects
        .iter()
        .find(|(_, p)| !p.repo.trim().is_empty() && caster_op::same_path(Path::new(p.repo.trim()), &top))
    {
        return Some((top, id.clone(), ops_dir_of(&ctx.user, id)));
    }
    let id = crate::init::slug(&top.file_name()?.to_string_lossy());
    let ops = ops_dir_of(&ctx.user, &id);
    ops.is_dir().then_some((top, id, ops))
}

/// A `caster.toml` read with serde defaults only: no preset layering and no validation.
pub(crate) fn read_config_lenient(file: &Path) -> Result<ProjectConfig, CasterError> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", file.display(), e.kind())))?;
    toml::from_str(&text).map_err(|e| {
        CasterError::new(ErrorCode::ConfigInvalid, format!("{}: {}", file.display(), e.message()))
            .with_run("caster config validate")
    })
}

/// The user config file `setup` writes: the one that was read, else `--config`, else `CASTER_CONFIG`, else the
/// platform's `<config_dir>/caster/config.toml`.
pub(crate) fn user_config_file(ctx: &Ctx) -> Result<PathBuf, CasterError> {
    ctx.user_file
        .clone()
        .or_else(|| ctx.opts.config.clone())
        .or_else(|| {
            ctx.env
                .get("CASTER_CONFIG")
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .or_else(caster_core::config::user_config_path)
        .ok_or_else(|| {
            CasterError::new(
                ErrorCode::ConfigMissing,
                "no user config location: set CASTER_CONFIG or pass --config",
            )
        })
}

/// A path with forward slashes, as configs and plans show it on every OS.
pub(crate) fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// `path` relative to `root` with forward slashes, or the whole path (forward slashes) when it is elsewhere.
pub(crate) fn rel(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(r) if !r.as_os_str().is_empty() => fwd(r),
        _ => fwd(path),
    }
}

/// `base` joined with a `/`-separated relative path.
pub(crate) fn join_rel(base: &Path, rel: &str) -> PathBuf {
    rel.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .fold(base.to_path_buf(), |p, s| p.join(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn adopt_git_env_passes_git_vars_and_drops_redirects() {
        let mut vars = BTreeMap::new();
        vars.insert("GIT_CONFIG_GLOBAL".to_string(), "/dev/null".to_string());
        vars.insert("HOME".to_string(), "/scratch".to_string());
        vars.insert("PATH".to_string(), "/bin".to_string());
        let env = EnvFacts::from_vars(vars, false, false);
        let (set, remove) = git_overlay(&env);
        assert!(set.iter().any(|(k, _)| k == "GIT_CONFIG_GLOBAL"));
        assert!(set.iter().any(|(k, _)| k == "HOME"));
        assert!(
            !set.iter().any(|(k, _)| k == "PATH"),
            "only git's variables are set explicitly"
        );
        assert!(remove.iter().any(|k| k == "GIT_DIR"));
        assert!(
            !remove.iter().any(|k| k == "GIT_CONFIG_GLOBAL"),
            "a captured variable is kept"
        );
    }

    #[test]
    fn adopt_machine_dir_follows_the_ops_root() {
        let mut user = UserConfig::default();
        user.ops.root = "/somewhere/ops".into();
        assert_eq!(machine_dir(&user), PathBuf::from("/somewhere/ops").join(".machine"));
        assert_eq!(
            marketplace_dir(&user),
            PathBuf::from("/somewhere/ops").join(".machine").join("marketplace")
        );
        let default = UserConfig::default();
        let ops = caster_core::config::ops_root(&default);
        assert_eq!(Some(machine_dir(&default).as_path()), ops.parent());
    }

    #[test]
    fn adopt_rel_paths_use_forward_slashes() {
        let root = Path::new("/r");
        assert_eq!(rel(root, &root.join("a").join("b.md")), "a/b.md");
        assert_eq!(
            join_rel(root, "docs/process/x.md"),
            root.join("docs").join("process").join("x.md")
        );
    }
}
