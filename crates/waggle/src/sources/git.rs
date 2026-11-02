//! The integration branch, lane worktree branches and Kimi branches, through a handful of plain git calls.

use super::{parse_time, run};
use crate::model::{Commit, Integration};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct Ref {
    pub sha: String,
    pub subject: String,
    pub when: Option<chrono::DateTime<chrono::Utc>>,
}

/// The integration branch: ahead and behind origin, and its commits over `since_days` (its dirty count is
/// [`dirty`], asked apart because it changes without any git file changing).
pub fn integration(repo: &Path, branch: &str, since_days: i64) -> anyhow::Result<Integration> {
    let counts = run(
        "git",
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{branch}...origin/{branch}"),
        ],
        Some(repo),
    )
    .unwrap_or_default();
    let mut it = counts.split_whitespace().map(|n| n.parse::<u32>().unwrap_or(0));
    let (ahead, behind) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
    let log = run(
        "git",
        &[
            "log",
            "--format=%h%x09%cI%x09%s",
            &format!("--since={since_days}.days"),
            "-n",
            "2000",
            branch,
        ],
        Some(repo),
    )?;
    let mut recent: Vec<Commit> = log
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            Some(Commit {
                sha: p.next()?.to_string(),
                when: parse_time(p.next()?),
                subject: p.next()?.to_string(),
                pushed: true,
            })
        })
        .collect();
    for c in recent.iter_mut().take(ahead as usize) {
        c.pushed = false;
    }
    if recent.is_empty() {
        let head = run("git", &["log", "-1", "--format=%h%x09%cI%x09%s", branch], Some(repo))?;
        let mut p = head.trim().splitn(3, '\t');
        recent.push(Commit {
            sha: p.next().unwrap_or("").into(),
            when: p.next().and_then(parse_time),
            subject: p.next().unwrap_or("").into(),
            pushed: ahead == 0,
        });
    }
    Ok(Integration {
        branch: branch.to_string(),
        head: recent[0].sha.clone(),
        subject: recent[0].subject.clone(),
        ahead,
        behind,
        dirty: 0,
        recent,
    })
}

/// Changed tracked files in a worktree. `--no-optional-locks`: a background reader never rewrites the index (which
/// would also look like a change to the watched files).
pub fn dirty(worktree: &Path) -> u32 {
    run(
        "git",
        &["--no-optional-locks", "status", "--porcelain", "--untracked-files=no"],
        Some(worktree),
    )
    .map(|s| s.lines().count() as u32)
    .unwrap_or(0)
}

/// A checkout's git folder and the folder its refs live in (the same for a main checkout; a linked worktree has its
/// own HEAD and index but shares the refs).
pub fn git_dirs(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let out = run(
        "git",
        &["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"],
        Some(dir),
    )
    .ok()?;
    let mut l = out.lines().map(|l| PathBuf::from(l.trim()));
    Some((l.next()?, l.next()?))
}

/// The git files whose change times say whether the answers to the git calls could have changed: HEAD, the index,
/// the refs a branch moves, packed refs, and the ref folders new branches appear in.
pub fn watched(repo: &Path, worktree: &Path, branch: &str, kimi: &Path) -> Vec<PathBuf> {
    let mut w = Vec::new();
    let refs = |common: &Path, rel: &str| rel.split('/').fold(common.to_path_buf(), |p, s| p.join(s));
    if let Some((git, common)) = git_dirs(repo) {
        w.extend([git.join("HEAD"), git.join("index"), common.join("packed-refs")]);
        for rel in [
            format!("refs/heads/{branch}"),
            format!("refs/remotes/origin/{branch}"),
            "refs/heads".to_string(),
            "refs/remotes/origin".to_string(),
        ] {
            w.push(refs(&common, &rel));
        }
    }
    if let Some((git, _)) = git_dirs(worktree) {
        w.extend([git.join("HEAD"), git.join("index")]);
    }
    if let Some((_, common)) = git_dirs(kimi) {
        w.extend([
            common.join("packed-refs"),
            refs(&common, "refs/heads"),
            refs(&common, "refs/heads/kimi"),
        ]);
    }
    w
}

/// The change times of the watched files (a missing file reads as none).
pub fn stamp(watched: &[PathBuf]) -> Vec<Option<SystemTime>> {
    watched
        .iter()
        .map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
        .collect()
}

/// Branch tips under a ref prefix (`refs/heads/worktree-agent-`, `refs/heads/kimi/`).
pub fn refs(repo: &Path, prefix: &str) -> Vec<Ref> {
    let Ok(out) = run(
        "git",
        &[
            "for-each-ref",
            "--format=%(refname:short)%09%(objectname:short)%09%(committerdate:iso-strict)%09%(subject)",
            prefix,
        ],
        Some(repo),
    ) else {
        return vec![];
    };
    parse_refs(&out)
}

pub fn parse_refs(out: &str) -> Vec<Ref> {
    out.lines()
        .filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            p.next()?; // the ref name
            Some(Ref {
                sha: p.next()?.to_string(),
                when: parse_time(p.next()?),
                subject: p.next().unwrap_or("").to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watched_files_move_with_the_repo() {
        // waggle's own checkout stands in for the project's.
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let w = watched(here, here, "main", here);
        assert!(w.iter().any(|p| p.ends_with("HEAD")), "{w:?}");
        assert!(w.iter().any(|p| p.ends_with("index")));
        assert!(
            w.iter().any(|p| p.ends_with("refs/heads")),
            "path components, on any OS"
        );
        let s = stamp(&w);
        assert_eq!(s.len(), w.len());
        assert!(s.iter().any(|t| t.is_some()), "HEAD exists");
        assert_eq!(stamp(&w), s, "nothing changed, nothing to ask");
        assert!(
            watched(
                &here.join("no-such-dir"),
                &here.join("no-such-dir"),
                "main",
                &here.join("x")
            )
            .is_empty()
        );
    }

    #[test]
    fn refs_parse() {
        let r = parse_refs(
            "worktree-agent-a3a8\t37b4ec7\t2026-10-31T17:20:00-03:00\tG21-S2: fix heads\nkimi/D1\t7ac0beb\t2026-10-31T13:00:00-03:00\tD1: package\n",
        );
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].sha, "37b4ec7");
        assert_eq!(r[1].subject, "D1: package");
        assert!(r[0].when.is_some());
    }
}
