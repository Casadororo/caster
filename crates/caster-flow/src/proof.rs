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
//! - **Unmeasured.** With `[proof] unmeasured`, the checkout is sparse: the tree's own `info/sparse-checkout`
//!   (in its admin dir, so no config of the repository changes) holds everything but those globs, and only the
//!   tree's checkout calls turn it on (`-c core.sparseCheckout=true`, non-cone). Git sets the skip-worktree mark
//!   of each path left out at every checkout and removes a file a run wrote there.
//! - **Trusted overlay.** After the reset, the trusted paths ([`Harness`]: every `[proof] instrument_paths`
//!   glob, every `specialists/*/proof/`, every input of the items about to run), matched as the merge's
//!   `CharterScope` matches a path (`caster_core::config::PathScope`: case ignored, each path as Windows reads
//!   it), are emptied in the tree, kept caches included, and restored from the integration head's blobs through
//!   the pinned handle, with the integration head's `.gitattributes` (`--attr-source`), so a file the lane added,
//!   changed or removed there is the integration head's again. A link at a trusted path, or on the way to one,
//!   is refused, as is a link or gitlink under a trusted path at the integration head. A file an item runs or
//!   reads (its instrument, a literal `uses` entry, an input) that the integration head lacks, or that lies under
//!   no trusted path, fails the whole run before the tree is touched. Trusted paths are restored even where
//!   `unmeasured` would leave them out.
//! - **Git LFS.** Every checkout in a tree passes `lfs.fetchinclude` naming only the trusted paths' leading
//!   directories and the inputs (the instruments, the exams' data, the goldens), an empty `lfs.fetchexclude` and
//!   `lfs.skipdownloaderrors`, so git-lfs downloads nothing else and a failed download leaves a pointer instead of
//!   failing the checkout. A restored trusted file that is still a pointer is listed ([`Prepared::pointers`]),
//!   and each item that needs one (its instrument, tool chain or inputs, or its specialist's `proof/golden/`)
//!   cannot run ([`Prepared::unfetched`]).
//!
//! What stays soft (§7.9): lane code a run executes can write anywhere the user can, the common git dir and other
//! worktrees included; a tracked file it edits in place with its size and times put back looks unchanged to git,
//! so a checkout of the same blob keeps it outside the trusted paths (the overlay rewrites those whatever their
//! stat). A lane's `.lfsconfig` can still point git-lfs at another server (objects are checked by their hash).

use crate::site::git_env;
use caster_contracts::config::ProofSection;
use caster_contracts::proof::{ExamItem, ExamLease};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{PathScope, windows_reading};
use caster_io::fsx::{is_link, real_dir};
use caster_io::gitx::{Git, GitEnv, Ident, MergeTreeOutcome, TreeFile};
use caster_io::text::one_line;
use caster_op::{Ctx, is_within, same_path};
use std::collections::{BTreeMap, BTreeSet};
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

/// Every specialist's exam directory, configured or not, as the merge's charter scope reads it: its content, and
/// the bare directory (a file or a link in its place).
const PROOF_GLOBS: [&str; 2] = ["specialists/*/proof/**", "specialists/*/proof"];

/// The first line of a Git LFS pointer file, of any spec version.
const LFS_POINTER_HEADS: [&str; 2] = [
    "version https://git-lfs.github.com/spec/",
    "version https://hawser.github.com/spec/",
];

/// The largest a Git LFS pointer file is.
const LFS_POINTER_MAX: u64 = 1024;

/// What a proof tree is measured with besides the subject (§7.3 step 4), all of it read at the integration head:
/// the trusted config and the items about to run, from the integration head's exams.
#[derive(Debug, Clone, Copy)]
pub struct Harness<'a> {
    /// The integration head, a full SHA: every trusted path is restored from it.
    pub integration: &'a str,
    /// The integration head's `[proof]`: `instrument_paths` (trusted), `keep_caches` and `unmeasured`.
    pub proof: &'a ProofSection,
    /// The items about to run, by name (`<specialist>.<name>`): their inputs are trusted, and the files each runs
    /// or reads must be at the integration head.
    pub items: &'a [(&'a str, &'a ExamItem)],
}

/// A proof tree ready for its items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The tree's directory.
    pub dir: PathBuf,
    /// The trusted files restored from the integration head that are still Git LFS pointers (`/`-separated, as
    /// the integration head spells them, sorted).
    pub pointers: Vec<String>,
    /// The items that cannot run, by name: the pointers among the files each needs (its instrument, the files its
    /// `uses` globs match, its inputs, and its specialist's `proof/golden/`).
    pub unfetched: BTreeMap<String, Vec<String>>,
}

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

    /// Makes `tree` if it does not exist yet, resets it to `subject` (a full SHA) and lays the trusted overlay of
    /// `harness` over it (module docs): checked out by force, sparse when `[proof] unmeasured` lists globs, with no
    /// index entry left marked assume-unchanged (nor skip-worktree, but where the sparse checkout puts it), each
    /// gitlink's directory empty, every untracked and ignored file removed except the `keep_caches` directories,
    /// then every trusted path emptied and restored from `harness.integration`.
    ///
    /// Before the tree is touched: `USAGE` for a SHA that is not full, or an integration head that is neither the subject nor its first parent; `CONFIG_INVALID` for a `keep_caches` entry
    /// that is not a plain directory path relative to the tree's root, an `unmeasured` entry the sparse checkout
    /// would read otherwise than the merge's matcher, or an instrument glob that does not compile; `POLICY_DENIED`
    /// for a link or gitlink under a trusted path at the integration head, or a file an item runs or reads that lies
    /// under no trusted path; `NOT_FOUND` for one the integration head lacks. `POLICY_DENIED` before anything is
    /// checked out or removed when the tree, `.proof` or the hooks dir is not a real directory or the tree is not
    /// its own (`open_tree`); before the clean when a mark cannot be cleared, a gitlink is reached through a link or
    /// the tree stopped being its own; after it for a kept cache reached through a link, and before anything is
    /// restored for a link at a trusted path or on the way to one.
    pub fn prepare(&self, tree: ProofTree, subject: &str, harness: &Harness<'_>) -> Result<Prepared, CasterError> {
        for (what, sha) in [
            ("checks out", subject),
            ("restores its trusted paths from", harness.integration),
        ] {
            if !full_sha(sha) {
                return Err(CasterError::new(
                    ErrorCode::Usage,
                    format!("a proof tree {what} a full commit SHA, not {}", one_line(sha, 80)),
                ));
            }
        }
        let keep = keep_paths(&harness.proof.keep_caches)?;
        let sparse = sparse_file(&harness.proof.unmeasured)?;
        let trusted = Trusted::of(harness)?;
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
        // The harness of a subject is its first parent's; the integration head is measured under its own.
        if subject != harness.integration
            && main.rev_parse(&format!("{subject}^1")).ok().as_deref() != Some(harness.integration)
        {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "the integration head {} is neither the subject {subject} nor its first parent",
                    harness.integration
                ),
            ));
        }
        let restore = trusted.files_at(&main, harness.integration)?;
        needs_at_integration(harness, &trusted, &restore)?;
        if !exists {
            main.add_detached_worktree(&dir, subject)?;
        }
        let common = main.common_dir()?;
        let git = open_tree(&main, &dir, &common)?;
        write_sparse(&git, sparse.as_deref())?;
        let include = trusted.fetch_include();
        let co = git.clone().with_config(&tree_config(sparse.is_some(), &include))?;
        co.checkout_detached(subject)?;
        let flagged = co.flagged_index_paths(sparse.is_some())?;
        if !flagged.is_empty() {
            co.clear_index_flags(&flagged)?;
            co.checkout_detached(subject)?;
            if let Some(p) = co.flagged_index_paths(sparse.is_some())?.first() {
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
        // The trusted overlay: emptied, then the integration head's files, through its own attributes.
        let paths: Vec<String> = restore.iter().map(|f| f.path.clone()).collect();
        empty_trusted(&dir, &trusted, &guarded(&trusted, &paths))?;
        git.clone()
            .with_config(&tree_config(false, &include))?
            .checkout_paths_from(harness.integration, &paths)?;
        let pointers = restored(&dir, &paths)?;
        let unfetched = unfetched(harness, &pointers);
        let head = git.head()?;
        if head != subject {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("the proof tree {} is at {head}, not at {subject}", slash(&dir)),
            ));
        }
        Ok(Prepared {
            dir,
            pointers,
            unfetched,
        })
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

/// The trusted paths of a run ([`Harness`]), matched as the merge's charter scope matches a path.
struct Trusted {
    /// Every instrument glob, every specialist's `proof/` and every input (escaped: one file).
    scope: PathScope,
    /// The parts of each, as written (case kept, a leading `./` dropped): `lfs.fetchinclude` names their leading
    /// parts that git-lfs reads as written.
    parts: Vec<Vec<String>>,
    /// The same, each as Windows reads it, lower-cased: the only directories the overlay walks.
    reach: Vec<Vec<String>>,
}

impl Trusted {
    /// `CONFIG_INVALID` for an instrument glob that does not compile.
    fn of(h: &Harness<'_>) -> Result<Self, CasterError> {
        let mut globs: Vec<String> = PROOF_GLOBS.iter().map(|g| (*g).to_string()).collect();
        globs.extend(
            h.proof
                .instrument_paths
                .iter()
                .map(|g| g.trim().to_string())
                .filter(|g| !g.is_empty()),
        );
        let mut parts: Vec<Vec<String>> = globs.iter().map(|g| glob_parts(g)).collect();
        for (_, item) in h.items {
            for input in &item.inputs {
                let input = input.trim().replace('\\', "/");
                let input = input.trim_start_matches("./");
                if !input.is_empty() {
                    globs.push(globset::escape(input));
                    parts.push(glob_parts(input));
                }
            }
        }
        let scope = PathScope::new(&globs).map_err(|g| {
            CasterError::new(
                ErrorCode::ConfigInvalid,
                format!("[proof] instrument_paths: {g:?} is not a valid glob"),
            )
        })?;
        let reach = parts.iter().map(|p| parts_read(&literal_prefix(p).join("/"))).collect();
        Ok(Self { scope, parts, reach })
    }

    /// The trusted files of `rev`: each entry of its tree under a trusted path. `POLICY_DENIED` for a symbolic link
    /// or a gitlink there: the overlay restores files, never a link that could lead out of the tree.
    fn files_at(&self, git: &Git, rev: &str) -> Result<Vec<TreeFile>, CasterError> {
        let mut out = Vec::new();
        for f in git.tree_files(rev)? {
            if !self.scope.holds(&f.path) {
                continue;
            }
            if !f.mode.starts_with("100") {
                let what = match f.mode.as_str() {
                    "120000" => "a symbolic link",
                    "160000" => "a gitlink",
                    _ => "not a file",
                };
                return Err(denied(format!(
                    "{} at the integration head is {what} under a trusted path: a proof tree restores files only",
                    f.path
                )));
            }
            out.push(f);
        }
        Ok(out)
    }

    /// `lfs.fetchinclude`: the leading parts of each trusted glob and each input that git-lfs reads as written (a
    /// literal part, or a whole `*`, one directory: `specialists/*/proof`), comma-separated, cut before a part with
    /// another glob character, a comma (git-lfs splits on it) or surrounding spaces; empty (every path) when one has
    /// no such leading part, so more is fetched, never less.
    fn fetch_include(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        for p in &self.parts {
            let plain: Vec<&str> = p
                .iter()
                .map(String::as_str)
                .take_while(|s| *s == "*" || (!s.contains([',', '*', '?', '[', ']', '{', '}', '\\']) && s.trim() == *s))
                .collect();
            if plain.is_empty() {
                return String::new();
            }
            let joined = plain.join("/");
            if !out.contains(&joined) {
                out.push(joined);
            }
        }
        out.join(",")
    }

    /// Whether the overlay walks into the directory read as `read`: on the way to a trusted prefix, or inside one.
    fn reaches(&self, read: &[String]) -> bool {
        self.reach.iter().any(|p| p.starts_with(read) || read.starts_with(p))
    }
}

/// The parts of a glob or a path, a leading `./` and empty parts dropped.
fn glob_parts(glob: &str) -> Vec<String> {
    glob.trim()
        .trim_start_matches("./")
        .split('/')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

/// The parts of a glob before the first that holds a glob character.
fn literal_prefix(parts: &[String]) -> Vec<String> {
    parts
        .iter()
        .take_while(|p| !p.contains(['*', '?', '[', ']', '{', '}', '\\']))
        .cloned()
        .collect()
}

/// A repository path as Windows reads it, lower-cased: how two spellings of one file compare.
fn lower_reading(p: &str) -> String {
    windows_reading(&p.trim().trim_start_matches("./").replace('\\', "/")).to_lowercase()
}

/// [`lower_reading`]'s parts.
fn parts_read(p: &str) -> Vec<String> {
    lower_reading(p)
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Refuses a run whose items need a file the integration head does not give: the instrument, each `uses` entry
/// that names one file (no glob character), each input. One under no trusted path would be the lane's copy
/// (`POLICY_DENIED`); one the integration head lacks fails the run closed (`NOT_FOUND`). The files a `uses` glob
/// matches are held to the instrument paths by the exam's lint (EX006).
fn needs_at_integration(h: &Harness<'_>, trusted: &Trusted, restore: &[TreeFile]) -> Result<(), CasterError> {
    let have: BTreeSet<String> = restore.iter().map(|f| lower_reading(&f.path)).collect();
    let sha8 = h.integration.get(..8).unwrap_or(h.integration);
    for (name, item) in h.items {
        let uses = item.uses.iter().filter(|u| !u.contains(['*', '?', '[', '{']));
        for p in std::iter::once(&item.instrument).chain(uses).chain(&item.inputs) {
            let p = p.trim();
            if p.is_empty() {
                continue;
            }
            if !trusted.scope.holds(p) {
                return Err(denied(format!(
                    "item {name} runs or reads {p}, which is under no trusted path ([proof] instrument_paths, \
                     specialists/*/proof/, the items' inputs): the lane's copy would be measured"
                )));
            }
            if !have.contains(&lower_reading(p)) {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!("item {name} needs {p}, which the integration head {sha8} does not have: nothing runs"),
                ));
            }
        }
    }
    Ok(())
}

/// The readings (lower-cased, `/`-joined) at which a link is refused besides the trusted paths themselves: each
/// trusted prefix and each directory on the way to it, and each directory on the way to a restored file.
fn guarded(trusted: &Trusted, paths: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut add = |parts: &[String]| {
        for n in 1..=parts.len() {
            out.insert(parts[..n].join("/"));
        }
    };
    for p in &trusted.reach {
        add(p);
    }
    for p in paths {
        let parts = parts_read(p);
        if let Some((_, dirs)) = parts.split_last() {
            add(dirs);
        }
    }
    out
}

/// Empties the trusted paths of the tree at `dir`: each file the trusted scope holds is removed, and each directory
/// it holds once nothing is left in it, kept caches included. Only the directories on the way to a trusted prefix
/// or inside one are walked, never the tree's `.git` and never through a link. A link the scope holds or in
/// `guarded` is refused: nothing is restored through it.
fn empty_trusted(dir: &Path, trusted: &Trusted, guarded: &BTreeSet<String>) -> Result<(), CasterError> {
    empty_under(dir, dir, "", trusted, guarded)
}

fn empty_under(
    tree: &Path,
    at: &Path,
    rel: &str,
    trusted: &Trusted,
    guarded: &BTreeSet<String>,
) -> Result<(), CasterError> {
    for entry in fs::read_dir(at).map_err(|e| io_error(at, &e))? {
        let entry = entry.map_err(|e| io_error(at, &e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if rel.is_empty() && name.eq_ignore_ascii_case(".git") {
            continue;
        }
        let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let path = entry.path();
        let read = parts_read(&child);
        let held = trusted.scope.holds(&child);
        let meta = fs::symlink_metadata(&path).map_err(|e| io_error(&path, &e))?;
        if is_link(&meta) {
            if held || guarded.contains(&read.join("/")) {
                return Err(denied(format!(
                    "{child} in the proof tree {} is a link at or on the way to a trusted path: nothing is \
                     restored through it",
                    slash(tree)
                )));
            }
        } else if meta.is_dir() {
            if held || trusted.reaches(&read) {
                empty_under(tree, &path, &child, trusted, guarded)?;
                if held && fs::read_dir(&path).map_err(|e| io_error(&path, &e))?.next().is_none() {
                    fs::remove_dir(&path).map_err(|e| io_error(&path, &e))?;
                }
            }
        } else if held {
            remove_file_forced(&path)?;
        }
    }
    Ok(())
}

/// Removes a file; on Windows a read-only one too (its read-only attribute cleared first).
fn remove_file_forced(path: &Path) -> Result<(), CasterError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            if let Ok(m) = fs::symlink_metadata(path) {
                let mut perm = m.permissions();
                // Clears FILE_ATTRIBUTE_READONLY; the lint's concern (world-writable modes) is Unix's.
                #[allow(clippy::permissions_set_readonly_false)]
                perm.set_readonly(false);
                fs::set_permissions(path, perm).map_err(|e| io_error(path, &e))?;
            }
            fs::remove_file(path).map_err(|e| io_error(path, &e))
        }
        Err(e) => Err(io_error(path, &e)),
    }
}

/// Checks that each restored path is a file of the tree at `dir` (no link) and returns those still Git LFS
/// pointers, sorted.
fn restored(dir: &Path, paths: &[String]) -> Result<Vec<String>, CasterError> {
    let mut pointers = Vec::new();
    for p in paths {
        let at = dir.join(p);
        match fs::symlink_metadata(&at) {
            Ok(m) if m.is_file() && !is_link(&m) => {
                if m.len() <= LFS_POINTER_MAX && is_lfs_pointer(&at) {
                    pointers.push(p.clone());
                }
            }
            _ => {
                return Err(CasterError::new(
                    ErrorCode::GitFailed,
                    format!(
                        "the trusted file {p} is not a file of the proof tree {} after its restore",
                        slash(dir)
                    ),
                ));
            }
        }
    }
    pointers.sort();
    Ok(pointers)
}

/// Whether the file is a Git LFS pointer: a spec line, then an `oid sha256:` line.
fn is_lfs_pointer(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let text = String::from_utf8_lossy(&bytes);
    LFS_POINTER_HEADS.iter().any(|h| text.starts_with(h)) && text.lines().any(|l| l.starts_with("oid sha256:"))
}

/// The items a pointer keeps from running: by item, the pointers among its instrument, the files its `uses` globs
/// match, its inputs and its specialist's `specialists/<id>/proof/golden/`.
fn unfetched(h: &Harness<'_>, pointers: &[String]) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    if pointers.is_empty() {
        return out;
    }
    for (name, item) in h.items {
        let specialist = name.split('.').next().unwrap_or_default();
        let golden = PathScope::new(&[format!("specialists/{}/proof/golden/**", globset::escape(specialist))]).ok();
        // A glob that does not compile (EX004 refuses one) counts every pointer: fail closed.
        let uses = PathScope::new(&item.uses).ok();
        let direct: BTreeSet<String> = std::iter::once(&item.instrument)
            .chain(&item.inputs)
            .map(|p| lower_reading(p))
            .collect();
        let hit: Vec<String> = pointers
            .iter()
            .filter(|p| {
                direct.contains(&lower_reading(p))
                    || uses.as_ref().is_none_or(|u| u.holds(p))
                    || golden.as_ref().is_none_or(|g| g.holds(p))
            })
            .cloned()
            .collect();
        if !hit.is_empty() {
            out.insert((*name).to_string(), hit);
        }
    }
    out
}

/// The tree's sparse-checkout file for `[proof] unmeasured` (non-cone, gitignore syntax): everything, then each glob
/// left out, anchored at the tree's root (`!/<glob>`); `None` when the list is empty. An entry is a glob relative
/// to the tree's root (a leading `./` or `/` dropped) of literals, `*`, `**` as a whole part, `?` and classes, which
/// git reads as the merge's matcher does (a trailing `/` leaves out a directory); braces, a `\`, a `:`, a leading
/// `!` or `#`, surrounding spaces, a control character, an empty, `.` or `..` part, a `**` inside a part, or a glob
/// the matcher does not compile is `CONFIG_INVALID`.
fn sparse_file(unmeasured: &[String]) -> Result<Option<String>, CasterError> {
    let mut lines = Vec::new();
    for raw in unmeasured {
        let g = raw.strip_prefix("./").or_else(|| raw.strip_prefix('/')).unwrap_or(raw);
        let body = g.strip_suffix('/').unwrap_or(g);
        let ok = !body.is_empty()
            && raw.trim() == raw
            && !body.starts_with(['!', '#'])
            && !body.chars().any(|c| c.is_control() || "{}\\:".contains(c))
            && body
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != ".." && (p == "**" || !p.contains("**")))
            && PathScope::new(&[body]).is_ok();
        if !ok {
            return Err(CasterError::new(
                ErrorCode::ConfigInvalid,
                format!(
                    "[proof] unmeasured entry {:?} is not a path glob relative to the tree's root that a sparse \
                     checkout reads as written",
                    one_line(raw, 80)
                ),
            ));
        }
        lines.push(format!("!/{g}"));
    }
    Ok((!lines.is_empty()).then(|| format!("/*\n{}\n", lines.join("\n"))))
}

/// Writes the sparse-checkout file into the tree's own admin dir (`<git dir>/info/sparse-checkout`), which only
/// the tree's checkouts read, and only those that turn sparse checkout on. With `None` nothing is written: every
/// checkout in the tree then passes `core.sparseCheckout=false`. A link in its place is refused.
fn write_sparse(git: &Git, content: Option<&str>) -> Result<(), CasterError> {
    let Some(text) = content else {
        return Ok(());
    };
    let info = git.git_dir()?.join("info");
    match fs::symlink_metadata(&info) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&info).map_err(|e| io_error(&info, &e))?;
        }
        Err(e) => return Err(io_error(&info, &e)),
        Ok(m) if m.is_dir() && !is_link(&m) => {}
        Ok(_) => return Err(denied(format!("{} is not a real directory", slash(&info)))),
    }
    let file = info.join("sparse-checkout");
    if fs::symlink_metadata(&file).is_ok_and(|m| is_link(&m) || m.is_dir()) {
        return Err(denied(format!("{} is not a file", slash(&file))));
    }
    fs::write(&file, text).map_err(|e| io_error(&file, &e))
}

/// The options of a checkout in a proof tree, whatever the repository's config says: sparse checkout on (non-cone,
/// a file a run left at a left-out path removed) or off, and git-lfs downloading only `include` (no exclusion),
/// leaving a pointer where a download fails.
fn tree_config(sparse: bool, include: &str) -> Vec<String> {
    vec![
        format!("core.sparseCheckout={sparse}"),
        "core.sparseCheckoutCone=false".into(),
        "sparse.expectFilesOutsideOfPatterns=false".into(),
        format!("lfs.fetchinclude={include}"),
        "lfs.fetchexclude=".into(),
        "lfs.skipdownloaderrors=true".into(),
    ]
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
    fn unmeasured_entries_become_anchored_sparse_patterns() {
        let file = |v: &[&str]| sparse_file(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(file(&[]).unwrap(), None);
        assert_eq!(
            file(&["art/source/**", "./refs/", "/*.psd", "art/[ab]?.png"])
                .unwrap()
                .as_deref(),
            Some("/*\n!/art/source/**\n!/refs/\n!/*.psd\n!/art/[ab]?.png\n")
        );
        for bad in [
            "", "/", "{a,b}/**", "!art", "#art", "art\\x", "c:/x", "../x", "a/./b", "a//b", " art", "art ", "a\u{7}",
            "a**b/x", "art/[ab",
        ] {
            let e = file(&[bad]).unwrap_err();
            assert_eq!(e.code, ErrorCode::ConfigInvalid, "{bad:?}");
        }
    }

    #[test]
    fn lfs_fetch_include_names_trusted_dirs_and_inputs() {
        let mut proof = ProofSection::default();
        proof.instrument_paths = vec!["./tools/proof/**".into(), " tools/proof/**".into(), "bin/a,b/**".into()];
        let mut it = ExamItem::default();
        it.inputs = vec!["game/data/levels.toml".into()];
        let items = [("alpha.x", &it)];
        let sha = "a".repeat(40);
        let h = Harness {
            integration: &sha,
            proof: &proof,
            items: &items,
        };
        let t = Trusted::of(&h).unwrap();
        assert_eq!(
            t.fetch_include(),
            "specialists/*/proof,tools/proof,bin,game/data/levels.toml"
        );
        // The walk goes on the way to each prefix and inside it, nowhere else, whatever the case or a trailing dot.
        let walks = |p: &str| t.reaches(&parts_read(p));
        for yes in [
            "tools",
            "TOOLS/Proof.",
            "tools/proof/lib/x",
            "specialists/a/canon",
            "game/data",
        ] {
            assert!(walks(yes), "{yes}");
        }
        for no in ["src", "game/art", "toolsx/proof"] {
            assert!(!walks(no), "{no}");
        }
        assert!(t.scope.holds("TOOLS/proof/x.py") && t.scope.holds("Game/Data/Levels.toml"));
        assert!(!t.scope.holds("game/data/other.toml"));
        // A trusted glob with no leading directory: git-lfs fetches every path.
        let mut open = ProofSection::default();
        open.instrument_paths = vec!["**/proof/*.py".into()];
        assert_eq!(Trusted::of(&Harness { proof: &open, ..h }).unwrap().fetch_include(), "");
        // An instrument glob that does not compile.
        let mut broken = ProofSection::default();
        broken.instrument_paths = vec!["tools/[".into()];
        let e = Trusted::of(&Harness { proof: &broken, ..h }).err().unwrap();
        assert_eq!(e.code, ErrorCode::ConfigInvalid);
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
