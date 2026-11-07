//! Git access. Every call runs with `--no-optional-locks`, `-c core.quotePath=false`, `LC_ALL=C` and
//! `GIT_TERMINAL_PROMPT=0`.

use caster_contracts::CasterError;
use caster_contracts::state::Integration;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A repository or worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Git {
    dir: PathBuf,
}

/// One commit of a log, with its trailers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CommitInfo {
    pub sha: String,
    pub parents: Vec<String>,
    pub author: String,
    pub when: Option<DateTime<Utc>>,
    pub subject: String,
    pub body: String,
    pub trailers: Vec<(String, String)>,
}

/// One ref.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RefInfo {
    /// The full ref name, for example `refs/heads/lane/G1-S2`.
    pub name: String,
    pub sha: String,
    pub subject: String,
    pub when: Option<DateTime<Utc>>,
}

/// One worktree of `git worktree list --porcelain`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub head: String,
    /// The branch without `refs/heads/`; `None` when detached.
    pub branch: Option<String>,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
}

/// The outcome of `git merge-tree --write-tree`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum MergeTreeOutcome {
    Clean { tree: String },
    Conflicts { tree: String, paths: Vec<String> },
}

/// The outcome of [`Git::push`], from `--porcelain`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PushOutcome {
    pub remote: String,
    /// The explicit refspec, `refs/heads/<b>:refs/heads/<b>`.
    pub refspec: String,
    pub old: Option<String>,
    pub new: String,
    /// Nothing to push.
    pub up_to_date: bool,
}

/// The modification times of the watched files: equal stamps mean nothing git-visible changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Stamp(pub Vec<Option<SystemTime>>);

impl Git {
    pub fn open(_dir: &Path) -> Result<Self, CasterError> {
        todo!("F2")
    }

    /// A file at a revision; `None` when the path does not exist there (trusted reads, §4.3).
    pub fn show_file(&self, _rev: &str, _path: &str) -> Result<Option<String>, CasterError> {
        todo!("F2")
    }

    /// The paths a range changes (the protected-path check).
    pub fn changed_paths(&self, _range: &str) -> Result<Vec<String>, CasterError> {
        todo!("F2")
    }

    /// A non-cone sparse checkout of exactly these patterns (§12.2).
    pub fn sparse_checkout(&self, _patterns: &[String]) -> Result<(), CasterError> {
        todo!("F2")
    }

    pub fn toplevel(&self) -> &Path {
        todo!("F2")
    }

    pub fn common_dir(&self) -> Result<PathBuf, CasterError> {
        todo!("F2")
    }

    pub fn head(&self) -> Result<String, CasterError> {
        todo!("F2")
    }

    /// The integration branch against its remote, over the last `days`.
    pub fn integration(&self, _branch: &str, _remote: &str, _days: i64) -> Result<Integration, CasterError> {
        todo!("F2")
    }

    /// Commits of a range, with trailers; `grep_ere` filters messages (`git log -E --grep`).
    pub fn log(
        &self,
        _range: &str,
        _grep_ere: Option<&str>,
        _days: Option<i64>,
    ) -> Result<Vec<CommitInfo>, CasterError> {
        todo!("F2")
    }

    pub fn refs(&self, _glob: &str) -> Result<Vec<RefInfo>, CasterError> {
        todo!("F2")
    }

    pub fn worktrees(&self) -> Result<Vec<WorktreeInfo>, CasterError> {
        todo!("F2")
    }

    /// The number of changed and untracked paths.
    pub fn dirty(&self) -> Result<u32, CasterError> {
        todo!("F2")
    }

    /// `git write-tree` of the index.
    pub fn write_tree(&self) -> Result<String, CasterError> {
        todo!("F2")
    }

    /// Whether the worktree matches the index (no unstaged change).
    pub fn worktree_matches_index(&self) -> Result<bool, CasterError> {
        todo!("F2")
    }

    pub fn merge_tree(&self, _base: &str, _ours: &str, _theirs: &str) -> Result<MergeTreeOutcome, CasterError> {
        todo!("F2")
    }

    pub fn cherry_pick_no_commit(&self, _shas: &[String]) -> Result<(), CasterError> {
        todo!("F2")
    }

    /// A commit through the hooks in `hooks_path` (pinned with `-c core.hooksPath=`); returns the new SHA.
    pub fn commit(
        &self,
        _subject: &str,
        _body: &str,
        _trailers: &[(String, String)],
        _hooks_path: &Path,
    ) -> Result<String, CasterError> {
        todo!("F2")
    }

    /// Never `--force`: `git -c push.default=nothing push --porcelain --no-recurse-submodules --no-follow-tags
    /// <remote> refs/heads/<b>:refs/heads/<b>`, so a configured `remote.*.push` cannot force.
    pub fn push(&self, _remote: &str, _branch: &str) -> Result<PushOutcome, CasterError> {
        todo!("F2")
    }

    pub fn remote_url(&self, _remote: &str, _push: bool) -> Result<String, CasterError> {
        todo!("F2")
    }

    pub fn is_ancestor(&self, _a: &str, _b: &str) -> Result<bool, CasterError> {
        todo!("F2")
    }

    pub fn fetch(&self, _from: &str, _refspec: &str) -> Result<(), CasterError> {
        todo!("F2")
    }

    /// The files whose modification times stamp the repository state for these branches.
    pub fn watched(&self, _branches: &[&str]) -> Vec<PathBuf> {
        todo!("F2")
    }

    pub fn stamp(_paths: &[PathBuf]) -> Stamp {
        todo!("F2")
    }
}
