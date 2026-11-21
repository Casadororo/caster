//! Where the checks and ops look: the project file and its roots, git, PATH, and the materialised plugin.

use caster_contracts::config::{ProjectConfig, UserConfig};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::PROJECT_FILE;
use caster_io::proc::{self, EnvPolicy, Output, RunOpts};
use caster_op::{ConfigSource, Ctx, EnvFacts};
use serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long one git call of a check may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(60);

/// The variables a git child takes from the captured environment besides every `GIT_*` one: where git reads its
/// user-level files from. In production they equal the inherited values; a test that builds its `EnvFacts` from
/// the hermetic git environment (architecture §17) makes every git call of this crate hermetic.
const GIT_PASS: &[&str] = &["HOME", "XDG_CONFIG_HOME"];

/// Inherited variables that redirect git to another repository or inject config. A child does not inherit one
/// the captured environment lacks (a run from inside a git hook inherits `GIT_DIR` and `GIT_INDEX_FILE`).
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

/// The environment of a child that runs git: the context's git variables over this process's environment, and
/// the redirecting variables the context lacks removed.
pub(crate) fn git_child_env(env: &EnvFacts) -> EnvPolicy {
    let mut set: Vec<(String, String)> = env
        .vars
        .iter()
        .filter(|(k, _)| {
            let up = k.to_ascii_uppercase();
            up.starts_with("GIT_") || GIT_PASS.contains(&up.as_str())
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    set.retain(|(k, _)| !k.eq_ignore_ascii_case("GIT_NO_REPLACE_OBJECTS"));
    set.push(("LC_ALL".into(), "C".into()));
    set.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
    // Replace refs never stand in for an object (`git replace` would make one commit read as another).
    set.push(("GIT_NO_REPLACE_OBJECTS".into(), "1".into()));
    let remove = GIT_REDIRECTS
        .iter()
        .filter(|k| env.get(k).is_none())
        .map(|k| (*k).to_string())
        .collect();
    EnvPolicy::Overlay { set, remove }
}

/// The git environment of a context as a [`caster_io::gitx::GitEnv`], for the `gitx` calls.
pub(crate) fn git_env(env: &EnvFacts) -> caster_io::gitx::GitEnv {
    match git_child_env(env) {
        EnvPolicy::Overlay { set, remove } => caster_io::gitx::GitEnv::new(set, remove),
        _ => caster_io::gitx::GitEnv::default(),
    }
}

/// Runs `git <args>` in `dir` with the context's git environment. A git that cannot start is an error; a nonzero
/// exit is the caller's to read.
pub(crate) fn git_run(ctx: &Ctx, dir: &Path, args: &[&str]) -> Result<Output, CasterError> {
    let mut full: Vec<&str> = vec!["--no-optional-locks", "-c", "core.quotePath=false"];
    full.extend_from_slice(args);
    let opts = RunOpts {
        cwd: Some(dir.to_path_buf()),
        timeout: Some(GIT_TIMEOUT),
        env: git_child_env(&ctx.env),
        stdin: None,
    };
    proc::run("git", &full, &opts)
}

/// The trimmed stdout of a git call that succeeded, else `None`.
pub(crate) fn git_text(ctx: &Ctx, dir: &Path, args: &[&str]) -> Option<String> {
    let out = git_run(ctx, dir, args).ok()?;
    out.success().then(|| out.stdout.trim().to_string())
}

/// A git config value as git resolves it in `dir` (local, then global and system), or `None` when unset.
pub(crate) fn git_config(ctx: &Ctx, dir: &Path, key: &str) -> Option<String> {
    git_text(ctx, dir, &["config", "--get", key]).filter(|v| !v.is_empty())
}

/// What the checks know about the project: its file, its roots and its config (the defaults when it has none or
/// its config is invalid, so that the git checks still run).
#[derive(Debug, Clone)]
pub(crate) struct Site {
    /// The `caster.toml` that was found, if any.
    pub file: Option<PathBuf>,
    /// The directory holding it (inside a lane, the worktree root).
    pub root: Option<PathBuf>,
    /// The main checkout's root: the project's, else the git repository's that holds the current directory.
    pub main_root: Option<PathBuf>,
    pub cfg: ProjectConfig,
}

impl Site {
    /// The site of a context.
    pub(crate) fn of(ctx: &Ctx) -> Self {
        if let Some(p) = &ctx.project {
            let file = p.root.join(PROJECT_FILE);
            return Self {
                file: (p.config_source != ConfigSource::Defaults && file.is_file()).then_some(file),
                root: Some(p.root.clone()),
                main_root: Some(p.main_root.clone()),
                cfg: p.config.clone(),
            };
        }
        let file = find_project_file(&ctx.cwd);
        let root = file.as_ref().and_then(|f| f.parent().map(Path::to_path_buf));
        let start = root.clone().unwrap_or_else(|| ctx.cwd.clone());
        let main_root = main_root_of(ctx, &start);
        // An invalid config still says where the hooks and the integration branch are, when it parses at all.
        let cfg = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| toml::from_str::<ProjectConfig>(&t).ok())
            .unwrap_or_default();
        Self {
            file,
            root,
            main_root,
            cfg,
        }
    }

    /// The directory of the integration branch: `git.integration_worktree` when set, else the main checkout.
    pub(crate) fn integration_dir(&self) -> Option<PathBuf> {
        let main = self.main_root.as_ref()?;
        let w = self.cfg.git.integration_worktree.trim();
        if w.is_empty() {
            return Some(main.clone());
        }
        let p = PathBuf::from(w);
        Some(if p.is_absolute() { p } else { main.join(p) })
    }

    /// `<main_root>/<git.hooks_path>`.
    pub(crate) fn hooks_dir(&self) -> Option<PathBuf> {
        let main = self.main_root.as_ref()?;
        Some(join_rel(main, self.cfg.git.hooks_path.trim()))
    }
}

/// The project file of a context, found without spawning git: the project's own, else the nearest one from the
/// current directory up (an invalid config leaves the context without a project).
pub(crate) fn project_file(ctx: &Ctx) -> Option<PathBuf> {
    match &ctx.project {
        Some(p) => Some(p.root.join(PROJECT_FILE)).filter(|f| f.is_file()),
        None => find_project_file(&ctx.cwd),
    }
}

/// The nearest `caster.toml` from `start` up, stopping at the top of the git worktree (a directory with `.git`).
pub(crate) fn find_project_file(start: &Path) -> Option<PathBuf> {
    for dir in start.ancestors() {
        let f = dir.join(PROJECT_FILE);
        if f.is_file() {
            return Some(f);
        }
        if dir.join(".git").exists() {
            return None;
        }
    }
    None
}

/// The main checkout's root of the repository holding `dir`, from `git rev-parse --git-common-dir`.
fn main_root_of(ctx: &Ctx, dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let common = git_text(ctx, dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common = PathBuf::from(common.lines().next()?.trim());
    match common.parent() {
        Some(parent) if common.file_name().is_some_and(|n| n == ".git") => Some(parent.to_path_buf()),
        _ => None,
    }
}

/// `base` joined with a `/`-separated relative path; an absolute path stands for itself.
pub(crate) fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let p = Path::new(rel);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    rel.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .fold(base.to_path_buf(), |p, s| p.join(s))
}

/// The user config file that applies: the one that was read, else the default location.
pub(crate) fn user_file(ctx: &Ctx) -> Option<PathBuf> {
    ctx.user_file.clone().or_else(caster_core::config::user_config_path)
}

/// `<data_local_dir>/caster`: the parent of the default ops root (architecture §5).
pub(crate) fn default_data_dir() -> Option<PathBuf> {
    caster_core::config::ops_root(&UserConfig::default())
        .parent()
        .map(Path::to_path_buf)
}

/// The directories of `PATH`, in order.
pub(crate) fn path_dirs(env: &EnvFacts) -> Vec<PathBuf> {
    match env.get("PATH") {
        Some(p) => std::env::split_paths(&OsString::from(p))
            .filter(|d| !d.as_os_str().is_empty())
            .collect(),
        None => Vec::new(),
    }
}

/// The file names a command `name` takes on this platform: `PATHEXT` extensions on Windows (only `.exe` and
/// `.com` with `exe_only`, for exec-form commands that need a real executable), the bare name elsewhere.
fn candidates(env: &EnvFacts, name: &str, windows: bool, exe_only: bool) -> Vec<String> {
    if !windows {
        return vec![name.to_string()];
    }
    let has_ext = Path::new(name).extension().is_some();
    let exts: Vec<String> = if exe_only {
        vec![".exe".into(), ".com".into()]
    } else {
        env.get("PATHEXT")
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| e.starts_with('.'))
            .collect()
    };
    let mut out = Vec::new();
    if has_ext {
        let lower = name.to_ascii_lowercase();
        if !exe_only || exts.iter().any(|e| lower.ends_with(e.as_str())) {
            out.push(name.to_string());
        }
    }
    out.extend(exts.iter().map(|e| format!("{name}{e}")));
    out
}

/// Whether `p` is a file this platform would run.
pub(crate) fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Every executable named `name` on `PATH`, in order, as `which -a` lists them.
pub(crate) fn which_all(env: &EnvFacts, name: &str, windows: bool, exe_only: bool) -> Vec<PathBuf> {
    let names = candidates(env, name, windows, exe_only);
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in path_dirs(env) {
        for n in &names {
            let p = dir.join(n);
            if is_executable(&p) && !out.iter().any(|o| caster_op::same_path(o, &p)) {
                out.push(p);
            }
        }
    }
    out
}

/// Where a configured command resolves: a path (absolute, or with a separator) must exist; a bare name is looked
/// up on `PATH`.
pub(crate) fn resolve_command(env: &EnvFacts, cmd: &str, windows: bool) -> Option<PathBuf> {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return None;
    }
    let p = Path::new(cmd);
    if p.is_absolute() || cmd.contains('/') || cmd.contains('\\') {
        return is_executable(p).then(|| p.to_path_buf());
    }
    which_all(env, cmd, windows, true).into_iter().next()
}

/// The caster plugin that `caster setup --plugin local` materialised: its directory and the version its
/// marketplace entry declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalPlugin {
    pub dir: PathBuf,
    pub version: Option<String>,
}

/// The plugin under `<data_dir>/marketplace/`, read from the marketplace manifest
/// (`.claude-plugin/marketplace.json`, the Claude Code layout) and its `caster` entry's `source`.
pub(crate) fn local_plugin(data_dir: &Path) -> Option<LocalPlugin> {
    let market = data_dir.join("marketplace");
    let manifest = [
        market.join(".claude-plugin").join("marketplace.json"),
        market.join("marketplace.json"),
    ]
    .into_iter()
    .find(|p| p.is_file())?;
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&manifest).ok()?).ok()?;
    let entry = v
        .get("plugins")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some("caster"))?;
    let dir = match entry.get("source").and_then(Value::as_str) {
        Some(s) if !s.trim().is_empty() => join_rel(&market, s.trim()),
        _ => market.clone(),
    };
    if !dir.is_dir() {
        return None;
    }
    let version = entry
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            let text = std::fs::read_to_string(dir.join(".claude-plugin").join("plugin.json")).ok()?;
            let pj: Value = serde_json::from_str(&text).ok()?;
            pj.get("version").and_then(Value::as_str).map(str::to_string)
        });
    Some(LocalPlugin { dir, version })
}

/// A short form of an error for evidence: its message, without the code.
pub(crate) fn brief_error(e: &CasterError) -> String {
    caster_io::text::one_line(&e.message, 160)
}

/// `USAGE` with a message.
pub(crate) fn usage(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
}

/// A path for messages.
pub(crate) fn shown(p: &Path) -> String {
    p.display().to_string()
}
