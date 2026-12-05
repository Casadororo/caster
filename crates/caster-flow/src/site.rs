//! What every op of this crate works with: the project, its trusted config (architecture §4.3), the git
//! environment of the context, slice IDs, shell steps and the ledger.
//!
//! **Git environment.** Every git call and every shell step runs with the git-relevant variables of `ctx.env`:
//! each `GIT_*` variable, `HOME` and `XDG_CONFIG_HOME` the context captured is passed to the child, and each
//! variable of [`GIT_REDIRECTS`] it did not capture is removed. In production `ctx.env` is the process
//! environment, so this changes nothing (a `caster gate run --hook` started by git keeps git's `GIT_INDEX_FILE`);
//! a test builds `ctx.env` from `caster_op::fakes::git_test_env`, so every git call runs under the hermetic
//! environment of architecture §17. A shell step drops the variables that locate a repository ([`GIT_LOCATORS`]):
//! it finds the repository from its own directory, and never acts on a hook's repository from elsewhere.
//!
//! **Trusted config.** A context discovered inside a lane worktree carries that worktree's own `caster.toml`,
//! which the lane may have edited. [`Site::cfg`] is always the main root's copy; [`Site::committed_cfg`] is the
//! copy committed at the integration branch's head, which `accept` and a gate in the integration worktree read.

use caster_contracts::config::{GateVerify, ProjectConfig};
use caster_contracts::ids::SliceId;
use caster_contracts::ledger::{Event, LedgerLine, Role, Source};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{Project, Trusted};
use caster_core::conventions::Conventions;
use caster_core::ids::IdGrammar;
use caster_io::gitx::{Git, GitEnv, scrub_urls};
use caster_io::ledger::{Filter, Ledger};
use caster_io::opsfs::{self, OpsLock};
use caster_io::proc::{self, EnvPolicy, Output, RunOpts};
use caster_io::text::one_line;
use caster_op::{ConfigSource, Ctx, ProjectHandle};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// The variables that would point git at another repository, inject config or fix an identity. A context that
/// did not capture one of them runs git without it (module docs).
pub(crate) const GIT_REDIRECTS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_ATTR_NOSYSTEM",
    "GIT_TEMPLATE_DIR",
    "GIT_QUARANTINE_PATH",
    "GIT_REFLOG_ACTION",
    "GIT_EDITOR",
    "GIT_SEQUENCE_EDITOR",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_AUTHOR_DATE",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_DATE",
    "XDG_CONFIG_HOME",
];

/// How long one plain git call may take before it is killed.
pub(crate) const GIT_TIMEOUT: Duration = Duration::from_secs(300);

/// How many lines of a failed command's output an error or a result carries.
pub(crate) const TAIL_LINES: usize = 20;

/// The git variables of a context: the ones to set and the ones to remove (module docs).
pub(crate) fn git_overlay(ctx: &Ctx) -> (Vec<(String, String)>, Vec<String>) {
    let set: Vec<(String, String)> = ctx
        .env
        .vars
        .iter()
        .filter(|(k, _)| {
            let up = k.to_ascii_uppercase();
            up.starts_with("GIT_") || up == "HOME" || up == "XDG_CONFIG_HOME"
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let remove = GIT_REDIRECTS
        .iter()
        .filter(|k| ctx.env.get(k).is_none())
        .map(|k| (*k).to_string())
        .collect();
    (set, remove)
}

/// The [`GitEnv`] of a context.
pub(crate) fn git_env(ctx: &Ctx) -> GitEnv {
    let (set, remove) = git_overlay(ctx);
    GitEnv::new(set, remove)
}

/// The environment of a shell step (a gate step, a setup step, an acceptance line): this process's environment
/// with the context's git variables, so a step that runs git sees the repository the op sees.
pub(crate) fn child_env(ctx: &Ctx) -> EnvPolicy {
    let (set, remove) = git_overlay(ctx);
    EnvPolicy::Overlay { set, remove }
}

/// The variables that tell git which repository, work tree or index to use. A shell step never inherits them: it
/// runs in its own directory and git finds the repository there. A `caster gate run --hook` started by git in a
/// linked worktree holds an absolute `GIT_DIR`, so a step that starts git elsewhere (a test's `git init` in a
/// scratch dir) would act on the hook's repository instead (found 2026-11-20: a lane commit's gate set
/// `core.bare` on the main checkout). The gate's own git calls keep them ([`git_raw`], [`git_env`]).
pub(crate) const GIT_LOCATORS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_QUARANTINE_PATH",
];

/// The environment of a shell step: [`child_env`] without [`GIT_LOCATORS`].
pub(crate) fn step_env(ctx: &Ctx) -> EnvPolicy {
    let (mut set, mut remove) = git_overlay(ctx);
    set.retain(|(k, _)| !GIT_LOCATORS.iter().any(|l| k.eq_ignore_ascii_case(l)));
    for l in GIT_LOCATORS {
        if !remove.iter().any(|r| r.eq_ignore_ascii_case(l)) {
            remove.push((*l).to_string());
        }
    }
    EnvPolicy::Overlay { set, remove }
}

/// A `USAGE` error for an empty or malformed argument.
pub(crate) fn usage(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
}

/// The role a ledger line written by this invocation names: `CASTER_ROLE`'s hint, else `interactive`.
pub(crate) fn caller_role(ctx: &Ctx) -> Role {
    ctx.env.role_hint.unwrap_or(Role::Interactive)
}

/// A path with forward slashes, the form sh, git and the messages use on every OS.
pub(crate) fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The first `n` characters of a SHA.
pub(crate) fn short(sha: &str, n: usize) -> &str {
    &sha[..sha.len().min(n)]
}

/// Runs git in `dir` with the fixed options of every call (`--no-optional-locks`, `core.quotePath=false`,
/// `LC_ALL=C`, no terminal prompt) and the context's git environment. A nonzero exit is not an error here; a git
/// that cannot start is `GIT_FAILED`.
pub(crate) fn git_raw(ctx: &Ctx, dir: &Path, args: &[&str]) -> Result<Output, CasterError> {
    let mut full: Vec<&str> = vec!["--no-optional-locks", "-c", "core.quotePath=false"];
    full.extend_from_slice(args);
    let (mut set, remove) = git_overlay(ctx);
    set.retain(|(k, _)| {
        !k.eq_ignore_ascii_case("LC_ALL")
            && !k.eq_ignore_ascii_case("GIT_TERMINAL_PROMPT")
            && !k.eq_ignore_ascii_case("GIT_NO_REPLACE_OBJECTS")
    });
    set.push(("LC_ALL".into(), "C".into()));
    set.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
    // Replace refs never stand in for an object (`git replace` would make one commit read as another).
    set.push(("GIT_NO_REPLACE_OBJECTS".into(), "1".into()));
    let opts = RunOpts {
        cwd: Some(dir.to_path_buf()),
        timeout: Some(GIT_TIMEOUT),
        env: EnvPolicy::Overlay { set, remove },
        stdin: None,
    };
    proc::run("git", &full, &opts).map_err(|e| CasterError::new(ErrorCode::GitFailed, e.message))
}

/// Stdout of a git call that must succeed; `GIT_FAILED` with one line of git's stderr otherwise.
pub(crate) fn git_text(ctx: &Ctx, dir: &Path, args: &[&str]) -> Result<String, CasterError> {
    let out = git_raw(ctx, dir, args)?;
    if out.success() {
        return Ok(out.stdout);
    }
    let sub = args
        .iter()
        .find(|a| !a.starts_with('-') && !a.contains('='))
        .copied()
        .unwrap_or("git");
    let why = if out.timed_out {
        "timed out".to_string()
    } else {
        out.stderr
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .map_or_else(|| "no output".to_string(), |l| one_line(&scrub_urls(l), 200))
    };
    Err(CasterError::new(
        ErrorCode::GitFailed,
        format!("git {sub} failed: {why}"),
    ))
}

/// The shell that runs gate steps, setup steps and acceptance lines: `sh` on PATH, else the `sh.exe` that Git for
/// Windows installs next to `git` (architecture §8.3: Git Bash on Windows).
pub(crate) fn sh_program() -> &'static str {
    static SH: OnceLock<String> = OnceLock::new();
    SH.get_or_init(|| {
        let probe = RunOpts {
            timeout: Some(Duration::from_secs(10)),
            ..RunOpts::default()
        };
        if proc::run("sh", &["-c", "exit 0"], &probe).is_ok() {
            return "sh".to_string();
        }
        git_bundled_sh().unwrap_or_else(|| "sh".to_string())
    })
}

/// Git for Windows' own `sh.exe`, found from `git --exec-path` (`<root>/mingw64/libexec/git-core`).
pub(crate) fn git_bundled_sh() -> Option<String> {
    let opts = RunOpts {
        timeout: Some(Duration::from_secs(10)),
        ..RunOpts::default()
    };
    let out = proc::run("git", &["--exec-path"], &opts).ok()?;
    let exec = PathBuf::from(out.stdout.trim());
    let root = exec.ancestors().nth(3)?.to_path_buf();
    ["usr/bin/sh.exe", "bin/sh.exe"]
        .iter()
        .map(|rel| rel.split('/').fold(root.clone(), |p, s| p.join(s)))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// The environment of a shell command run in `dir`: the context's git environment ([`step_env`]), and on Windows the
/// target dir of [`own_target`].
pub(crate) fn sh_env(ctx: &Ctx, dir: &Path) -> EnvPolicy {
    let mut env = step_env(ctx);
    let exe = std::env::current_exe().ok();
    if let (Some(target), EnvPolicy::Overlay { set, .. }) = (own_target(ctx, dir, exe.as_deref()), &mut env) {
        set.retain(|(k, _)| !k.eq_ignore_ascii_case("CARGO_TARGET_DIR"));
        set.push(("CARGO_TARGET_DIR".into(), target.to_string_lossy().into_owned()));
    }
    env
}

/// Runs one shell command with `sh -c` in `dir`, with [`sh_env`] and a timeout.
pub(crate) fn run_sh(ctx: &Ctx, dir: &Path, cmd: &str, timeout: Duration) -> Result<Output, CasterError> {
    let opts = RunOpts {
        cwd: Some(dir.to_path_buf()),
        timeout: Some(timeout),
        env: sh_env(ctx, dir),
        stdin: Some(Vec::new()),
    };
    proc::run(sh_program(), &["-c", cmd], &opts)
}

/// The target dir a command run in `dir` must use instead of cargo's own, when `exe` (this running caster) lives
/// in the target dir cargo would build into there: on Windows a running executable cannot be replaced, so a
/// `cargo test` step would fail to relink it (`cargo run -p caster -- gate run`). The steps then build into
/// `<target>/caster-gate`; `None` elsewhere and on other systems.
pub(crate) fn own_target(ctx: &Ctx, dir: &Path, exe: Option<&Path>) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let exe = exe?;
    let target = match ctx.env.get("CARGO_TARGET_DIR").map(str::trim).filter(|v| !v.is_empty()) {
        Some(t) if Path::new(t).is_absolute() => PathBuf::from(t),
        Some(t) => dir.join(t),
        None => dir.join("target"),
    };
    caster_op::is_within(exe, &target).then(|| target.join("caster-gate"))
}

/// The last `n` lines of a command's output, stdout then stderr, for an error message or a result.
pub(crate) fn tail(out: &Output, n: usize) -> String {
    let mut lines: Vec<&str> = out.stdout.lines().chain(out.stderr.lines()).collect();
    lines.retain(|l| !l.trim().is_empty());
    let start = lines.len().saturating_sub(n);
    scrub_urls(&lines[start..].join("\n"))
}

/// The exit status of a command for a message: `exit 3`, `timed out` or `killed`.
pub(crate) fn status_word(out: &Output) -> String {
    if out.timed_out {
        "timed out".into()
    } else {
        match out.code {
            Some(c) => format!("exit {c}"),
            None => "killed".into(),
        }
    }
}

/// The command string of `gate.verify`: the command itself, or the steps joined with ` && `. Its digest keys
/// `gate.log` (architecture §6.6), in the generated hook and in caster-merge alike.
pub fn verify_command(v: &GateVerify) -> String {
    v.command()
}

/// The integration worktree of a config: `git.integration_worktree` (absolute, or relative to the main root), or
/// the main root when it is empty.
pub(crate) fn integration_dir(cfg: &ProjectConfig, main_root: &Path) -> PathBuf {
    let iw = cfg.git.integration_worktree.trim();
    if iw.is_empty() {
        main_root.to_path_buf()
    } else if Path::new(iw).is_absolute() {
        PathBuf::from(iw)
    } else {
        main_root.join(iw)
    }
}

/// The project an op works in.
pub(crate) struct Site<'a> {
    pub ctx: &'a Ctx,
    pub project: &'a ProjectHandle,
    /// The main root's trusted config (§4.3), never a lane worktree's copy.
    pub cfg: ProjectConfig,
    pub conv: Conventions,
    /// The integration worktree.
    pub integration: PathBuf,
}

impl<'a> Site<'a> {
    /// The project of the context with its trusted config.
    pub fn open(ctx: &'a Ctx) -> Result<Self, CasterError> {
        let project = ctx.project()?;
        let cfg = trusted_cfg(project)?;
        let conv = Conventions::from_project(&cfg)?;
        let integration = integration_dir(&cfg, &project.main_root);
        Ok(Self {
            ctx,
            project,
            cfg,
            conv,
            integration,
        })
    }

    pub fn grammar(&self) -> &IdGrammar {
        self.conv.grammar()
    }

    pub fn main_root(&self) -> &Path {
        &self.project.main_root
    }

    pub fn ops_dir(&self) -> &Path {
        &self.project.ops_dir
    }

    /// The integration branch.
    pub fn branch(&self) -> &str {
        &self.cfg.git.integration_branch
    }

    /// `refs/heads/<integration branch>`.
    pub fn branch_ref(&self) -> String {
        format!("refs/heads/{}", self.branch())
    }

    /// A slice ID argument parsed with the project's grammar; `USAGE` when it is empty or is not an ID.
    pub fn slice(&self, raw: &str) -> Result<SliceId, CasterError> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(usage("give the slice ID"));
        }
        self.grammar().parse(raw).ok_or_else(|| {
            usage(format!(
                "{} is not a slice ID of this project ([ids])",
                one_line(raw, 60)
            ))
        })
    }

    /// Git at `dir` (any directory of a worktree of this repository), under the context's git environment.
    pub fn git_at(&self, dir: &Path) -> Result<Git, CasterError> {
        Ok(Git::open_with(dir, git_env(self.ctx))?.with_timeout(GIT_TIMEOUT))
    }

    /// Git at the integration worktree.
    pub fn integration_git(&self) -> Result<Git, CasterError> {
        self.git_at(&self.integration).map_err(|e| {
            CasterError::new(
                e.code,
                format!("the integration worktree {}: {}", self.integration.display(), e.message),
            )
        })
    }

    /// The worktree the context runs in (the top of the git worktree holding `ctx.cwd`).
    pub fn here(&self) -> Result<Git, CasterError> {
        self.git_at(&self.ctx.cwd)
    }

    /// The config committed at the integration branch's head (`git show <integration>:caster.toml`) and that
    /// commit, the config that enforcement in the integration worktree reads (§4.3). When the file is not
    /// committed yet (or the branch has no commit yet), the main root's trusted copy, with no commit.
    pub fn committed_cfg(&self) -> Result<(ProjectConfig, Option<String>), CasterError> {
        let env = git_env(self.ctx);
        match Project::load_from_git_with(self.main_root(), &self.branch_ref(), &|c| env.apply(c)) {
            Ok(p) => {
                let sha = p
                    .file
                    .to_string_lossy()
                    .split(':')
                    .next()
                    .map(str::to_string)
                    .filter(|s| s.len() >= 7);
                Ok((p.cfg, sha))
            }
            Err(e) if matches!(e.code, ErrorCode::ConfigMissing | ErrorCode::NotFound) => Ok((self.cfg.clone(), None)),
            Err(e) => Err(e),
        }
    }

    /// The brief's path for a slice, repository-relative with forward slashes.
    pub fn brief_rel(&self, id: &str) -> String {
        format!(
            "{}/{id}.md",
            self.cfg
                .paths
                .briefs
                .trim()
                .trim_end_matches(['/', '\\'])
                .replace('\\', "/")
        )
    }

    /// The last commit of the integration branch that changed the brief of `id`, when the brief exists there.
    pub fn brief_commit(&self, id: &str) -> Result<Option<String>, CasterError> {
        let rel = self.brief_rel(id);
        let branch = self.branch_ref();
        let out = git_raw(
            self.ctx,
            self.main_root(),
            &["log", "-1", "--format=%H", &branch, "--", &rel],
        )?;
        if !out.success() {
            // An integration branch without commits holds no brief.
            return Ok(None);
        }
        let sha = out.stdout.trim().to_string();
        if sha.is_empty() {
            return Ok(None);
        }
        let git = self.git_at(self.main_root())?;
        Ok(git.show_file(&sha, &rel)?.map(|_| sha))
    }

    /// The project's ledger.
    pub fn ledger(&self) -> Result<Ledger, CasterError> {
        Ledger::open(self.ops_dir())
    }

    /// The ledger lines that pass `filter`.
    pub fn events(&self, filter: &Filter) -> Result<Vec<LedgerLine>, CasterError> {
        self.ledger()?.read(filter)
    }

    /// The owner acts of the ledger (readers check provenance themselves).
    pub fn owner_acts(&self) -> Result<Vec<LedgerLine>, CasterError> {
        let mut f = Filter::default();
        f.kinds = vec!["owner.act".into()];
        self.events(&f)
    }

    /// Appends an event written by op `op`, under the ops-dir lock.
    pub fn record(&self, op: &str, event: Event) -> Result<(), CasterError> {
        let src = Source::cli(op, caller_role(self.ctx));
        self.ledger()?.append_at(self.ctx.now(), event, src)
    }

    /// [`Site::record`] for a caller that already holds the ops-dir lock.
    pub fn record_held(&self, lock: &OpsLock, op: &str, event: Event) -> Result<(), CasterError> {
        let src = Source::cli(op, caller_role(self.ctx));
        let line = LedgerLine::new(self.ctx.now(), src, event);
        Ledger::open(lock.dir())?.append_line_held(lock, &line)
    }

    /// The ops-dir lock.
    pub fn lock(&self) -> Result<OpsLock, CasterError> {
        opsfs::lock(self.ops_dir())
    }
}

/// The main root's trusted config: the context's own when it came from the main root or the integration branch,
/// else the main root's file (§4.3).
fn trusted_cfg(project: &ProjectHandle) -> Result<ProjectConfig, CasterError> {
    match project.config_source {
        ConfigSource::Worktree => match Project::discover_trusted(&project.main_root)? {
            Trusted::Project(p) => Ok(p.cfg),
            Trusted::KnownInvalid { error, .. } => Err(error),
            _ => Ok(project.config.clone()),
        },
        _ => Ok(project.config.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn shell_steps_never_inherit_a_hooks_repository_variables() {
        let dir = Path::new(if cfg!(windows) { "C:/w/repo" } else { "/w/repo" });
        let mut ctx = caster_op::fakes::ctx(dir);
        let vars = BTreeMap::from([
            ("GIT_DIR".to_string(), "C:/w/main/.git/worktrees/lane".to_string()),
            (
                "GIT_INDEX_FILE".to_string(),
                "C:/w/main/.git/worktrees/lane/index".to_string(),
            ),
            ("GIT_AUTHOR_NAME".to_string(), "Owner".to_string()),
        ]);
        ctx.env = caster_op::EnvFacts::from_vars(vars, false, false);
        let EnvPolicy::Overlay { set, remove } = step_env(&ctx) else {
            panic!("an overlay")
        };
        for l in GIT_LOCATORS {
            assert!(!set.iter().any(|(k, _)| k == l), "{l} is passed: {set:?}");
            assert!(remove.iter().any(|k| k == l), "{l} is not removed: {remove:?}");
        }
        assert!(set.iter().any(|(k, v)| k == "GIT_AUTHOR_NAME" && v == "Owner"));
        // The gate's own git calls still see the hook's repository.
        let (git_set, _) = git_overlay(&ctx);
        assert!(git_set.iter().any(|(k, _)| k == "GIT_DIR"));
    }

    #[test]
    fn gate_steps_build_into_their_own_target_dir_when_caster_runs_from_cargo_s() {
        let dir = Path::new(if cfg!(windows) { "C:/w/repo" } else { "/w/repo" });
        let mut ctx = caster_op::fakes::ctx(dir);
        let inside = dir.join("target").join("debug").join("caster.exe");
        let installed = Path::new(if cfg!(windows) {
            "C:/tools/caster.exe"
        } else {
            "/usr/bin/caster"
        });
        if cfg!(windows) {
            assert_eq!(
                own_target(&ctx, dir, Some(&inside)),
                Some(dir.join("target").join("caster-gate"))
            );
            assert_eq!(own_target(&ctx, dir, Some(installed)), None);
            // A relative CARGO_TARGET_DIR is cargo's, relative to the directory the step runs in.
            let vars = BTreeMap::from([("CARGO_TARGET_DIR".to_string(), "build/t".to_string())]);
            ctx.env = caster_op::EnvFacts::from_vars(vars, false, false);
            let exe = dir.join("build").join("t").join("debug").join("caster.exe");
            assert_eq!(
                own_target(&ctx, dir, Some(&exe)),
                Some(dir.join("build/t").join("caster-gate"))
            );
            assert_eq!(own_target(&ctx, dir, Some(&inside)), None);
        } else {
            assert_eq!(
                own_target(&ctx, dir, Some(&inside)),
                None,
                "only Windows locks a running binary"
            );
        }
    }
}
