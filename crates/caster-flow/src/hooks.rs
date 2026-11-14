//! `gate install` and `gate check` (architecture §8.3, §16): the git hooks of the main root's hooks dir
//! (`git.hooks_path`), rendered through caster-templates from the main root's `caster.toml`.
//!
//! - `pre-commit`: the gate, with `gate.verify` (and the digest that keys `gate.log`), the fast-path `case` and
//!   the chain baked in. It never calls caster.
//! - `pre-push`: the remote, `push_refs` and fast-forward guard, ending with `git lfs pre-push` when the repository
//!   uses Git LFS.
//! - `post-checkout`, `post-commit`, `post-merge`: the Git LFS delegates, only when `.gitattributes` has
//!   `filter=lfs`.
//! - A pass-through hook for every other hook that a chained directory (`git.hooks_chain`) or a
//!   `<hooks dir>/<hook>.d/` directory provides, so a hook manager found by `init` keeps working.
//!
//! The files are written with LF endings and, on unix, mode 0755; a hook git already tracks gets the executable
//! bit in the index too, its staged content unchanged (`git update-index --cacheinfo`). `gate check` compares the files with what `gate install`
//! would write, and checks `core.hooksPath`.

use crate::site::{Site, git_raw, git_text, slash};
use caster_contracts::flow::GateInstallOutput;
use caster_contracts::input::{GateCheckInput, GateInstallInput};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx::atomic_write;
use caster_io::gatelog;
use caster_op::{Ctx, same_path};
use caster_templates::{TemplateCtx, VERSION};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The hooks that delegate to Git LFS besides `pre-push`.
pub const LFS_HOOKS: &[&str] = &["post-checkout", "post-commit", "post-merge"];

/// The client and server hook names git knows (githooks(5)).
const GIT_HOOKS: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
];

/// The hooks `gate install` writes, by file name, with what it found.
pub(crate) struct Expected {
    pub dir: PathBuf,
    pub files: Vec<(String, String)>,
    pub chained: Vec<String>,
    pub lfs: bool,
}

/// A `git.hooks_chain` entry as a directory, as the generated hooks resolve it: absolute as is, `.git` and
/// `.git/...` under the git common dir, anything else under the main root.
fn chain_dir(entry: &str, main_root: &Path, common: &Path) -> PathBuf {
    let e = entry.trim();
    let p = Path::new(e);
    if p.is_absolute() || e.starts_with('/') {
        return PathBuf::from(e);
    }
    if e == ".git" {
        return common.to_path_buf();
    }
    if let Some(rest) = e.strip_prefix(".git/").or_else(|| e.strip_prefix(".git\\")) {
        return rest.split(['/', '\\']).fold(common.to_path_buf(), |acc, s| acc.join(s));
    }
    e.split(['/', '\\']).fold(main_root.to_path_buf(), |acc, s| acc.join(s))
}

/// Whether the repository uses Git LFS: `filter=lfs` in the main root's `.gitattributes`.
fn uses_lfs(main_root: &Path) -> bool {
    std::fs::read_to_string(main_root.join(".gitattributes"))
        .map(|t| {
            t.lines()
                .any(|l| !l.trim_start().starts_with('#') && l.contains("filter=lfs"))
        })
        .unwrap_or(false)
}

/// The hook names a directory provides: files named like a git hook, not samples.
fn hook_names_in(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| GIT_HOOKS.contains(&n.as_str()))
        .collect()
}

/// What `gate install` writes for the project of `site`.
pub(crate) fn expected(site: &Site) -> Result<Expected, CasterError> {
    let cfg = &site.cfg;
    let main_root = site.main_root().to_path_buf();
    let dir = main_root.join(cfg.git.hooks_path.trim());
    let git = site.git_at(&main_root)?;
    let common = git.common_dir()?;
    let lfs = uses_lfs(&main_root);
    let steps = cfg.gate.verify.steps();
    if steps.is_empty() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            "[gate] verify is not set in caster.toml; the pre-commit hook needs it",
        )
        .with_run("caster config explain gate.verify"));
    }
    let digest = gatelog::verify_digest(&cfg.gate.verify.command());
    let to_value = |v: Result<Value, serde_json::Error>| {
        v.map_err(|_| CasterError::new(ErrorCode::Internal, "the config does not serialise to JSON"))
    };
    let mut base = TemplateCtx::new()
        .with("version", json!(VERSION))
        .with("git", to_value(serde_json::to_value(&cfg.git))?)
        .with("gate", to_value(serde_json::to_value(&cfg.gate))?)
        .with("lfs", json!(lfs));
    base.set("gate.verify_sha8", json!(digest));

    let mut files: Vec<(String, String)> = vec![
        (
            "pre-commit".into(),
            caster_templates::render("hooks/pre-commit.sh.j2", &base)?,
        ),
        (
            "pre-push".into(),
            caster_templates::render("hooks/pre-push.sh.j2", &base)?,
        ),
    ];
    if lfs {
        for hook in LFS_HOOKS {
            let c = base.clone().with("hook", json!(hook));
            files.push(((*hook).to_string(), caster_templates::render("hooks/lfs.sh.j2", &c)?));
        }
    }
    let mut extra: Vec<String> = Vec::new();
    for entry in cfg.git.hooks_chain.iter().filter(|e| !e.trim().is_empty()) {
        let d = chain_dir(entry, &main_root, &common);
        if same_path(&d, &dir) {
            continue;
        }
        extra.extend(hook_names_in(&d));
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(hook) = name.strip_suffix(".d")
                && GIT_HOOKS.contains(&hook)
                && e.file_type().is_ok_and(|t| t.is_dir())
            {
                extra.push(hook.to_string());
            }
        }
    }
    extra.sort();
    extra.dedup();
    for hook in extra {
        if files.iter().any(|(n, _)| *n == hook) {
            continue;
        }
        let c = base.clone().with("hook", json!(hook));
        files.push((hook.clone(), caster_templates::render("hooks/passthrough.sh.j2", &c)?));
    }
    Ok(Expected {
        dir,
        files,
        chained: cfg.git.hooks_chain.clone(),
        lfs,
    })
}

/// Sets the executable bits of a written hook (unix); a no-op elsewhere.
fn make_executable(path: &Path) -> Result<(), CasterError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot chmod {}: {}", path.display(), e.kind())))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Whether a written file is executable (always true where there are no mode bits).
fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 == 0o111)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// `gate install`: writes the hooks.
pub(crate) fn install_op(ctx: &Ctx, _input: GateInstallInput) -> Result<GateInstallOutput, CasterError> {
    let site = Site::open(ctx)?;
    let exp = expected(&site)?;
    let main_root = site.main_root().to_path_buf();
    let mut out = GateInstallOutput::default();
    out.chained = exp.chained.clone();
    out.lfs = exp.lfs;
    for (name, text) in &exp.files {
        let path = exp.dir.join(name);
        out.hooks.push(name.clone());
        if ctx.plan_only() {
            continue;
        }
        atomic_write(&path, text.as_bytes())?;
        make_executable(&path)?;
        if let Some(rel) = rel_to(&path, &main_root) {
            index_mode_executable(ctx, &main_root, &rel)?;
        }
    }
    out.ok = true;
    Ok(out)
}

/// Gives a hook git already tracks the executable mode in the index, and nothing else: the entry keeps its
/// blob, so `gate install` stages no content (`update-index --chmod` would stage the new text too, in a tree
/// where someone else decides what gets committed).
fn index_mode_executable(ctx: &Ctx, main_root: &Path, rel: &str) -> Result<(), CasterError> {
    let staged = git_text(ctx, main_root, &["ls-files", "--stage", "--", rel])?;
    let Some(line) = staged.lines().next() else {
        return Ok(());
    };
    let mut words = line.split_whitespace();
    let (Some(mode), Some(oid)) = (words.next(), words.next()) else {
        return Ok(());
    };
    if mode != "100644" {
        return Ok(());
    }
    let info = format!("100755,{oid},{rel}");
    git_text(ctx, main_root, &["update-index", "--cacheinfo", &info])?;
    Ok(())
}

/// `path` relative to `root`, with forward slashes, when it is inside it.
fn rel_to(path: &Path, root: &Path) -> Option<String> {
    path.strip_prefix(root).ok().map(slash)
}

/// `gate check`: what differs from what `gate install` would write, and whether git uses the hooks dir.
pub(crate) fn check_op(ctx: &Ctx, _input: GateCheckInput) -> Result<GateInstallOutput, CasterError> {
    let site = Site::open(ctx)?;
    let exp = expected(&site)?;
    let main_root = site.main_root().to_path_buf();
    let mut out = GateInstallOutput::default();
    out.chained = exp.chained.clone();
    out.lfs = exp.lfs;
    for (name, text) in &exp.files {
        let path = exp.dir.join(name);
        out.hooks.push(name.clone());
        match std::fs::read(&path) {
            Err(_) => out.findings.push(format!("{name} is missing: run caster gate install")),
            Ok(bytes) => {
                let have = String::from_utf8_lossy(&bytes);
                if have.contains('\r') {
                    out.findings
                        .push(format!("{name} has CRLF line endings, which sh cannot run"));
                } else if have != *text {
                    out.findings.push(format!(
                        "{name} differs from what caster gate install writes (stale or edited)"
                    ));
                }
                if !is_executable(&path) {
                    out.findings.push(format!("{name} is not executable"));
                }
            }
        }
        // The hook skips (with a warning) a chained file in `<hook>.d/` that is not executable.
        let chained_dir = exp.dir.join(format!("{name}.d"));
        let mut chained: Vec<_> = std::fs::read_dir(&chained_dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && !is_executable(p))
            .collect();
        chained.sort();
        for p in chained {
            let file = p
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.findings.push(format!(
                "{name}.d/{file} is not executable, so the {name} hook skips it"
            ));
        }
    }
    let hp = git_raw(ctx, &main_root, &["config", "--get", "core.hooksPath"])?;
    let configured = hp.stdout.trim().to_string();
    if !hp.success() || configured.is_empty() {
        out.findings.push(format!(
            "core.hooksPath is not set, so git runs .git/hooks instead of {}",
            site.cfg.git.hooks_path
        ));
    } else {
        let p = Path::new(&configured);
        let resolved = if p.is_absolute() {
            p.to_path_buf()
        } else {
            main_root.join(p)
        };
        if !same_path(&resolved, &exp.dir) {
            out.findings.push(format!(
                "core.hooksPath is {configured}, not {}",
                site.cfg.git.hooks_path
            ));
        }
    }
    out.ok = out.findings.is_empty();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_chain_dirs_resolve_like_the_hooks() {
        let main = Path::new("/r");
        let common = Path::new("/r/.git");
        assert_eq!(
            chain_dir(".git/hooks", main, common),
            Path::new("/r/.git").join("hooks")
        );
        assert_eq!(chain_dir(".git", main, common), Path::new("/r/.git"));
        assert_eq!(
            chain_dir(".husky/_", main, common),
            Path::new("/r").join(".husky").join("_")
        );
        assert_eq!(chain_dir("/abs/h", main, common), Path::new("/abs/h"));
    }
}
