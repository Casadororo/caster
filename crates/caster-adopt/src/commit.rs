//! `caster adopt commit`: the adoption's first commit (docs/design/engine.md §10).
//!
//! One commit, on the integration branch, of the files that init's newest record names under the main root and that
//! git shows as new or changed. It goes through the main root's hooks, so the pre-commit gate runs and records its
//! pass in `gate.log`. The engine refuses to start on a branch with no commits; this is the commit the app's last
//! setup step makes after a native confirm.
//!
//! - An agent's environment is refused first ([`caster_op::refuse_agent_writer`]).
//! - `HEAD` must be on `git.integration_branch` (an unborn branch counts), else `GIT_FAILED` with `git switch`.
//! - Any other staged path is `DIRTY_TREE`: the commit holds the adoption's files only.
//! - Nothing to commit is no error: `committed` is false.
//! - `--plan` lists the paths and the subject and changes nothing.
//! - No ledger event: the commit itself is the record.

use crate::init::preset_name;
use crate::paths::{self, fwd, git_env, project_journal};
use crate::record;
use caster_contracts::adopt::{AdoptCommitOutput, TxnAction};
use caster_contracts::input::AdoptCommitInput;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{PROJECT_FILE, detect_preset};
use caster_io::gitx::Git;
use caster_op::{Ctx, same_path};
use std::path::{Path, PathBuf};

/// The subject of the adoption's commit.
fn subject(preset: &str) -> String {
    format!("Adopt caster ({preset} preset)")
}

/// The preset `caster.toml` was written with: its header line names it (`caster init` writes
/// `# Written by ... (caster <version>, preset <name>).`); else the preset detected from the root.
fn preset_of(root: &Path) -> String {
    let named = std::fs::read_to_string(root.join(PROJECT_FILE)).ok().and_then(|text| {
        text.lines()
            .take(10)
            .filter(|l| l.starts_with('#'))
            .find_map(|l| l.split_once(", preset ").map(|(_, rest)| rest.to_string()))
            .map(|rest| {
                rest.chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                    .collect::<String>()
            })
            .filter(|p| !p.is_empty())
    });
    named.unwrap_or_else(|| preset_name(detect_preset(root)).to_string())
}

/// `path` relative to `root` with `/`, when it is inside it. Both are compared canonical (the record keeps absolute
/// paths as init saw them); a path that no longer exists is not a candidate.
fn under(root: &Path, path: &Path) -> Option<String> {
    let path = std::fs::canonicalize(path).ok()?;
    let rel = path.strip_prefix(root).ok()?;
    (!rel.as_os_str().is_empty()).then(|| fwd(rel))
}

/// Runs git in `dir`; stdout, or `GIT_FAILED` naming `what`.
fn git_text(ctx: &Ctx, dir: &Path, args: &[&str], what: &str) -> Result<String, CasterError> {
    let out = paths::git(&ctx.env, dir, args)?;
    if out.code == Some(0) {
        Ok(out.stdout)
    } else {
        Err(CasterError::new(
            ErrorCode::GitFailed,
            format!(
                "git {what} failed: {}",
                out.stderr
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("no output")
            ),
        ))
    }
}

/// Of `rels`, the paths git shows as new or changed in the work tree or the index (`git status`); a path git ignores
/// or that is deleted is left out.
fn changed(ctx: &Ctx, root: &Path, rels: &[String]) -> Result<Vec<String>, CasterError> {
    if rels.is_empty() {
        return Ok(Vec::new());
    }
    let mut args: Vec<&str> = vec![
        "--literal-pathspecs",
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--no-renames",
        "--",
    ];
    args.extend(rels.iter().map(String::as_str));
    let out = git_text(ctx, root, &args, "status")?;
    let mut found: Vec<String> = out
        .split('\0')
        .filter(|e| e.len() > 3)
        .filter(|e| e.as_bytes()[1] != b'D' && !(e.as_bytes()[0] == b'D' && e.as_bytes()[1] == b' '))
        .map(|e| e[3..].to_string())
        .filter(|p| rels.contains(p))
        .collect();
    found.sort();
    found.dedup();
    Ok(found)
}

/// `caster adopt commit`.
pub(crate) fn run(ctx: &Ctx, _input: AdoptCommitInput) -> Result<AdoptCommitOutput, CasterError> {
    caster_op::refuse_agent_writer(&ctx.env, "adopt commit")?;
    let project = ctx.project()?;
    let cfg = &project.config;
    // Git runs in the main root as git names it; the record's paths are compared with its canonical form.
    let main_root: PathBuf = project.main_root.clone();
    let canonical = std::fs::canonicalize(&main_root).unwrap_or_else(|_| main_root.clone());
    let git = Git::open_with(&main_root, git_env(&ctx.env))?;
    let branch = cfg.git.integration_branch.trim().to_string();
    let current = git.current_branch()?;
    if current.as_deref() != Some(branch.as_str()) {
        return Err(CasterError::new(
            ErrorCode::GitFailed,
            format!(
                "the main checkout is on {}, not the integration branch {branch}",
                current.as_deref().unwrap_or("a detached HEAD")
            ),
        )
        .with_run(&format!("git switch {branch}")));
    }

    // Init's newest record of this checkout: the files it wrote, under the main root. Git config keys are not files.
    let records = record::read_all(&record::dir_of(&project_journal(&project.ops_dir)), "init");
    let newest = records
        .into_iter()
        .map(|(_, r)| r)
        .find(|r| same_path(Path::new(&r.root), &main_root) || same_path(Path::new(&r.root), &canonical))
        .ok_or_else(|| {
            CasterError::new(
                ErrorCode::NotFound,
                "no record of caster init for this checkout: adopt it first",
            )
            .with_run("caster init")
        })?;
    let mut rels: Vec<String> = newest
        .steps
        .iter()
        .filter(|s| s.key.is_none() && s.action != TxnAction::GitConfig)
        .filter_map(|s| under(&canonical, Path::new(&s.path)))
        .filter(|r| r != ".git" && !r.starts_with(".git/"))
        .collect();
    rels.sort();
    rels.dedup();
    let paths = changed(ctx, &main_root, &rels)?;

    let staged = git.staged_paths()?;
    let others: Vec<&str> = staged
        .iter()
        .map(String::as_str)
        .filter(|p| !paths.iter().any(|x| x == p))
        .collect();
    if !others.is_empty() {
        let list = others.iter().take(8).copied().collect::<Vec<_>>().join(", ");
        return Err(CasterError::new(
            ErrorCode::DirtyTree,
            format!(
                "other changes are staged in the main checkout ({list}{}); the adoption's commit holds its own files only",
                if others.len() > 8 { ", …" } else { "" }
            ),
        ));
    }

    let mut out = AdoptCommitOutput::default();
    out.branch = branch;
    out.subject = subject(&preset_of(&main_root));
    out.paths = paths.clone();
    if ctx.plan_only() || paths.is_empty() {
        return Ok(out);
    }
    // The hooks are committed executable: Windows records no executable bit by itself.
    let hooks_rel = cfg.git.hooks_path.trim().replace('\\', "/");
    let hooks_prefix = format!("{}/", hooks_rel.trim_start_matches("./").trim_matches('/'));
    let (hooks, files): (Vec<&String>, Vec<&String>) = paths.iter().partition(|p| p.starts_with(&hooks_prefix));
    for (list, exec) in [(files, false), (hooks, true)] {
        if list.is_empty() {
            continue;
        }
        let mut args: Vec<&str> = vec!["--literal-pathspecs", "add"];
        if exec {
            args.push("--chmod=+x");
        }
        args.push("--");
        args.extend(list.iter().map(|s| s.as_str()));
        git_text(ctx, &main_root, &args, "add")?;
    }
    let quiet = paths::git(&ctx.env, &main_root, &["diff", "--cached", "--quiet", "--no-ext-diff"])?;
    if quiet.code == Some(0) {
        return Ok(out);
    }
    let hooks_dir = crate::paths::join_rel(&main_root, &cfg.git.hooks_path);
    out.sha = git.commit(&out.subject, "", &[], &hooks_dir)?;
    out.committed = true;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_commit_subject_names_the_preset_of_the_header() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join(PROJECT_FILE),
            "# caster.toml: facts.\n# Written by `caster init` (caster 0.2.0, preset generic).\nschema = 1\n",
        )
        .unwrap();
        assert_eq!(subject(&preset_of(tmp.path())), "Adopt caster (generic preset)");
        std::fs::write(tmp.path().join(PROJECT_FILE), "schema = 1\n").unwrap();
        std::fs::write(tmp.path().join("Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(preset_of(tmp.path()), "rust", "detected when the header names none");
    }
}
