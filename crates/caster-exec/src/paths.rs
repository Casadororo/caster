//! Where an executor's files live, and which executor an op names (architecture §4.2, §5, §12.2).
//!
//! The executor home holds, besides the vendor's own files:
//!
//! | Path | Contents |
//! |---|---|
//! | `<home>/caster/caster-guard[.exe]` | the guard copy |
//! | `<home>/caster/guard-policy.json` | the guard's `GuardSpec` |
//! | `<home>/caster/bin/` | the PATH shim |
//! | `<home>/caster/shim.json` | what `executor install` put on the PATH, for `child_env` |
//! | `<home>/caster/launch.sh` or `launch.cmd` | a launcher with the run's environment, for logging the CLI in |
//! | `<home>/caster/txn/` | the install's journal (vendor config backups stay in the vendor home) |
//! | `<home>/user/` | the child's `HOME`, with a minimal `.gitconfig` and `tmp/` |

use crate::ExecEnv;
use caster_contracts::config::{ProjectConfig, UserExecutor};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, ProjectHandle, expand_home, is_within};
use std::path::{Path, PathBuf};

/// The adapter kinds.
pub const KINDS: &[&str] = &["kimi", "codex", "generic"];

/// `<home>/caster/`: everything `executor install` writes besides the vendor config and the child's home.
pub fn caster_dir(home: &Path) -> PathBuf {
    home.join("caster")
}

/// `<home>/caster/bin/`: the PATH shim.
pub fn shim_dir(home: &Path) -> PathBuf {
    caster_dir(home).join("bin")
}

/// `<home>/user/`: the child's `HOME` and `USERPROFILE`.
pub fn user_dir(home: &Path) -> PathBuf {
    home.join("user")
}

/// `<home>/user/tmp/`: the child's `TEMP`, `TMP` and `TMPDIR`.
pub fn tmp_dir(home: &Path) -> PathBuf {
    user_dir(home).join("tmp")
}

/// `<home>/caster/guard-policy.json`.
pub fn policy_path(home: &Path) -> PathBuf {
    caster_dir(home).join("guard-policy.json")
}

/// `<home>/caster/caster-guard[.exe]`.
pub fn guard_path(home: &Path) -> PathBuf {
    caster_dir(home).join(format!("caster-guard{}", std::env::consts::EXE_SUFFIX))
}

/// `<home>/caster/shim.json`.
pub fn shim_manifest(home: &Path) -> PathBuf {
    caster_dir(home).join("shim.json")
}

/// `<home>/caster/txn/`: the install's journal.
pub fn journal_dir(home: &Path) -> PathBuf {
    caster_dir(home).join("txn")
}

/// `<ops>/runs/<name>/`.
pub fn runs_dir(ops: &Path, name: &str) -> PathBuf {
    ops.join("runs").join(name)
}

/// The executor branch `<name>/<ID>`.
pub fn branch(name: &str, id: &str) -> String {
    format!("{name}/{id}")
}

/// The primary's ref of fetched executor work, `refs/caster/<name>/<ID>`.
pub fn fetched_ref(name: &str, id: &str) -> String {
    format!("refs/caster/{name}/{id}")
}

/// An executor as both configs describe it: the machine entry and the project's permission.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Resolved {
    pub env: ExecEnv,
    /// The adapter: `kimi`, `codex` or `generic`.
    pub kind: String,
    /// `[[executors]] quota`.
    pub quota: bool,
}

/// The machine entry (`[[executors]]`) of `name` for the context's project: the first entry with that name whose
/// `project` is empty or the project's ID.
pub fn machine_entry<'a>(ctx: &'a Ctx, name: &str) -> Option<&'a UserExecutor> {
    let id = ctx.project.as_ref().map(|p| p.id.as_str());
    ctx.user
        .executors
        .iter()
        .find(|e| e.name == name && (e.project.is_empty() || Some(e.project.as_str()) == id))
}

/// The adapter kind of an executor: its machine entry's `kind`, else its name when that is a kind.
pub fn kind_of(ctx: &Ctx, name: &str) -> String {
    match machine_entry(ctx, name) {
        Some(e) if !e.kind.trim().is_empty() => e.kind.trim().to_string(),
        _ if KINDS.contains(&name) => name.to_string(),
        _ => "generic".to_string(),
    }
}

/// The executor `name` of the context's project: allowed by the project (`[executors.<name>] enabled`),
/// configured on this machine (`[[executors]]`), with absolute clone and home paths that lie outside the
/// primary's repository, ops dir and agent home.
pub fn resolve(ctx: &Ctx, name: &str) -> Result<Resolved, CasterError> {
    let p = ctx.project()?;
    let name = name.trim();
    if name.is_empty() {
        return Err(CasterError::new(ErrorCode::Usage, "name an executor"));
    }
    let allowed = p.config.executors.get(name).filter(|x| x.enabled).ok_or_else(|| {
        CasterError::new(
            ErrorCode::NotFound,
            format!("executor {name} is not allowed by this project: [executors.{name}] enabled = true in caster.toml"),
        )
    })?;
    let entry = machine_entry(ctx, name).ok_or_else(|| {
        CasterError::new(
            ErrorCode::NotFound,
            format!("executor {name} is not configured on this machine: add an [[executors]] entry to the user config"),
        )
        .with_run("caster config paths")
    })?;
    let kind = if entry.kind.trim().is_empty() {
        "generic".to_string()
    } else {
        entry.kind.trim().to_string()
    };
    if !KINDS.contains(&kind.as_str()) {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("executor {name}: unknown kind {kind:?} (kimi, codex or generic)"),
        ));
    }
    let home_dir = ctx.env.home();
    let path = |what: &str, raw: &str| {
        expand_home(raw.trim(), home_dir.as_deref()).ok_or_else(|| {
            CasterError::new(
                ErrorCode::ConfigInvalid,
                format!("executor {name}: `{what}` must be an absolute path (or start with ~/)"),
            )
        })
    };
    let env = ExecEnv {
        name: name.to_string(),
        clone: path("clone", &entry.clone)?,
        home: path("home", &entry.home)?,
        cli: if entry.cli.trim().is_empty() {
            kind.clone()
        } else {
            entry.cli.trim().to_string()
        },
        project: allowed.clone(),
        integration: p.config.git.integration_branch.clone(),
        tools: allowed.tools.clone(),
        path_extra: entry
            .path_extra
            .iter()
            .filter(|d| !d.trim().is_empty())
            .map(|d| path("path_extra", d))
            .collect::<Result<_, _>>()?,
        env_pass: entry.env_pass.clone(),
    };
    check_placement(ctx, p, &env)?;
    Ok(Resolved {
        env,
        kind,
        quota: entry.quota,
    })
}

/// Refuses a clone or home inside the primary's repository, its ops dir or the agent home, and a clone and home
/// inside each other: the executor's world must not contain the primary's.
fn check_placement(ctx: &Ctx, p: &ProjectHandle, env: &ExecEnv) -> Result<(), CasterError> {
    let mut forbidden: Vec<(&str, PathBuf)> = vec![
        ("the primary repository", p.main_root.clone()),
        ("the primary repository", p.root.clone()),
        ("the ops dir", p.ops_dir.clone()),
        ("the ops root", caster_core::config::ops_root(&ctx.user)),
    ];
    if let Some(h) = &ctx.claude_home {
        forbidden.push(("the agent home", h.clone()));
    }
    for (what, path) in [("clone", &env.clone), ("home", &env.home)] {
        for (name, root) in &forbidden {
            if !root.as_os_str().is_empty() && (is_within(path, root) || is_within(root, path)) {
                return Err(CasterError::new(
                    ErrorCode::ConfigInvalid,
                    format!(
                        "executor {}: its {what} {} overlaps {name}; it must live apart from the primary",
                        env.name,
                        path.display()
                    ),
                ));
            }
        }
    }
    if is_within(&env.clone, &env.home) || is_within(&env.home, &env.clone) {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "executor {}: the clone and the home must not contain each other",
                env.name
            ),
        ));
    }
    Ok(())
}

/// The project config of a context, or the defaults outside a project.
pub fn project_config(ctx: &Ctx) -> ProjectConfig {
    ctx.project.as_ref().map(|p| p.config.clone()).unwrap_or_default()
}

/// The scratch dir of a slice inside a work tree: `paths.scratch` with `{id}` filled (`build/<ID>`).
pub fn scratch_rel(cfg: &ProjectConfig, id: &str) -> String {
    let raw = cfg.paths.scratch.trim();
    let raw = if raw.is_empty() { "build/{id}" } else { raw };
    raw.replace("{id}", id).trim_matches('/').to_string()
}

/// This machine's name, as the run lock records it: `COMPUTERNAME`, `HOSTNAME` or `HOST`.
pub fn host(ctx: &Ctx) -> String {
    ["COMPUTERNAME", "HOSTNAME", "HOST"]
        .iter()
        .filter_map(|k| ctx.env.get(k))
        .map(str::trim)
        .find(|v| !v.is_empty())
        .unwrap_or("")
        .to_string()
}

/// A path with forward slashes, for files the executor's tools read (git config, the guard policy's twin).
pub fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_paths_live_under_the_home() {
        let home = Path::new("/x/home");
        assert_eq!(shim_dir(home), home.join("caster").join("bin"));
        assert_eq!(tmp_dir(home), home.join("user").join("tmp"));
        assert!(
            guard_path(home)
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("caster-guard"))
        );
        assert_eq!(branch("kimi", "G1-S2"), "kimi/G1-S2");
        assert_eq!(fetched_ref("kimi", "G1-S2"), "refs/caster/kimi/G1-S2");
        let mut cfg = ProjectConfig::default();
        assert_eq!(scratch_rel(&cfg, "T5"), "build/T5");
        cfg.paths.scratch = "/tmp-work/{id}/".into();
        assert_eq!(scratch_rel(&cfg, "T5"), "tmp-work/T5");
    }
}
