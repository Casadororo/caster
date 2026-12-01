//! The proof subject and the persistent proof trees (docs/design/specialists.md §7.3 steps 2 and 4). A library:
//! the engine's proof step (SP13.b) is its caller.
//!
//! - **Subject.** The would-be merge commit: `git merge-tree --write-tree` of the integration head and the lane
//!   head, then `git commit-tree` with those two as parents (integration first), a fixed identity and a fixed date,
//!   so the same pair always gives the same SHA. No ref names it: the caller records its SHA and makes it again
//!   when `git gc` pruned it. A conflict is [`SubjectOutcome::Conflicts`] with the paths, so the slice takes the
//!   conflict path first; [`SubjectOutcome::ready`] turns it into `MERGE_CONFLICT`.
//! - **Trees.** Two persistent engine-owned worktrees, `<worktrees>/.proof/display` and `.proof/headless`
//!   (`<worktrees>` as the engine's `[engine] worktrees` gives it; a lane ID cannot start with `.`), each made once
//!   with `git worktree add --detach --no-checkout`. An item with `lease = "display"` uses the display tree, every
//!   other item the headless one ([`ProofTree::for_lease`]).
//! - **Hooks off.** Every git call this module makes, on the main checkout or in a tree, goes through a pinned
//!   handle (`caster_io::gitx::Git::open_pinned`): `core.hooksPath` is the empty directory `.proof/no-hooks`,
//!   checked empty before each call, with fsmonitor and submodule recursion off. The project's hooks path is
//!   relative (`.caster/hooks`), so a plain checkout of the subject would run the hooks the lane committed.
//! - **Reset.** [`ProofTrees::prepare`] checks the tree (`open_tree`: a real directory, its own top level, its
//!   git dir this repository's admin dir for it and no other worktree's), checks out the subject by its full SHA
//!   (`checkout -f --detach`), clears any skip-worktree or assume-unchanged mark a run left in the index and
//!   checks out again, empties each gitlink's directory (submodules are never checked out, so `clean` would keep
//!   what a run wrote there), checks the tree again with a fresh handle, then removes every untracked and ignored
//!   file (`clean -ffdx`) except the `[proof] keep_caches` directories, each anchored at the tree's root. A kept
//!   cache reached through a link is refused. Kept caches are not integrity-checked: what a run leaves there is
//!   there for the next run, by design.
//!
//! What stays soft (§7.9): lane code a run executes can write anywhere the user can, the common git dir and other
//! worktrees included; a tracked file it edits in place with its size and times put back looks unchanged to git,
//! so a checkout of the same blob keeps it (the trusted overlay rewrites the trusted paths whatever their stat).
//!
//! The trusted overlay, the sparse checkout of `[proof] unmeasured` and the LFS fetch come after the reset
//! (SP12.b); nothing here reads a file of the tree.

use crate::site::git_env;
use caster_contracts::proof::ExamLease;
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx::{is_link, real_dir};
use caster_io::gitx::{Git, GitEnv, Ident, MergeTreeOutcome};
use caster_io::text::one_line;
use caster_op::{Ctx, is_within, same_path};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The engine-owned directory under `<worktrees>` that holds the proof trees.
pub const PROOF_DIR: &str = ".proof";

/// The empty directory under [`PROOF_DIR`] every proof git call names as its hooks path.
pub const NO_HOOKS_DIR: &str = "no-hooks";

/// How long one git call of this module may take: a first checkout of a large repository is slow.
const TREE_GIT_TIMEOUT: Duration = Duration::from_secs(1800);

/// The author and committer of every subject. The date is fixed so the subject depends only on its parents.
const SUBJECT_IDENT: Ident<'static> = Ident {
    name: "caster",
    email: "proof@caster.invalid",
    date: "@0 +0000",
};

/// One of the two persistent proof trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProofTree {
    /// `.proof/display`: items that run under the display lease.
    Display,
    /// `.proof/headless`: every other item.
    Headless,
}

impl ProofTree {
    /// The tree's directory name under [`PROOF_DIR`].
    pub fn name(self) -> &'static str {
        match self {
            Self::Display => "display",
            Self::Headless => "headless",
        }
    }

    /// The tree an item uses: the display tree for `lease = "display"`, the headless one otherwise.
    pub fn for_lease(lease: Option<ExamLease>) -> Self {
        match lease {
            Some(ExamLease::Display) => Self::Display,
            _ => Self::Headless,
        }
    }
}

/// A would-be merge commit, with what it was made from (full SHAs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    /// The commit.
    pub sha: String,
    /// Its tree, the result of the merge.
    pub tree: String,
    /// The first parent: the integration head.
    pub integration: String,
    /// The second parent: the lane head.
    pub lane: String,
}

/// What [`ProofTrees::subject`] gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubjectOutcome {
    /// The lane merges cleanly: the subject.
    Ready(Subject),
    /// The lane does not merge into the integration head: the paths in conflict.
    Conflicts(Vec<String>),
}

impl SubjectOutcome {
    /// The subject, or `MERGE_CONFLICT` naming the paths in conflict.
    pub fn ready(self) -> Result<Subject, CasterError> {
        match self {
            Self::Ready(s) => Ok(s),
            Self::Conflicts(paths) => Err(CasterError::new(
                ErrorCode::MergeConflict,
                format!(
                    "the lane does not merge into the integration head: conflicts in {}",
                    one_line(&paths.join(", "), 200)
                ),
            )),
        }
    }
}

/// The proof trees of one project: its main checkout, its `<worktrees>` directory and the git environment of a
/// context.
#[derive(Debug, Clone)]
pub struct ProofTrees {
    main_root: PathBuf,
    worktrees: PathBuf,
    env: GitEnv,
}

impl ProofTrees {
    /// The proof trees under `worktrees` (absolute, as the engine computes `[engine] worktrees`) of the repository
    /// whose main checkout is `main_root`; git runs with `ctx`'s git environment.
    pub fn new(ctx: &Ctx, main_root: &Path, worktrees: &Path) -> Self {
        Self {
            main_root: main_root.to_path_buf(),
            worktrees: worktrees.to_path_buf(),
            env: git_env(ctx),
        }
    }

    /// `<worktrees>/.proof`.
    pub fn proof_dir(&self) -> PathBuf {
        self.worktrees.join(PROOF_DIR)
    }

    /// `<worktrees>/.proof/<name>`.
    pub fn tree_dir(&self, tree: ProofTree) -> PathBuf {
        self.proof_dir().join(tree.name())
    }

    /// `<worktrees>/.proof/no-hooks`, the hooks path of every git call of this module.
    pub fn hooks_dir(&self) -> PathBuf {
        self.proof_dir().join(NO_HOOKS_DIR)
    }

    /// The would-be merge commit of `lane` into `integration`, each a full SHA or a full branch ref
    /// (`refs/heads/<branch>`; a short name is `USAGE`, since a tag of the same name would win), resolved to full
    /// SHAs first. Replace refs are off for every git call (`caster_io::gitx`), so no ref stands in for either.
    pub fn subject(&self, integration: &str, lane: &str) -> Result<SubjectOutcome, CasterError> {
        for rev in [integration, lane] {
            if !full_sha(rev) && !rev.strip_prefix("refs/heads/").is_some_and(|b| !b.is_empty()) {
                return Err(CasterError::new(
                    ErrorCode::Usage,
                    format!(
                        "a proof subject is made from full SHAs or refs/heads/ refs, not {}",
                        one_line(rev, 80)
                    ),
                ));
            }
        }
        self.ensure_dirs()?;
        let git = self.pinned(&self.main_root)?;
        let integration = git.rev_parse(integration)?;
        let lane = git.rev_parse(lane)?;
        let tree = match git.merge_tree("", &integration, &lane)? {
            MergeTreeOutcome::Clean { tree } => tree,
            MergeTreeOutcome::Conflicts { paths, .. } => return Ok(SubjectOutcome::Conflicts(paths)),
            other => {
                return Err(CasterError::new(
                    ErrorCode::Internal,
                    format!("unexpected merge-tree outcome: {other:?}"),
                ));
            }
        };
        let message = format!("caster proof subject\n\nIntegration: {integration}\nLane: {lane}\n");
        let sha = git.commit_tree(&tree, &[&integration, &lane], &message, &SUBJECT_IDENT)?;
        Ok(SubjectOutcome::Ready(Subject {
            sha,
            tree,
            integration,
            lane,
        }))
    }

    /// Makes `tree` if it does not exist yet, then resets it to `subject` (a full SHA): checked out by force with
    /// no index entry left marked skip-worktree or assume-unchanged, each gitlink's directory empty, every
    /// untracked and ignored file removed except the `keep_caches` directories. Returns the tree's path.
    ///
    /// Refused (`POLICY_DENIED`) before anything is checked out or removed when the tree, `.proof` or the hooks dir
    /// is not a real directory or the tree is not its own (`open_tree`), and before the clean when a mark cannot
    /// be cleared, a gitlink is reached through a link or the tree stopped being its own; a kept cache reached
    /// through a link is refused after it. A `keep_caches` entry that is not a plain directory path relative to the
    /// tree's root is `CONFIG_INVALID`.
    pub fn prepare(&self, tree: ProofTree, subject: &str, keep_caches: &[String]) -> Result<PathBuf, CasterError> {
        if !full_sha(subject) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "a proof tree checks out a full commit SHA, not {}",
                    one_line(subject, 80)
                ),
            ));
        }
        let keep = keep_paths(keep_caches)?;
        self.ensure_dirs()?;
        let dir = self.tree_dir(tree);
        let exists = match fs::symlink_metadata(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(io_error(&dir, &e)),
            Ok(m) if m.is_dir() && !is_link(&m) => true,
            Ok(_) => {
                return Err(denied(format!(
                    "the proof tree {} is not a real directory",
                    slash(&dir)
                )));
            }
        };
        if is_within(&self.main_root, &dir) {
            return Err(denied(format!(
                "the proof tree {} would hold the main checkout",
                slash(&dir)
            )));
        }
        let main = self.pinned(&self.main_root)?;
        if !exists {
            main.add_detached_worktree(&dir, subject)?;
        }
        let common = main.common_dir()?;
        let git = open_tree(&main, &dir, &common)?;
        git.checkout_detached(subject)?;
        let flagged = git.flagged_index_paths()?;
        if !flagged.is_empty() {
            git.clear_index_flags(&flagged)?;
            git.checkout_detached(subject)?;
            if let Some(p) = git.flagged_index_paths()?.first() {
                return Err(denied(format!(
                    "the proof tree {} keeps {p} out of its checkout (skip-worktree or assume-unchanged)",
                    slash(&dir)
                )));
            }
        }
        for link in git.gitlinks()? {
            empty_gitlink(&dir, &link)?;
        }
        let git = open_tree(&main, &dir, &common)?;
        let patterns: Vec<String> = keep.iter().map(|k| format!("/{}/", k.join("/"))).collect();
        git.clean_untracked(&patterns)?;
        for k in &keep {
            kept_without_links(&dir, k)?;
        }
        let head = git.head()?;
        if head != subject {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("the proof tree {} is at {head}, not at {subject}", slash(&dir)),
            ));
        }
        Ok(dir)
    }

    /// A pinned git handle at `dir`.
    fn pinned(&self, dir: &Path) -> Result<Git, CasterError> {
        Ok(Git::open_pinned(dir, self.env.clone(), &self.hooks_dir())?.with_timeout(TREE_GIT_TIMEOUT))
    }

    /// Makes `<worktrees>`, `.proof` and the hooks dir when missing; `.proof` and the hooks dir must be real
    /// directories (the pinned handle checks that the hooks dir is empty).
    fn ensure_dirs(&self) -> Result<(), CasterError> {
        if !self.worktrees.is_absolute() {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("the worktrees dir {} is not absolute", slash(&self.worktrees)),
            ));
        }
        fs::create_dir_all(&self.worktrees).map_err(|e| io_error(&self.worktrees, &e))?;
        for d in [self.proof_dir(), self.hooks_dir()] {
            match fs::symlink_metadata(&d) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir(&d).map_err(|e| io_error(&d, &e))?;
                }
                Err(e) => return Err(io_error(&d, &e)),
                Ok(_) => {}
            }
            if !real_dir(&d) {
                return Err(denied(format!("{} is not a real directory", slash(&d))));
            }
        }
        Ok(())
    }
}

/// A fresh pinned handle on the tree at `dir`, refused unless the tree is its own: a real directory that is its
/// own top level (a deleted `.git` file inside the main checkout would make that the top level), whose git common
/// dir is `common` (not a foreign repository), and whose git dir is an admin dir under `<common>/worktrees/` that
/// points back at `<dir>/.git` (a rewritten `.git` file naming the main checkout's git dir or another worktree's
/// admin dir would make a checkout move that worktree's `HEAD` and index). Anything else would make a checkout or
/// a `clean -ffdx` act on another checkout; the tree is left as it is for the owner to remove.
fn open_tree(main: &Git, dir: &Path, common: &Path) -> Result<Git, CasterError> {
    let refuse = |why: String| {
        denied(format!(
            "the proof tree {} {why}: nothing is checked out or cleaned there; remove it, then run `git worktree prune`",
            slash(dir)
        ))
    };
    if !real_dir(dir) {
        return Err(refuse("is not a real directory".into()));
    }
    let git = main.at(dir)?;
    if !same_path(git.toplevel(), dir) {
        return Err(refuse(format!("is not its own top level ({})", slash(git.toplevel()))));
    }
    let own = git.common_dir()?;
    if !same_path(&own, common) {
        return Err(refuse(format!("belongs to the repository at {}", slash(&own))));
    }
    let admin = git.git_dir()?;
    let under_worktrees = admin.parent().is_some_and(|p| same_path(p, &common.join("worktrees")));
    let back = fs::read_to_string(admin.join("gitdir")).unwrap_or_default();
    let back = back.trim();
    if !under_worktrees || back.is_empty() || !same_path(Path::new(back), &dir.join(".git")) {
        return Err(refuse(format!(
            "uses the git dir {}, which is not its own",
            slash(&admin)
        )));
    }
    Ok(git)
}

/// Empties the directory of the gitlink `path` (from the index, `/`-separated) in the tree at `dir`, as a fresh
/// checkout leaves an uninitialised submodule: whatever stands there (a file, a link, a directory with content)
/// is removed and an empty directory made. A link on the way to it is refused.
fn empty_gitlink(dir: &Path, path: &str) -> Result<(), CasterError> {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..") {
        return Err(denied(format!("the gitlink path {path:?} is not a plain path")));
    }
    let mut at = dir.to_path_buf();
    for p in &parts[..parts.len() - 1] {
        at.push(p);
        if !real_dir(&at) {
            return Err(denied(format!(
                "the gitlink {path} is reached through {}, which is not a real directory",
                slash(&at)
            )));
        }
    }
    at.push(parts[parts.len() - 1]);
    match fs::symlink_metadata(&at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_error(&at, &e)),
        Ok(m) if m.is_dir() && !is_link(&m) => {
            if fs::read_dir(&at).map_err(|e| io_error(&at, &e))?.next().is_none() {
                return Ok(());
            }
            fs::remove_dir_all(&at).map_err(|e| io_error(&at, &e))?;
        }
        Ok(m) if is_link(&m) => {
            fs::remove_file(&at)
                .or_else(|_| fs::remove_dir(&at))
                .map_err(|e| io_error(&at, &e))?;
        }
        Ok(_) => fs::remove_file(&at).map_err(|e| io_error(&at, &e))?,
    }
    fs::create_dir(&at).map_err(|e| io_error(&at, &e))
}

/// Refuses a kept cache any existing part of whose path, from the tree's root, is a link.
fn kept_without_links(dir: &Path, parts: &[String]) -> Result<(), CasterError> {
    let mut at = dir.to_path_buf();
    for p in parts {
        at.push(p);
        match fs::symlink_metadata(&at) {
            Ok(m) if is_link(&m) => {
                return Err(denied(format!(
                    "the kept cache {} is reached through the link {}",
                    parts.join("/"),
                    slash(&at)
                )));
            }
            Ok(m) if m.is_dir() => {}
            _ => return Ok(()),
        }
    }
    Ok(())
}

/// Each `[proof] keep_caches` entry as the parts of a directory path relative to the tree's root: `/` or `\`
/// separated, a leading `./` or `/` and trailing separators dropped; no part empty, `.`, `..` or `.git`, none
/// with a glob or pattern character (`* ? [ ] ! # \ :`), a control character or surrounding spaces.
fn keep_paths(keep: &[String]) -> Result<Vec<Vec<String>>, CasterError> {
    keep.iter()
        .map(|raw| {
            let bad = || {
                CasterError::new(
                    ErrorCode::ConfigInvalid,
                    format!(
                        "[proof] keep_caches entry {:?} is not a directory path relative to the tree's root",
                        one_line(raw, 80)
                    ),
                )
            };
            let norm = raw.replace('\\', "/");
            let norm = norm.strip_prefix("./").unwrap_or(&norm);
            let norm = norm.strip_prefix('/').unwrap_or(norm).trim_end_matches('/');
            if norm.is_empty() {
                return Err(bad());
            }
            let parts: Vec<String> = norm.split('/').map(str::to_string).collect();
            let part_ok = |p: &String| {
                !p.is_empty()
                    && p != "."
                    && p != ".."
                    && !p.eq_ignore_ascii_case(".git")
                    && p.trim() == p
                    && !p.chars().any(|c| c.is_control() || "*?[]!#\\:".contains(c))
            };
            if parts.iter().all(part_ok) {
                Ok(parts)
            } else {
                Err(bad())
            }
        })
        .collect()
}

/// A full commit SHA: 40 (SHA-1) or 64 (SHA-256) lower-case hex characters.
fn full_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn denied(msg: String) -> CasterError {
    CasterError::new(ErrorCode::PolicyDenied, msg)
}

fn io_error(p: &Path, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("{}: {e}", slash(p)))
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_caches_entries_are_plain_relative_dirs() {
        let ok = |v: &[&str]| keep_paths(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            ok(&["obj/", "./game/.godot", "/bin", "a\\b\\"]).unwrap(),
            vec![
                vec!["obj".to_string()],
                vec!["game".into(), ".godot".into()],
                vec!["bin".into()],
                vec!["a".into(), "b".into()],
            ]
        );
        for bad in [
            "", "/", ".", "..", "../x", "a/../b", "*", "**", "obj/*", "!obj", "#x", "c:/x", "a//b", ".git", "x/.GIT",
            " obj", "[ab]", "a\u{7}",
        ] {
            let e = ok(&[bad]).unwrap_err();
            assert_eq!(e.code, ErrorCode::ConfigInvalid, "{bad:?}");
        }
    }

    #[test]
    fn proof_tree_follows_the_items_lease() {
        assert_eq!(ProofTree::for_lease(Some(ExamLease::Display)), ProofTree::Display);
        assert_eq!(ProofTree::for_lease(Some(ExamLease::Quiet)), ProofTree::Headless);
        assert_eq!(ProofTree::for_lease(None), ProofTree::Headless);
    }

    #[test]
    fn proof_subject_sha_must_be_full() {
        assert!(full_sha(&"a".repeat(40)));
        assert!(full_sha(&"0".repeat(64)));
        assert!(!full_sha(&"A".repeat(40)));
        assert!(!full_sha("HEAD"));
        assert!(!full_sha(&"a".repeat(39)));
    }
}
