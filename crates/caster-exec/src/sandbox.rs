//! The separate clone and the guard spec (architecture §12.2, layers 1, 4 and 5).
//!
//! The clone is made from the origin's URL with `--no-hardlinks` (so it shares no object file with anything,
//! and has no alternates), never as a worktree of the primary. Its push URL is `DISABLED-caster`, its hooks path
//! is the project's (so the same gate runs without caster), and a non-cone sparse checkout hides the primary's
//! files from its tree. The executor branch `<name>/<ID>` starts at the origin's integration head. The primary
//! alone fetches the work back.

use crate::ExecEnv;
use crate::git::{check_clone_config, config_get, git, git_raw, resolves};
use crate::paths::{branch, fetched_ref, project_config, scratch_rel, shim_dir, tmp_dir};
use crate::shim::denied_hashes;
use caster_contracts::config::ProjectConfig;
use caster_contracts::ids::SliceId;
use caster_contracts::{CasterError, ErrorCode};
use caster_io::gitx::Git;
use caster_op::{Ctx, same_path};
use caster_policy::{CommandMatch, FailMode, GuardSpec};
use std::path::{Path, PathBuf};

/// The push URL of every executor clone: no push can succeed.
pub const DISABLED_PUSH_URL: &str = "DISABLED-caster";

/// The sparse-checkout patterns of a clone: everything, minus the primary's files, plus the hooks dir.
///
/// `/*`, then `!/CLAUDE.md`, `!/.claude/`, `!/docs/process/`, `!/caster.toml`, `!/.caster/*` and the
/// project's process paths that live elsewhere, then `/<hooks_path>/` back in, then the project's `hide` list.
/// `caster.toml` is hidden too: it names the primary's roles and models, and the hooks bake in everything the
/// executor's gate needs. `.caster/*` rather than `.caster/`: as in `.gitignore`, nothing under an excluded
/// directory can be included again, so excluding the directory itself would keep its hooks out too.
pub fn sparse_patterns(cfg: &ProjectConfig, hide: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![
        "/*".into(),
        "!/CLAUDE.md".into(),
        "!/.claude/".into(),
        "!/docs/process/".into(),
        "!/caster.toml".into(),
        "!/.caster/*".into(),
    ];
    let mut push = |p: String| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    let p = &cfg.paths;
    for path in [
        &p.briefs,
        &p.plan,
        &p.status,
        &p.decisions,
        &p.reviews,
        &p.methodology,
        &p.pipeline_log,
        &p.questions,
    ] {
        let rel = path.trim().replace('\\', "/");
        let rel = rel.trim_matches('/');
        if rel.is_empty() || rel.starts_with("@ops") || rel.starts_with("docs/process/") || rel == "docs/process" {
            continue;
        }
        push(format!("!/{rel}"));
    }
    let hooks = cfg.git.hooks_path.trim().replace('\\', "/");
    let hooks = hooks.trim_matches('/');
    if !hooks.is_empty() {
        push(format!("/{hooks}/"));
    }
    for h in hide {
        let h = h.trim().replace('\\', "/");
        let h = h.trim_start_matches('/');
        if !h.is_empty() {
            push(format!("!/{h}"));
        }
    }
    out
}

/// The URL the clone is made from: the primary's `git.remote` fetch URL, with a relative local path resolved
/// against the main root (where the primary's git resolves it), so the clone reaches the same origin and records
/// a URL that means the same from its own directory.
fn origin_url(ctx: &Ctx) -> Result<String, CasterError> {
    let p = ctx.project()?;
    let g = Git::open_with(&p.main_root, crate::git::git_env(ctx))?;
    Ok(resolve_local_url(
        &g.remote_url(&p.config.git.remote, false)?,
        &p.main_root,
    ))
}

/// A remote URL that is a relative local path (`../origin.git`), joined to `base` and normalised, with `/`
/// separators; any other URL (`scheme://`, `file:`, scp-like `host:path`, an absolute path) as written.
pub fn resolve_local_url(url: &str, base: &Path) -> String {
    let u = url.trim();
    if u.is_empty() || u.contains("://") || u.starts_with("file:") {
        return u.to_string();
    }
    let path = Path::new(u);
    if path.is_absolute() || u.starts_with(['/', '\\']) {
        return u.to_string();
    }
    // scp-like syntax: a colon before the first slash (a Windows drive letter is a path, and absolute above).
    if let Some(colon) = u.find(':') {
        let slash = u.find(['/', '\\']).unwrap_or(usize::MAX);
        if colon < slash {
            return u.to_string();
        }
    }
    let mut out = PathBuf::new();
    for c in base.join(path).components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out.to_string_lossy().replace('\\', "/")
}

/// Whether a directory is missing or empty.
fn vacant(dir: &Path) -> bool {
    match std::fs::read_dir(dir) {
        Ok(mut rd) => rd.next().is_none(),
        Err(_) => !dir.exists(),
    }
}

/// See the module docs and architecture §12.2. Creates the clone, or refreshes an existing one: it fetches the
/// integration branch, re-applies the settings and the sparse patterns, and leaves the checked-out branch alone.
pub(crate) fn clone_for(ctx: &Ctx, env: &ExecEnv) -> Result<(), CasterError> {
    let p = ctx.project()?;
    let cfg = &p.config;
    let remote = cfg.git.remote.trim();
    let integration = env.integration.trim();
    let url = origin_url(ctx)?;
    if !env.clone.is_absolute() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("executor {}: its clone must be an absolute path", env.name),
        ));
    }
    let fresh = vacant(&env.clone);
    if fresh {
        let parent = env.clone.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(|e| {
            CasterError::new(
                ErrorCode::Io,
                format!("cannot create {}: {}", parent.display(), e.kind()),
            )
        })?;
        let dest = env.clone.to_string_lossy().into_owned();
        git(
            ctx,
            parent,
            &[
                "clone",
                "--quiet",
                "--no-checkout",
                "--no-hardlinks",
                "--origin",
                remote,
                "--",
                &url,
                &dest,
            ],
        )?;
    } else {
        refuse_alternates(env)?;
        check_separate(ctx, env, &url)?;
        check_clone_config(ctx, env, remote, &url)?;
        git(
            ctx,
            &env.clone,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                remote,
                &format!("+refs/heads/{integration}:refs/remotes/{remote}/{integration}"),
            ],
        )?;
    }
    refuse_alternates(env)?;
    let hooks = cfg.git.hooks_path.trim();
    let hooks = if hooks.is_empty() { ".caster/hooks" } else { hooks };
    for (key, value) in [
        (format!("remote.{remote}.pushurl"), DISABLED_PUSH_URL.to_string()),
        ("core.hooksPath".to_string(), hooks.to_string()),
    ] {
        git(ctx, &env.clone, &["config", "--local", &key, &value])?;
    }
    exclude_scratch(cfg, &env.clone)?;
    let patterns = sparse_patterns(cfg, &env.project.hide);
    Git::open_with(&env.clone, crate::git::git_env(ctx))?.sparse_checkout(&patterns)?;
    if fresh {
        let start = format!("{remote}/{integration}");
        git(ctx, &env.clone, &["checkout", "--quiet", "-B", integration, &start])?;
    }
    Ok(())
}

/// Refuses a clone that borrows from another repository: objects (`objects/info/alternates`), or refs, objects
/// and config together (`commondir`, which would make caster's git calls there act on that repository).
fn refuse_alternates(env: &ExecEnv) -> Result<(), CasterError> {
    let dot_git = env.clone.join(".git");
    for (what, path) in [
        (
            "objects/info/alternates",
            dot_git.join("objects").join("info").join("alternates"),
        ),
        ("commondir", dot_git.join("commondir")),
    ] {
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(CasterError::new(
                ErrorCode::ConfigInvalid,
                format!(
                    "executor {}: the clone borrows from another repository ({what}); make a fresh clone",
                    env.name
                ),
            ));
        }
    }
    Ok(())
}

/// Refuses an existing clone caster should not run git in: not a separate clone of the origin, borrowed objects,
/// or a repository config the executor changed.
fn check_existing(ctx: &Ctx, env: &ExecEnv) -> Result<(), CasterError> {
    let p = ctx.project()?;
    let url = origin_url(ctx)?;
    // Files only, before any git call in the clone: git would follow a `commondir` or `alternates`.
    refuse_alternates(env)?;
    check_separate(ctx, env, &url)?;
    check_clone_config(ctx, env, p.config.git.remote.trim(), &url)
}

/// Refuses a clone that is not a separate repository of the same origin: a worktree of the primary (its `.git`
/// is a file), the primary itself, or a repository with another origin URL.
fn check_separate(ctx: &Ctx, env: &ExecEnv, url: &str) -> Result<(), CasterError> {
    let p = ctx.project()?;
    let dot_git = env.clone.join(".git");
    if !std::fs::symlink_metadata(&dot_git).is_ok_and(|m| m.is_dir()) {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "executor {}: {} is not a separate clone (no .git directory; a worktree is never used)",
                env.name,
                env.clone.display()
            ),
        ));
    }
    let common = Git::open_with(&p.main_root, crate::git::git_env(ctx))?.common_dir()?;
    if same_path(&dot_git, &common) {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("executor {}: the clone is the primary repository", env.name),
        ));
    }
    let remote = p.config.git.remote.trim();
    let theirs = config_get(ctx, &env.clone, &format!("remote.{remote}.url")).unwrap_or_default();
    if theirs != url {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "executor {}: {} is a clone of another origin; move it away or point `clone` elsewhere",
                env.name,
                env.clone.display()
            ),
        ));
    }
    Ok(())
}

/// Adds the scratch dir (`paths.scratch`, `build/` by default) to the clone's `info/exclude`, so the rendered
/// brief and the hand-off are never committed.
fn exclude_scratch(cfg: &ProjectConfig, clone: &Path) -> Result<(), CasterError> {
    let top = scratch_rel(cfg, "x");
    let top = top.split('/').next().unwrap_or("build");
    let line = format!("/{top}/");
    let file = clone.join(".git").join("info").join("exclude");
    let current = std::fs::read_to_string(&file).unwrap_or_default();
    if current.lines().any(|l| l.trim() == line) {
        return Ok(());
    }
    let mut text = current;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&line);
    text.push('\n');
    caster_io::fsx::atomic_write(&file, text.as_bytes())
}

/// Puts the clone on `<name>/<ID>`: switches to it when it exists, else creates it at the origin's integration
/// head (fetched first). A dirty tree, and a clone caster should not run git in (see `check_existing`), are
/// refused.
pub fn prepare_branch(ctx: &Ctx, env: &ExecEnv, id: &SliceId) -> Result<String, CasterError> {
    let p = ctx.project()?;
    let remote = p.config.git.remote.trim();
    let integration = env.integration.trim();
    let name = branch(&env.name, &id.raw);
    if !env.clone.join(".git").is_dir() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("executor {}: no clone at {}", env.name, env.clone.display()),
        )
        .with_run(&format!("caster executor clone {}", env.name)));
    }
    check_existing(ctx, env)?;
    let status = git(ctx, &env.clone, &["status", "--porcelain", "--untracked-files=no"])?;
    let current = git_raw(ctx, &env.clone, &["symbolic-ref", "--quiet", "--short", "HEAD"], None)?;
    let on_branch = current.success() && current.stdout.trim() == name;
    if !on_branch && !status.trim().is_empty() {
        return Err(CasterError::new(
            ErrorCode::DirtyTree,
            format!("executor {}: the clone has uncommitted changes", env.name),
        ));
    }
    if !resolves(ctx, &env.clone, &format!("refs/heads/{name}")) {
        git(
            ctx,
            &env.clone,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                remote,
                &format!("+refs/heads/{integration}:refs/remotes/{remote}/{integration}"),
            ],
        )?;
        git(
            ctx,
            &env.clone,
            &[
                "switch",
                "--quiet",
                "--no-track",
                "-c",
                &name,
                &format!("{remote}/{integration}"),
            ],
        )?;
    } else if !on_branch {
        git(ctx, &env.clone, &["switch", "--quiet", &name])?;
    }
    Ok(name)
}

/// `git fetch <clone> +refs/heads/<name>/<ID>:refs/caster/<name>/<ID>` in the primary; the fetched SHA. The
/// fetch serves the objects from the clone, so its repository config is checked first.
pub(crate) fn fetch_back(ctx: &Ctx, env: &ExecEnv, id: &SliceId) -> Result<String, CasterError> {
    let p = ctx.project()?;
    let name = branch(&env.name, &id.raw);
    let missing = || {
        CasterError::new(
            ErrorCode::NotFound,
            format!("executor {}: no branch {name} in its clone", env.name),
        )
    };
    if !env.clone.join(".git").is_dir() {
        return Err(missing());
    }
    // Checked before git reads the clone, so a borrowed or changed clone is refused as such.
    check_existing(ctx, env)?;
    if !resolves(ctx, &env.clone, &format!("refs/heads/{name}")) {
        return Err(missing());
    }
    let target = fetched_ref(&env.name, &id.raw);
    let g = Git::open_with(&p.main_root, crate::git::git_env(ctx))?;
    g.fetch(&env.clone.to_string_lossy(), &format!("+refs/heads/{name}:{target}"))?;
    g.rev_parse(&target)
}

/// The guard's spec (architecture §11, §12.2): the clone as the only writable root, the shim and temp dirs
/// readable, the integration branch and hooks dir, and the primary's tools as hashed basenames. It names no
/// secret path, no ops dir and no agent home: everything else is denied by default.
pub(crate) fn guard_spec(ctx: &Ctx, env: &ExecEnv) -> GuardSpec {
    let cfg = project_config(ctx);
    let mut g = GuardSpec::default();
    g.clone = env.clone.clone();
    g.read_also = vec![shim_dir(&env.home), tmp_dir(&env.home)];
    g.remote = cfg.git.remote.clone();
    g.integration = if env.integration.trim().is_empty() {
        cfg.git.integration_branch.clone()
    } else {
        env.integration.clone()
    };
    g.hooks_path = cfg.git.hooks_path.clone();
    g.denied_commands = denied_hashes(ctx)
        .into_iter()
        .map(|h| CommandMatch::Sha256 { basename_sha256: h })
        .collect();
    g.fail = FailMode::Closed;
    g
}

/// The facts about a clone that doctor `EXE004` and the tests check: its push URL, alternates, hooks path and
/// sparse patterns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CloneFacts {
    pub separate: bool,
    pub push_url: Option<String>,
    pub alternates: bool,
    pub hooks_path: Option<String>,
    pub sparse: Vec<String>,
}

pub(crate) fn clone_facts(ctx: &Ctx, env: &ExecEnv) -> CloneFacts {
    let cfg = project_config(ctx);
    let remote = cfg.git.remote.trim().to_string();
    let git_dir: PathBuf = env.clone.join(".git");
    let mut f = CloneFacts {
        separate: git_dir.is_dir(),
        ..CloneFacts::default()
    };
    if !f.separate {
        return f;
    }
    f.push_url = config_get(ctx, &env.clone, &format!("remote.{remote}.pushurl"));
    f.alternates = git_dir.join("objects").join("info").join("alternates").exists();
    f.hooks_path = config_get(ctx, &env.clone, "core.hooksPath");
    f.sparse = std::fs::read_to_string(git_dir.join("info").join("sparse-checkout"))
        .map(|t| {
            t.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_url_resolves_a_relative_local_path() {
        let base = Path::new("/work/repo");
        let resolved = resolve_local_url("../origin.git", base);
        assert!(resolved.ends_with("/work/origin.git"), "{resolved}");
        assert!(!resolved.contains('\\') && !resolved.contains(".."), "{resolved}");
        assert!(resolve_local_url("./o.git", base).ends_with("/work/repo/o.git"));
        for kept in [
            "https://example.com/acme/api.git",
            "ssh://git@example.com/acme/api.git",
            "git@example.com:acme/api.git",
            "file:///srv/api.git",
            "/srv/api.git",
        ] {
            assert_eq!(resolve_local_url(kept, base), kept);
        }
    }

    #[test]
    fn sparse_patterns_hide_the_primary_and_keep_the_hooks() {
        let cfg = ProjectConfig::default();
        let p = sparse_patterns(&cfg, &["secret-notes/".to_string(), "/x.md".into()]);
        assert_eq!(p[0], "/*");
        for hidden in [
            "!/CLAUDE.md",
            "!/.claude/",
            "!/docs/process/",
            "!/caster.toml",
            "!/.caster/*",
        ] {
            assert!(p.contains(&hidden.to_string()), "{hidden} in {p:?}");
        }
        let hooks = p.iter().position(|x| x == "/.caster/hooks/").unwrap();
        assert!(
            hooks > p.iter().position(|x| x == "!/.caster/*").unwrap(),
            "re-included after"
        );
        assert!(p.contains(&"!/secret-notes/".to_string()) && p.contains(&"!/x.md".to_string()));
        // Process paths outside docs/process are hidden one by one; ops paths are not in the repository.
        let mut cfg = ProjectConfig::default();
        cfg.paths.briefs = "work/briefs".into();
        let p = sparse_patterns(&cfg, &[]);
        assert!(p.contains(&"!/work/briefs".to_string()));
        assert!(!p.iter().any(|x| x.contains("@ops")));
    }
}
