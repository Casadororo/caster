//! The git calls of this crate that `caster_io::gitx` does not model (clone, config, branch), run with the
//! context's git environment: the `GIT_*` variables and the home of the invocation, so tests stay hermetic
//! (architecture §17) and the primary's credential helper serves the clone's fetches.
//!
//! The executor can write its clone's repository config and its hooks dir, and caster runs git in that clone
//! with the primary's environment. So every call of this crate (and every [`git_env`] call through
//! `caster_io::gitx`) runs no hook and no fsmonitor command ([`OVERRIDES`], command-line config, which beats the
//! repository's), and [`check_clone_config`] refuses a clone whose own config holds any key outside what
//! `git clone` and `executor clone` write: filters, credential helpers, URL rewrites, transport commands and
//! includes are how a repository config makes git run a program.

use crate::ExecEnv;
use caster_contracts::{CasterError, ErrorCode};
use caster_io::gitx::{GitEnv, scrub_urls};
use caster_io::proc::{self, EnvPolicy, RunOpts};
use caster_io::text::one_line;
use caster_op::Ctx;
use std::path::Path;
use std::time::Duration;

/// The config every git call of this crate runs with: no hook (a hooks dir that cannot exist) and no fsmonitor.
pub(crate) const OVERRIDES: &[(&str, &str)] = &[("core.hooksPath", "/dev/null"), ("core.fsmonitor", "false")];

/// Variables that point git at another repository or inject config; removed unless the context sets them.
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

/// Non-`GIT_` variables git reads for the user's own config.
const GIT_PASS: &[&str] = &["HOME", "XDG_CONFIG_HOME", "USERPROFILE"];

/// How long one git call may take (a clone of a large repository included).
const GIT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// The variables a git call of this context sets and removes.
fn overlay(ctx: &Ctx) -> (Vec<(String, String)>, Vec<String>) {
    let mut set: Vec<(String, String)> = ctx
        .env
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
    // The overrides go after any command-line config the context already passes through the environment.
    let base = ctx
        .env
        .get("GIT_CONFIG_COUNT")
        .and_then(|n| n.trim().parse::<usize>().ok())
        .unwrap_or(0);
    set.retain(|(k, _)| !k.eq_ignore_ascii_case("GIT_CONFIG_COUNT"));
    for (i, (k, v)) in OVERRIDES.iter().enumerate() {
        set.push((format!("GIT_CONFIG_KEY_{}", base + i), (*k).to_string()));
        set.push((format!("GIT_CONFIG_VALUE_{}", base + i), (*v).to_string()));
    }
    set.push(("GIT_CONFIG_COUNT".into(), (base + OVERRIDES.len()).to_string()));
    let remove = GIT_REDIRECTS
        .iter()
        .filter(|k| ctx.env.get(k).is_none() && !k.eq_ignore_ascii_case("GIT_CONFIG_COUNT"))
        .map(|k| (*k).to_string())
        .collect();
    (set, remove)
}

/// Whether a key of a clone's own config (as `git config --list` prints it: section and name lowercased) is one
/// that `git clone`, `git sparse-checkout`, `git switch` or `executor clone` writes. Values are not judged here,
/// except the remote URL (see [`check_clone_config`]).
fn clone_key_allowed(key: &str, remote: &str) -> bool {
    const CORE: &[&str] = &[
        "core.repositoryformatversion",
        "core.filemode",
        "core.bare",
        "core.logallrefupdates",
        "core.symlinks",
        "core.ignorecase",
        "core.precomposeunicode",
        "core.sparsecheckout",
        "core.sparsecheckoutcone",
        "core.hookspath",
        "extensions.worktreeconfig",
        "index.sparse",
        "user.name",
        "user.email",
    ];
    if CORE.contains(&key) {
        return true;
    }
    if let Some(rest) = key.strip_prefix("remote.")
        && let Some((name, var)) = rest.rsplit_once('.')
    {
        return name == remote && matches!(var, "url" | "fetch" | "pushurl");
    }
    if let Some(rest) = key.strip_prefix("branch.")
        && let Some((_, var)) = rest.rsplit_once('.')
    {
        return matches!(var, "remote" | "merge" | "rebase" | "description");
    }
    false
}

/// The `key\nvalue` entries of one config file scope of the repository in `dir` (`--local` or `--worktree`),
/// includes not followed. A scope that cannot be listed (no worktree config) is empty.
fn config_entries(ctx: &Ctx, dir: &Path, scope: &str) -> Result<Vec<(String, String)>, CasterError> {
    let out = git_raw(ctx, dir, &["config", scope, "--no-includes", "--null", "--list"], None)?;
    if !out.success() {
        return Ok(Vec::new());
    }
    Ok(out
        .stdout
        .split('\0')
        .filter(|e| !e.is_empty())
        .map(|e| match e.split_once('\n') {
            Some((k, v)) => (k.to_string(), v.to_string()),
            None => (e.to_string(), String::new()),
        })
        .collect())
}

/// Refuses a clone whose repository config holds a key outside [`clone_key_allowed`], or a remote URL other than
/// the origin's (`url`), before caster runs a git command there that could act on it. The message names keys,
/// never values.
pub(crate) fn check_clone_config(ctx: &Ctx, env: &ExecEnv, remote: &str, url: &str) -> Result<(), CasterError> {
    let mut entries = config_entries(ctx, &env.clone, "--local")?;
    if entries
        .iter()
        .any(|(k, v)| k == "extensions.worktreeconfig" && v.trim().eq_ignore_ascii_case("true"))
    {
        entries.extend(config_entries(ctx, &env.clone, "--worktree")?);
    }
    let mut bad: Vec<String> = Vec::new();
    for (k, v) in &entries {
        let ok = clone_key_allowed(k, remote) && (*k != format!("remote.{remote}.url") || v.trim() == url.trim());
        if !ok && !bad.contains(k) {
            bad.push(k.clone());
        }
    }
    if bad.is_empty() {
        return Ok(());
    }
    Err(CasterError::new(
        ErrorCode::ConfigInvalid,
        format!(
            "executor {}: its clone's git config was changed ({}); caster runs no git there until it is \
             re-created: move {} away, then caster executor clone {}",
            env.name,
            bad.join(", "),
            env.clone.display(),
            env.name
        ),
    ))
}

/// The [`GitEnv`] of a context, for `caster_io::gitx::Git::open_with`.
pub(crate) fn git_env(ctx: &Ctx) -> GitEnv {
    let (set, remove) = overlay(ctx);
    GitEnv::new(set, remove)
}

/// Runs git in `dir` and returns its stdout; a failure is `GIT_FAILED` with one line of git's output, URL
/// credentials removed.
pub(crate) fn git(ctx: &Ctx, dir: &Path, args: &[&str]) -> Result<String, CasterError> {
    let out = git_raw(ctx, dir, args, None)?;
    if out.success() {
        Ok(out.stdout)
    } else {
        Err(failed(args, &out))
    }
}

/// Runs git in `dir` with optional stdin; the caller reads the exit code.
pub(crate) fn git_raw(ctx: &Ctx, dir: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<proc::Output, CasterError> {
    let (set, remove) = overlay(ctx);
    let mut full: Vec<&str> = vec!["--no-optional-locks", "-c", "core.quotePath=false"];
    full.extend_from_slice(args);
    let opts = RunOpts {
        cwd: Some(dir.to_path_buf()),
        timeout: Some(GIT_TIMEOUT),
        env: EnvPolicy::Overlay { set, remove },
        stdin: stdin.map(<[u8]>::to_vec),
    };
    proc::run("git", &full, &opts).map_err(|e| CasterError::new(ErrorCode::GitFailed, e.message))
}

/// Whether a revision names a commit in `dir`.
pub(crate) fn resolves(ctx: &Ctx, dir: &Path, rev: &str) -> bool {
    git_raw(
        ctx,
        dir,
        &["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")],
        None,
    )
    .is_ok_and(|o| o.success())
}

/// The full SHA of a revision in `dir`.
pub(crate) fn rev(ctx: &Ctx, dir: &Path, rev: &str) -> Result<String, CasterError> {
    Ok(git(ctx, dir, &["rev-parse", "--verify", &format!("{rev}^{{commit}}")])?
        .trim()
        .to_string())
}

/// A local config value of the repository in `dir`; `None` when unset.
pub(crate) fn config_get(ctx: &Ctx, dir: &Path, key: &str) -> Option<String> {
    let out = git_raw(ctx, dir, &["config", "--local", "--get", key], None).ok()?;
    out.success().then(|| out.stdout.trim().to_string())
}

/// The error of a failed call: the subcommand and one line of git's own output.
fn failed(args: &[&str], out: &proc::Output) -> CasterError {
    let sub = args
        .iter()
        .find(|a| !a.starts_with('-') && !a.contains('='))
        .copied()
        .unwrap_or("git");
    let what = if out.timed_out {
        "timed out".to_string()
    } else {
        let lines: Vec<&str> = out.stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let pick = lines
            .iter()
            .rev()
            .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
            .or(lines.last())
            .copied()
            .unwrap_or("no output");
        one_line(&scrub_urls(pick), 240)
    };
    CasterError::new(ErrorCode::GitFailed, format!("git {sub} failed: {what}"))
}
