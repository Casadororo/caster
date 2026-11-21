//! caster: the op registry, the context, and the binary's dispatch (architecture §7.14).
//!
//! - [`registry`] registers every op family, in the order adopt, doctor, state, flow, merge, claude, and then the
//!   engine's own ops ([`engine`]).
//! - [`context`] captures the environment once, loads the user config, discovers the project and wires every
//!   provider and doctor check. Providers are wired lazily: building a context runs nothing.
//! - [`hook_main`] and [`mcp_main`] are the `hook` and `mcp serve` paths of the binary; everything else goes to
//!   caster-cli.
//!
//! This crate is one of the few allowed to read the process environment (architecture §2); everything else
//! receives it as [`EnvFacts`].

mod app;
pub mod engine;
mod hook;
mod mcp;

pub use app::{Echo as AppEcho, app_context, app_main, find_app, start_app};
pub use hook::{hook_main, run_guarded};
pub use mcp::{mcp_main, parse_serve_args};

use caster_claude::{ClaudeHome, ClaudeLauncher, ClaudePlugins, ClaudeQuota, ClaudeSessions, ClaudeTranscripts};
use caster_contracts::config::UserConfig;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{Project, Trusted};
use caster_op::{ConfigSource, Ctx, EnvFacts, GlobalOpts, ProjectHandle, Providers, QuotaSource, Registry, same_path};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Every op of architecture §8.2.
pub fn registry() -> Registry {
    let mut r = Registry::new();
    caster_adopt::register(&mut r);
    caster_doctor::register(&mut r);
    caster_state::register(&mut r);
    caster_flow::register(&mut r);
    caster_merge::register(&mut r);
    caster_claude::register(&mut r);
    engine::register(&mut r);
    r
}

/// The context of a CLI or MCP invocation: the project discovered from `-C` or the current directory.
///
/// A missing `caster.toml` leaves `project` empty; an invalid one leaves it empty with the load error in
/// `project_error`, so that `doctor` and `config validate` can still run and report it.
pub fn context(opts: &GlobalOpts) -> Result<Ctx, CasterError> {
    let mut env = EnvFacts::detect();
    // An owner act is possible only from a terminal with no agent marker; then an agent host among the ancestors
    // (a console opened by an agent's child, with the markers stripped) still rules it out (R-OWN-02).
    if env.agent_markers.is_empty() && env.stdin_tty && env.stdout_tty {
        env.agent_ancestor = caster_io::proc::agent_ancestor();
    }
    let cwd = resolve_cwd(opts.project.as_deref())?;
    build(opts, env, cwd, Discovery::Walk)
}

/// The context of an invocation in `dir` (`-C <dir>`, JSON output) from environment facts the caller passes in:
/// the engine's context for its main checkout and its lanes, and its tests' (docs/design/engine.md §2).
pub fn context_in(dir: &Path, env: EnvFacts) -> Result<Ctx, CasterError> {
    let mut opts = GlobalOpts::default();
    opts.json = true;
    opts.project = Some(dir.to_path_buf());
    let cwd = resolve_cwd(Some(dir))?;
    build(&opts, env, cwd, Discovery::Walk)
}

/// The context of a hook: the trusted config of architecture §4.3, found without spawning git. A known project
/// whose config is missing or invalid gets a handle with `ConfigSource::Defaults` and the load error in
/// `project_error`, so the handlers run the universal rules.
pub fn hook_context(cwd: Option<&Path>) -> Result<Ctx, CasterError> {
    hook_context_from(cwd, EnvFacts::detect())
}

/// [`hook_context`] from environment facts the hook captured at its start.
pub(crate) fn hook_context_from(cwd: Option<&Path>, env: EnvFacts) -> Result<Ctx, CasterError> {
    let cwd = resolve_cwd(cwd.filter(|c| c.is_dir()))?;
    let mut opts = GlobalOpts::default();
    opts.json = true;
    build(&opts, env, cwd, Discovery::Trusted)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Discovery {
    /// Walk up to the nearest `caster.toml` (read-only and most ops).
    Walk,
    /// The main root's config, without a git spawn (hooks).
    Trusted,
}

fn resolve_cwd(dir: Option<&Path>) -> Result<PathBuf, CasterError> {
    let here =
        || std::env::current_dir().map_err(|_| CasterError::new(ErrorCode::Io, "cannot read the current directory"));
    match dir {
        Some(d) if d.is_absolute() => Ok(d.to_path_buf()),
        Some(d) => Ok(here()?.join(d)),
        None => here(),
    }
}

/// The secret redactor for op error messages (`caster_op::set_error_redactor`).
fn redact_message(s: &str) -> String {
    caster_doctor::redact_bundle(s, &[]).0
}

fn build(opts: &GlobalOpts, env: EnvFacts, cwd: PathBuf, discovery: Discovery) -> Result<Ctx, CasterError> {
    caster_op::set_error_redactor(redact_message);
    // The flag wins over the variable (architecture §4.3).
    let explicit = opts.config.clone().or_else(|| {
        env.get("CASTER_CONFIG")
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
    });
    let (user, user_file) = caster_core::config::load_user(explicit.as_deref())?;

    let (project, project_error) = match discovery {
        Discovery::Walk => match Project::discover(&cwd) {
            Ok(p) => (Some(p.handle(&user)), None),
            Err(e) if e.code == ErrorCode::ConfigMissing => (None, None),
            Err(e) => (None, Some(e)),
        },
        // A repository the user config lists under `[projects]` is known too (architecture §4.3).
        Discovery::Trusted => match Project::discover_trusted_for(&cwd, &user)? {
            Trusted::Project(p) => (Some(p.handle(&user)), None),
            Trusted::KnownInvalid { main_root, error } => (Some(defaults_handle(&main_root, &user)), Some(error)),
            Trusted::NotAProject => (None, None),
        },
    };

    let home = ClaudeHome::locate(&user, &env);
    let providers = providers(&user, &home);
    let mut ctx = Ctx::new(cwd, env, user, providers);
    ctx.user_file = user_file;
    ctx.claude_home = Some(home.root);
    ctx.project = project;
    ctx.project_error = project_error;
    ctx.plugin_tree = Some(caster_adopt::plugin_tree_hash());
    ctx.opts = opts.clone();
    ctx.checks = Arc::new(caster_doctor::doctor_checks());
    Ok(ctx)
}

/// The handle of a known project whose config did not load: built-in defaults, and the project ID the user
/// config records for this repository, when it records one.
fn defaults_handle(main_root: &Path, user: &UserConfig) -> ProjectHandle {
    let mut cfg = caster_contracts::config::ProjectConfig::default();
    if let Some((id, _)) = user
        .projects
        .iter()
        .find(|(_, p)| !p.repo.trim().is_empty() && same_path(Path::new(p.repo.trim()), main_root))
    {
        cfg.project.id = id.clone();
    }
    let ops_dir = caster_core::config::ops_root(user).join(&cfg.project.id);
    ProjectHandle::new(
        cfg,
        ConfigSource::Defaults,
        main_root.to_path_buf(),
        main_root.to_path_buf(),
        ops_dir,
    )
}

/// The real providers. Constructing them runs nothing: each reads or spawns only when called.
fn providers(user: &UserConfig, home: &ClaudeHome) -> Providers {
    let cli = user.claude.cli.clone();
    let mut quotas: Vec<Arc<dyn QuotaSource>> = Vec::new();
    if user.quota.claude {
        quotas.push(Arc::new(ClaudeQuota::new(home.clone())));
    }
    Providers {
        sessions: Arc::new(ClaudeSessions::new(home.clone(), cli.clone())),
        quotas,
        transcripts: Arc::new(ClaudeTranscripts),
        plugins: Arc::new(ClaudePlugins::new(cli.clone())),
        launcher: Arc::new(ClaudeLauncher::new(cli)),
        gate: Arc::new(caster_flow::FlowGate),
        policy: Arc::new(caster_hooks::HooksPolicy),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_cwd_joins_a_relative_project_dir() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(resolve_cwd(Some(tmp.path())).unwrap(), tmp.path());
        let rel = resolve_cwd(Some(Path::new("sub"))).unwrap();
        assert!(rel.is_absolute() && rel.ends_with("sub"));
    }

    #[test]
    fn doctor_has_no_executor_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let mut opts = GlobalOpts::default();
        opts.config = Some(tmp.path().join("missing-config.toml"));
        let env = EnvFacts::from_vars(Default::default(), false, false);
        let ctx = build(&opts, env, tmp.path().to_path_buf(), Discovery::Walk).unwrap();
        assert!(ctx.checks.iter().all(|check| !check.id().starts_with("EXE")));
    }
}
