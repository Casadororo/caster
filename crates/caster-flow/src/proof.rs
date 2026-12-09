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
//!   there for the next run, by design. Lane-built code writes them, so [`ProofTrees::clear_caches`] empties them in
//!   both trees whenever a proof step's fingerprint differs from the one they were last cleared under, and once a week
//!   whatever it is (§7.9); `.proof/caches.json` records when and under which.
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
//! - **Allowed instruments** (SP17.b, §7.6). A slice that changes instrument paths is measured with its own
//!   instruments only once the owner's Allow binds its lane head ([`Harness::allowed`], which the engine checks when
//!   the job starts): then the paths under `[proof] instrument_paths` are restored from the subject instead, the
//!   would-be merge commit of that lane head, and each such entry there (mode and blob, or its absence) must be the
//!   integration head's or the allowed commit's, so no textual merge of the two that the owner never saw runs. A link
//!   or gitlink under the instrument paths there, or two of their paths one file system reads as one, is refused.
//!   Every other trusted path is the integration head's as always.
//! - **Git LFS.** Every checkout in a tree passes `lfs.fetchinclude` naming only the trusted paths' leading
//!   directories and the inputs (the instruments, the exams' data, the goldens), an empty `lfs.fetchexclude` and
//!   `lfs.skipdownloaderrors`, so git-lfs downloads nothing else and a failed download leaves a pointer instead of
//!   failing the checkout. A restored trusted file that is still a pointer is listed ([`Prepared::pointers`]),
//!   and each item that needs one (its instrument, tool chain or inputs, or its specialist's `proof/golden/`)
//!   cannot run ([`Prepared::unfetched`]).
//! - **Runner.** [`ProofTrees::run_item`] runs one item in a prepared tree (§7.3 steps 5 and 6): its `args`
//!   template filled word by word with checked values only ([`ProofTrees::stage_item`]), never a shell line, the
//!   program chosen by the instrument's extension with any interpreter found on the proof `PATH`, the environment
//!   cleared to `PATH`, `SystemRoot`, `[proof] env`, a fresh `TEMP` and [`OUT_VAR`], the process tree killed at
//!   the timeout, and the result read from [`RESULT_FILE`] (its `value`, never a `pass`). The caller compares the
//!   value with the threshold. [`ProofTrees::fingerprint`] records the OS build and each `[proof] fingerprint`
//!   command's output, run the same way outside the trees. [`ProofTrees::run_operator_noting`] runs a kill table's
//!   mutant operator (§7.6) the same way: a file under the instrument paths, with `--in <golden> --out <file>` and
//!   `--<name> <value>` per parameter.
//!
//! What stays soft (§7.9): lane code a run executes can write anywhere the user can, the common git dir and other
//! worktrees included; a tracked file it edits in place with its size and times put back looks unchanged to git,
//! so a checkout of the same blob keeps it outside the trusted paths (the overlay rewrites those whatever their
//! stat). A lane's `.lfsconfig` can still point git-lfs at another server (objects are checked by their hash).

use crate::site::git_env;
use caster_contracts::config::ProofSection;
use caster_contracts::proof::{ExamItem, ExamLease};
/// The environment a receipt was measured in, as the receipt records it (`caster.receipt/1`).
pub use caster_contracts::proof::{Fingerprint, FingerprintLine};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{PathScope, windows_reading};
use caster_core::proof::{INSTRUMENT_EXTENSIONS, Runner, plain_path, runner_of};
use caster_formats::exam::{self, Placeholder};
use caster_formats::secrets::redact;
use caster_io::fsx::{is_link, real_dir};
use caster_io::gitx::{Git, GitEnv, Ident, MergeTreeOutcome, TreeFile};
use caster_io::proc::{self, EnvPolicy, RunOpts};
use caster_io::text::one_line;
use caster_op::{Ctx, is_within, same_path};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The engine-owned directory under `<worktrees>` that holds the proof trees.
pub const PROOF_DIR: &str = ".proof";

/// The record under [`PROOF_DIR`] of the last time the kept caches were cleared ([`ProofTrees::clear_caches`]).
pub const CACHES_FILE: &str = "caches.json";

/// How long kept caches live under one fingerprint before they are cleared anyway (§7.9): a week, in seconds.
pub const CACHES_MAX_AGE_SECS: i64 = 7 * 24 * 3600;

/// `.proof/caches.json`: the fingerprint (its digest) the kept caches were last cleared under, and when.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct CachesMark {
    fingerprint: String,
    cleared: Option<chrono::DateTime<chrono::Utc>>,
}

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
    /// The integration head, a full SHA: every trusted path is restored from it, but the instrument paths when
    /// [`Harness::allowed`] names a commit.
    pub integration: &'a str,
    /// The lane head whose instrument changes the owner's Allow binds, a full SHA, the subject's second parent: the
    /// instrument paths are restored from the subject, each entry the integration head's or this commit's (module
    /// docs). `None` for every other run.
    pub allowed: Option<&'a str>,
    /// The integration head's `[proof]`: `instrument_paths` (trusted), `keep_caches` and `unmeasured`.
    pub proof: &'a ProofSection,
    /// The items about to run, by name (`<specialist>.<name>`): their inputs are trusted, and the files each runs
    /// or reads must be at the integration head.
    pub items: &'a [(&'a str, &'a ExamItem)],
}

/// A proof tree ready for its items. Only [`ProofTrees::prepare`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Prepared {
    /// The tree's directory.
    pub dir: PathBuf,
    /// The trusted files restored from the integration head that are still Git LFS pointers (`/`-separated, as
    /// the integration head spells them, sorted).
    pub pointers: Vec<String>,
    /// The items that cannot run, by name: the pointers among the files each needs (its instrument, the files its
    /// `uses` globs match, its inputs, and its specialist's `proof/golden/`).
    pub unfetched: BTreeMap<String, Vec<String>>,
    /// The integration head the trusted paths were restored from.
    pub integration: String,
    /// The allowed lane head whose instruments the subject carries ([`Harness::allowed`]), when the instrument paths
    /// were restored from the subject.
    pub allowed: Option<String>,
    /// The items the tree was prepared for, by name, sorted: the only ones [`ProofTrees::run_item`] runs in it.
    pub items: Vec<String>,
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
    /// The engine's `PATH` and `SystemRoot`, as the context read them: an instrument gets them (`PATH` unless
    /// `[proof] env` sets one).
    path: Option<String>,
    system_root: Option<String>,
}

impl ProofTrees {
    /// The proof trees under `worktrees` (absolute, as the engine computes `[engine] worktrees`) of the repository
    /// whose main checkout is `main_root`; git runs with `ctx`'s git environment.
    pub fn new(ctx: &Ctx, main_root: &Path, worktrees: &Path) -> Self {
        Self {
            main_root: main_root.to_path_buf(),
            worktrees: worktrees.to_path_buf(),
            env: git_env(ctx),
            path: ctx.env.get("PATH").map(str::to_string),
            system_root: ctx.env.get("SystemRoot").map(str::to_string),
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

    /// `<worktrees>/.proof/tmp`: each run's scratch, `<step>/<item>/` (`out/`, `temp/`, `output.log`).
    pub fn tmp_dir(&self) -> PathBuf {
        self.proof_dir().join(TMP_DIR)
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
            ("restores allowed instruments of", harness.allowed.unwrap_or(subject)),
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
        // Allowed instruments come from the subject, the would-be merge commit of the allowed lane head.
        if let Some(allowed) = harness.allowed
            && (subject == harness.integration
                || main.rev_parse(&format!("{subject}^2")).ok().as_deref() != Some(allowed))
        {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("the allowed lane head {allowed} is not the second parent of the subject {subject}"),
            ));
        }
        let mut restore = trusted.files_at(&main, harness.integration)?;
        let mut from_subject: Vec<String> = Vec::new();
        if let Some(allowed) = harness.allowed {
            let scope = instrument_scope(harness)?;
            restore.retain(|f| !scope.holds(&f.path));
            let carried = allowed_instruments(&main, &scope, harness.integration, allowed, subject)?;
            from_subject = carried.iter().map(|f| f.path.clone()).collect();
            restore.extend(carried);
        }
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
        // The trusted overlay: emptied, then the integration head's files, through its own attributes, and allowed
        // instruments from the subject, through the subject's.
        let paths: Vec<String> = restore.iter().map(|f| f.path.clone()).collect();
        empty_trusted(&dir, &trusted, &guarded(&trusted, &paths))?;
        let restorer = git.clone().with_config(&tree_config(false, &include))?;
        let (subject_paths, head_paths): (Vec<String>, Vec<String>) =
            paths.iter().cloned().partition(|p| from_subject.contains(p));
        restorer.checkout_paths_from(harness.integration, &head_paths)?;
        restorer.checkout_paths_from(subject, &subject_paths)?;
        let pointers = restored(&dir, &paths)?;
        let unfetched = unfetched(harness, &pointers);
        let head = git.head()?;
        if head != subject {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("the proof tree {} is at {head}, not at {subject}", slash(&dir)),
            ));
        }
        let mut items: Vec<String> = harness.items.iter().map(|(n, _)| (*n).to_string()).collect();
        items.sort();
        items.dedup();
        Ok(Prepared {
            dir,
            pointers,
            unfetched,
            integration: harness.integration.to_string(),
            allowed: harness.allowed.map(str::to_string),
            items,
        })
    }

    /// Empties the kept caches (`[proof] keep_caches`) of both proof trees when `fingerprint` (the digest of a proof
    /// step's fingerprint) is not the one they were last cleared under, or [`CACHES_MAX_AGE_SECS`] have passed since,
    /// then records both in `.proof/caches.json` (§7.9: lane-built code writes them). A record that does not read is
    /// none, so they are cleared. Each cache is removed as the tree holds it: a link on the way or in its place is
    /// left (the next [`ProofTrees::prepare`] refuses it), and nothing under it is followed. Returns whether it
    /// cleared. `CONFIG_INVALID` for a `keep_caches` entry `prepare` would refuse.
    pub fn clear_caches(
        &self,
        proof: &ProofSection,
        fingerprint: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool, CasterError> {
        let keep = keep_paths(&proof.keep_caches)?;
        let mark_path = self.proof_dir().join(CACHES_FILE);
        let mark: CachesMark = fs::symlink_metadata(&mark_path)
            .ok()
            .filter(|m| m.is_file() && !is_link(m) && m.len() <= 64 * 1024)
            .and_then(|_| fs::read(&mark_path).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let fresh = mark.fingerprint == fingerprint
            && mark
                .cleared
                .is_some_and(|t| t <= now && (now - t).num_seconds() < CACHES_MAX_AGE_SECS);
        if fresh {
            return Ok(false);
        }
        self.ensure_dirs()?;
        for tree in [ProofTree::Display, ProofTree::Headless] {
            let dir = self.tree_dir(tree);
            if !real_dir(&dir) {
                continue;
            }
            for parts in &keep {
                let at = parts.iter().fold(dir.clone(), |p, part| p.join(part));
                if caster_io::fsx::link_below(&dir, &at).is_some() || !real_dir(&at) {
                    continue;
                }
                fs::remove_dir_all(&at).map_err(|e| io_error(&at, &e))?;
            }
        }
        let next = CachesMark {
            fingerprint: fingerprint.to_string(),
            cleared: Some(now),
        };
        let bytes = serde_json::to_vec_pretty(&next)
            .map_err(|_| CasterError::new(ErrorCode::Internal, "cannot serialise the caches record"))?;
        if fs::symlink_metadata(&mark_path).is_ok_and(|m| !m.is_file() || is_link(&m)) {
            return Err(denied(format!("{} is not a regular file", slash(&mark_path))));
        }
        fs::write(&mark_path, bytes).map_err(|e| io_error(&mark_path, &e))?;
        Ok(true)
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

/// One item to run in a prepared tree (§7.3 steps 5 and 6).
#[derive(Debug, Clone, Copy)]
pub struct ItemCall<'a> {
    /// The proof step the item runs for: its scratch is `<worktrees>/.proof/tmp/<step>/<item>/`.
    pub step: &'a str,
    /// The item, by name (`<specialist>.<name>`): one of the items the tree was prepared for, defined by the
    /// harness's.
    pub name: &'a str,
    /// The value of each settable placeholder its `args` holds (`scene`), from a brief's `proof:` line or the
    /// exam's `[regression] args`: each passes `arg_value_ok`, and a scene is one of the item's `scenes`.
    pub values: &'a BTreeMap<String, String>,
    /// The artifact directory of the item `from` names, for `{from}`: an absolute real directory.
    pub from: Option<&'a Path>,
    /// The seed the caller drew and records, for `{seed}`.
    pub seed: Option<u32>,
    /// When the item's process tree is killed and the item fails.
    pub timeout: Duration,
}

/// What runs for an item: a program and its arguments, never a shell line, built from the integration head's
/// template and checked values only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// The program, an absolute path: the instrument itself (`.exe`) or its interpreter on the proof `PATH`.
    pub program: PathBuf,
    /// Its arguments: the interpreter's options and the instrument (unless `.exe`), then the filled `args`.
    pub args: Vec<String>,
    /// The prepared tree.
    pub cwd: PathBuf,
    /// The whole environment (§7.3 step 6): `PATH`, `SystemRoot`, `[proof] env`, a fresh `TEMP`, `TMP` and
    /// `TMPDIR`, and [`OUT_VAR`]. Nothing else of the engine's.
    pub env: Vec<(String, String)>,
    pub timeout: Duration,
    /// `{out}`: the fresh directory the instrument writes its artifacts and [`RESULT_FILE`] into.
    pub out: PathBuf,
    /// The fresh `TEMP`.
    pub temp: PathBuf,
    /// The instrument's stdout and stderr.
    pub log: PathBuf,
}

/// How an item ended. The engine compares a value with the integration head's threshold itself.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ItemEnd {
    /// Nothing ran: the item cannot pass yet ([`not_armed`]).
    NotArmed(String),
    /// It exited 0 within its timeout and [`RESULT_FILE`] gave this value. Any other field (a `pass`) is ignored.
    Value(f64),
    /// Its process tree was killed at its timeout.
    TimedOut,
    /// It ended with another code than 0, or was killed: how. A value it wrote is not read.
    Crashed(String),
    /// It exited 0 but left no usable [`RESULT_FILE`], or nothing ran because a file it needs is still a Git LFS
    /// pointer: why.
    Missing(String),
}

/// One item's run: how it ended, and what ran (none when nothing did).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemRun {
    pub end: ItemEnd,
    pub invocation: Option<Invocation>,
}

/// One mutant operator to run in a prepared tree ([`ProofTrees::run_operator_noting`], docs/design/specialists.md
/// §7.6): a Head operator, `tools/proof/mutate/<op>.<ext>`, turning a golden into a mutant its item must fail.
#[derive(Debug, Clone, Copy)]
pub struct OperatorCall<'a> {
    /// The proof step it runs for.
    pub step: &'a str,
    /// Its scratch directory's name under the step's (one plain path part).
    pub name: &'a str,
    /// The operator, a repository path under `[proof] instrument_paths`.
    pub operator: &'a str,
    /// `--in`: the golden, an absolute path to a regular file.
    pub input: &'a Path,
    /// `--out`: the mutant to write, an absolute path in an existing real directory.
    pub output: &'a Path,
    /// Each parameter by name, a plain decimal number: `--<name> <value>`.
    pub params: &'a BTreeMap<String, String>,
    pub timeout: Duration,
}

/// How a mutant operator ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum OperatorEnd {
    /// It exited 0 within its timeout, and a file is at `--out`.
    Made,
    /// Its process tree was killed at its timeout.
    TimedOut,
    /// It ended with another code than 0, or was killed: how.
    Crashed(String),
    /// It exited 0 and left nothing usable: why.
    Missing(String),
}

/// The directory under [`PROOF_DIR`] that holds each run's scratch.
pub const TMP_DIR: &str = "tmp";

/// The file an instrument writes into its `{out}` directory: a JSON object whose `value` is a finite number.
pub const RESULT_FILE: &str = "result.json";

/// The variable that names the `{out}` directory to every instrument, so one whose `args` has no `{out}` (a judge
/// that only reads) still knows where to write [`RESULT_FILE`].
pub const OUT_VAR: &str = "CASTER_PROOF_OUT";

/// The largest [`RESULT_FILE`] read; a larger one is missing.
const RESULT_MAX: u64 = 64 * 1024;

/// How long one `[proof] fingerprint` command may take.
const FINGERPRINT_TIMEOUT: Duration = Duration::from_secs(60);

/// The most characters of one fingerprint command's output.
pub const FINGERPRINT_MAX_CHARS: usize = 1000;

/// The most bytes of one fingerprint command's log read.
const FINGERPRINT_READ: u64 = 16 * 1024;

/// The scratch directory of a step's fingerprint, beside its items' (no item name starts with a dot).
const FINGERPRINT_DIR: &str = ".fingerprint";

/// Why an item cannot pass yet and is not run: `caster_formats::exam::not_armed`, which the brief lint (BR011) also
/// reads.
pub use caster_formats::exam::not_armed;

impl ProofTrees {
    /// Stages `call`'s item in `prepared` (made by [`ProofTrees::prepare`] with `harness`): makes its scratch fresh,
    /// removing an earlier run's, and returns what runs. The scratch, `<worktrees>/.proof/tmp/<step>/<item>/`,
    /// holds `out/` (`{out}`), `temp/` and `output.log`, outside the ops dir, the lane's scratch and the tree.
    /// Whether the item is armed is the caller's ([`not_armed`]; [`ProofTrees::run_item`] checks it).
    ///
    /// The program follows the instrument's exact extension (`caster_core::proof::runner_of`): `.py` as `python
    /// -I` (`python3` first off Windows), `.ps1` as `powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass
    /// -File` (`pwsh` off Windows; a policy Group Policy sets still wins over this process's), `.sh` as `sh` (else
    /// Git for Windows' own, else `/bin/sh`), `.exe` directly; each interpreter is found on the proof `PATH` only,
    /// in its absolute directories. Each word of `args` (split on whitespace, no
    /// quoting, no shell) is filled: `{scene}` from `call.values`, `{out}` the fresh directory, `{from}` the
    /// directory `call.from` names, `{input:N}` the tree's file of the item's `inputs[N]`, `{seed}` `call.seed`;
    /// every path given as an absolute `/`-separated path.
    ///
    /// `USAGE` for a step or item name that is not one plain path part, a zero timeout, a tree prepared from
    /// another integration head or not for this item, a value for a placeholder the item's `args` does not hold,
    /// one that fails `arg_value_ok` or a scene outside `scenes`, a placeholder with no value, or a `{from}` that is
    /// not an absolute real directory. `POLICY_DENIED` for a tree that is not one of these proof trees, an
    /// instrument whose extension the runner does not start, an instrument or input that is not a plain
    /// repository path under a trusted path, or one reached through a link or that is not a file; `NOT_FOUND` for
    /// one missing from the tree or an interpreter missing from the proof `PATH`; `CONFIG_INVALID` for a `[proof]
    /// env` entry that is not `KEY=VALUE`.
    pub fn stage_item(
        &self,
        prepared: &Prepared,
        harness: &Harness<'_>,
        call: &ItemCall<'_>,
    ) -> Result<Invocation, CasterError> {
        let item = self.prepared_item(prepared, harness, call.name)?;
        scratch_part(call.step)?;
        scratch_part(call.name)?;
        if call.timeout.is_zero() {
            return Err(usage(format!("item {} has no timeout", call.name)));
        }
        let Some(runner) = runner_of(&item.instrument) else {
            return Err(denied(format!(
                "item {} runs {}, whose extension the proof runner does not start ({})",
                call.name,
                one_line(&item.instrument, 120),
                INSTRUMENT_EXTENSIONS.join(", ")
            )));
        };
        let trusted = Trusted::of(harness)?;
        let dir = &prepared.dir;
        let script = trusted_file(dir, &trusted, &item.instrument)?;
        checked_values(call.name, item, call.values)?;
        exam::placeholders(&item.args).map_err(|e| usage(format!("item {}: args: {e}", call.name)))?;
        let scratch = self.tmp_dir().join(call.step).join(call.name);
        let out = scratch.join("out");
        let temp = scratch.join("temp");
        let mut filled = Vec::new();
        for word in item.args.split_ascii_whitespace() {
            filled.push(fill(word, &mut |p| match p {
                Placeholder::Scene => call
                    .values
                    .get("scene")
                    .cloned()
                    .ok_or_else(|| usage(format!("item {} takes {{scene}} and was given none", call.name))),
                Placeholder::Out => Ok(slash(&out)),
                Placeholder::From => match call.from {
                    Some(f) if f.is_absolute() && real_dir(f) => Ok(slash(f)),
                    Some(f) => Err(usage(format!(
                        "item {}: {{from}} {} is not an absolute real directory",
                        call.name,
                        slash(f)
                    ))),
                    None => Err(usage(format!("item {} takes {{from}} and was given none", call.name))),
                },
                Placeholder::Input(n) => match item.inputs.get(n) {
                    Some(input) => trusted_file(dir, &trusted, input).map(|p| slash(&p)),
                    None => Err(usage(format!("item {} has no input {n}", call.name))),
                },
                Placeholder::Seed => call
                    .seed
                    .map(|s| s.to_string())
                    .ok_or_else(|| usage(format!("item {} takes {{seed}} and was given none", call.name))),
                _ => Err(usage(format!(
                    "item {}: a placeholder the runner does not fill",
                    call.name
                ))),
            })?);
        }
        let env = self.proof_env(harness.proof, &temp, Some(&out))?;
        let path = env.iter().find(|(k, _)| same_var(k, "PATH")).map(|(_, v)| v.as_str());
        let script_arg = slash(&script);
        let (program, mut args) = match runner {
            Runner::Exe => (script, Vec::new()),
            Runner::Python => (interpreter(PYTHON, path)?, vec!["-I".to_string(), script_arg]),
            Runner::PowerShell => (
                interpreter(POWERSHELL, path)?,
                ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]
                    .into_iter()
                    .map(str::to_string)
                    .chain([script_arg])
                    .collect(),
            ),
            Runner::Shell => (shell(path)?, vec![script_arg]),
            _ => {
                return Err(denied(format!(
                    "item {}: the proof runner does not start {}",
                    call.name,
                    one_line(&item.instrument, 120)
                )));
            }
        };
        args.extend(filled);
        self.ensure_dirs()?;
        fresh_dir(&self.proof_dir(), &[TMP_DIR, call.step, call.name])?;
        for d in [&out, &temp] {
            fs::create_dir(d).map_err(|e| io_error(d, &e))?;
        }
        Ok(Invocation {
            program,
            args,
            cwd: dir.clone(),
            env,
            timeout: call.timeout,
            out,
            temp,
            log: scratch.join("output.log"),
        })
    }

    /// Runs `call`'s item in `prepared` (§7.3 step 6) and reads its result. Nothing runs for an item that is not
    /// armed ([`not_armed`]) or one a Git LFS pointer keeps from running ([`Prepared::unfetched`]). Otherwise
    /// [`ProofTrees::stage_item`] runs with nothing of the engine's environment but what it lists, its stdout
    /// and stderr on its log, and its process tree killed at the timeout (`caster_io::proc::run_tree`: on
    /// Windows a process that left the tree survives). Errors as [`ProofTrees::stage_item`]'s, and `IO` when the
    /// instrument cannot be started or waited for, or its log written: the runner's failure, not the item's.
    pub fn run_item(
        &self,
        prepared: &Prepared,
        harness: &Harness<'_>,
        call: &ItemCall<'_>,
    ) -> Result<ItemRun, CasterError> {
        self.run_item_noting(prepared, harness, call, &mut |_| {})
    }

    /// [`ProofTrees::run_item`], telling `started` the instrument's pid once it runs
    /// (`caster_io::proc::run_tree_noting`), so a caller that may be killed meanwhile records it for whoever kills
    /// the tree after it. Nothing is told when nothing runs.
    pub fn run_item_noting(
        &self,
        prepared: &Prepared,
        harness: &Harness<'_>,
        call: &ItemCall<'_>,
        started: &mut dyn FnMut(u32),
    ) -> Result<ItemRun, CasterError> {
        let item = self.prepared_item(prepared, harness, call.name)?;
        if let Some(why) = not_armed(item) {
            return Ok(ItemRun {
                end: ItemEnd::NotArmed(why),
                invocation: None,
            });
        }
        if let Some(pointers) = prepared.unfetched.get(call.name) {
            return Ok(ItemRun {
                end: ItemEnd::Missing(format!(
                    "it needs files that are still Git LFS pointers: {}",
                    one_line(&pointers.join(", "), 200)
                )),
                invocation: None,
            });
        }
        let inv = self.stage_item(prepared, harness, call)?;
        let opts = RunOpts {
            cwd: Some(inv.cwd.clone()),
            timeout: Some(inv.timeout),
            env: EnvPolicy::Clear {
                keep: Vec::new(),
                set: inv.env.clone(),
            },
            stdin: None,
        };
        let o = proc::run_tree_noting(&inv.program, &inv.args, &opts, &inv.log, started)?;
        let end = match o {
            o if o.timed_out => ItemEnd::TimedOut,
            o if o.code != Some(0) => ItemEnd::Crashed(match o.code {
                Some(c) => format!("exit {c}"),
                None => "killed".into(),
            }),
            _ => read_result(&inv.out),
        };
        Ok(ItemRun {
            end,
            invocation: Some(inv),
        })
    }

    /// The fingerprint of `step`'s receipt: the OS build and each `[proof] fingerprint` command's output, run as an
    /// instrument is (an argv split on whitespace, no shell; the item environment, a fresh `TEMP`) with the
    /// fresh `<worktrees>/.proof/tmp/<step>/.fingerprint/` as its directory, never a proof tree, for at most a
    /// minute. A command's program is a bare name found on the proof `PATH` (on Windows `<name>.exe`) or an
    /// absolute path; one not there is recorded as not found. `CONFIG_INVALID` for an empty command, a program
    /// that is a relative path, or a bad `[proof] env` entry; `USAGE` for a step name that is not one plain path
    /// part.
    pub fn fingerprint(&self, step: &str, proof: &ProofSection) -> Result<Fingerprint, CasterError> {
        scratch_part(step)?;
        let mut commands: Vec<(String, PathBuf, Vec<String>)> = Vec::new();
        for raw in &proof.fingerprint {
            let words: Vec<&str> = raw.split_ascii_whitespace().collect();
            let Some((first, rest)) = words.split_first() else {
                return Err(CasterError::new(
                    ErrorCode::ConfigInvalid,
                    "[proof] fingerprint holds an empty command",
                ));
            };
            let at = Path::new(first);
            if first.contains(['/', '\\', ':']) && !at.is_absolute() {
                return Err(CasterError::new(
                    ErrorCode::ConfigInvalid,
                    format!(
                        "[proof] fingerprint command {:?}: its program is a bare name on the PATH or an absolute path",
                        one_line(raw, 80)
                    ),
                ));
            }
            commands.push((
                raw.clone(),
                at.to_path_buf(),
                rest.iter().map(|w| (*w).to_string()).collect(),
            ));
        }
        self.ensure_dirs()?;
        let dir = fresh_dir(&self.proof_dir(), &[TMP_DIR, step, FINGERPRINT_DIR])?;
        let temp = dir.join("temp");
        fs::create_dir(&temp).map_err(|e| io_error(&temp, &e))?;
        let env = self.proof_env(proof, &temp, None)?;
        let path = env.iter().find(|(k, _)| same_var(k, "PATH")).map(|(_, v)| v.as_str());
        let mut lines = Vec::new();
        for (n, (command, program, args)) in commands.into_iter().enumerate() {
            let found = if program.is_absolute() {
                fs::symlink_metadata(&program)
                    .is_ok_and(|m| !m.is_dir())
                    .then_some(program)
            } else {
                find_on(&[&program.to_string_lossy()], path)
            };
            let output = match found {
                None => "not found on the proof PATH".to_string(),
                Some(program) => {
                    let log = dir.join(format!("{}.log", n + 1));
                    let opts = RunOpts {
                        cwd: Some(dir.clone()),
                        timeout: Some(FINGERPRINT_TIMEOUT),
                        env: EnvPolicy::Clear {
                            keep: Vec::new(),
                            set: env.clone(),
                        },
                        stdin: None,
                    };
                    match proc::run_tree(&program, &args, &opts, &log) {
                        Err(e) => format!("cannot start: {}", e.message),
                        Ok(o) if o.timed_out => "timed out".into(),
                        Ok(o) => {
                            let text = fingerprint_text(&log);
                            match o.code {
                                Some(0) => text,
                                Some(c) => format!("exit {c}: {text}"),
                                None => format!("killed: {text}"),
                            }
                        }
                    }
                }
            };
            let mut line = FingerprintLine::default();
            line.command = command;
            line.output = output.trim().to_string();
            lines.push(line);
        }
        let mut f = Fingerprint::default();
        f.os = proc::os_build();
        f.commands = lines;
        Ok(f)
    }

    /// Runs the mutant operator of `call` in `prepared` (made by [`ProofTrees::prepare`] with `harness`; docs/design/
    /// specialists.md §7.6): the program `<operator>` names, which must lie under `[proof] instrument_paths` (so the
    /// overlay restored it from the integration head) and start by its exact extension, as an instrument does, with
    /// `--in <input> --out <output>` and each parameter as `--<name> <value>` (in name order), never a shell line;
    /// the environment an instrument gets (no [`OUT_VAR`]); its tree killed at the timeout; its stdout and stderr on
    /// `<worktrees>/.proof/tmp/<step>/<name>/output.log`. `started` is told its pid once it runs. A file at `output`
    /// after an exit 0 within the timeout is [`OperatorEnd::Made`].
    ///
    /// `USAGE` for a step or scratch name that is not one plain path part, a zero timeout, a tree prepared from
    /// another integration head, an input that is not an absolute regular file, an output whose directory is not an
    /// absolute real directory, a parameter name outside `[a-z][a-z0-9_]*` or a value that is not a plain decimal
    /// number. `POLICY_DENIED` for a tree that is not one of these proof trees, an operator outside the instrument
    /// paths, of an extension the runner does not start, or reached through a link; `NOT_FOUND` for one missing from
    /// the tree or an interpreter missing from the proof `PATH`. `IO` when it cannot be started or waited for.
    pub fn run_operator_noting(
        &self,
        prepared: &Prepared,
        harness: &Harness<'_>,
        call: &OperatorCall<'_>,
        started: &mut dyn FnMut(u32),
    ) -> Result<OperatorEnd, CasterError> {
        self.our_tree(prepared, harness)?;
        scratch_part(call.step)?;
        scratch_part(call.name)?;
        if call.timeout.is_zero() {
            return Err(usage(format!("operator {} has no timeout", call.name)));
        }
        let globs: Vec<&str> = harness
            .proof
            .instrument_paths
            .iter()
            .map(|g| g.trim())
            .filter(|g| !g.is_empty())
            .collect();
        let under = PathScope::new(&globs).is_ok_and(|s| s.holds(call.operator));
        if globs.is_empty() || !under {
            return Err(denied(format!(
                "the operator {} is under no [proof] instrument_paths glob: only the trusted overlay's instruments run",
                one_line(call.operator, 120)
            )));
        }
        let Some(runner) = runner_of(call.operator) else {
            return Err(denied(format!(
                "the operator {} has an extension the proof runner does not start ({})",
                one_line(call.operator, 120),
                INSTRUMENT_EXTENSIONS.join(", ")
            )));
        };
        let script = trusted_file(&prepared.dir, &Trusted::of(harness)?, call.operator)?;
        let is_file = |p: &Path| p.is_absolute() && fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !is_link(&m));
        if !is_file(call.input) {
            return Err(usage(format!(
                "operator {}: its input is not an absolute file",
                call.name
            )));
        }
        if !call.output.is_absolute() || !call.output.parent().is_some_and(real_dir) {
            return Err(usage(format!(
                "operator {}: its output's directory is not an absolute real directory",
                call.name
            )));
        }
        let mut words = vec![
            "--in".to_string(),
            slash(call.input),
            "--out".to_string(),
            slash(call.output),
        ];
        for (k, v) in call.params {
            let name_ok = k.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
                && k.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            let digits = v.strip_prefix('-').unwrap_or(v);
            let (whole, frac) = digits.split_once('.').unwrap_or((digits, "0"));
            let value_ok = !whole.is_empty()
                && !frac.is_empty()
                && whole.bytes().all(|b| b.is_ascii_digit())
                && frac.bytes().all(|b| b.is_ascii_digit());
            if !name_ok || !value_ok {
                return Err(usage(format!(
                    "operator {}: parameter {} = {} is not a name and a plain decimal number",
                    call.name,
                    one_line(k, 40),
                    one_line(v, 40)
                )));
            }
            words.push(format!("--{k}"));
            words.push(v.clone());
        }
        let scratch = self.tmp_dir().join(call.step).join(call.name);
        let temp = scratch.join("temp");
        let env = self.proof_env(harness.proof, &temp, None)?;
        let path = env.iter().find(|(k, _)| same_var(k, "PATH")).map(|(_, v)| v.as_str());
        let script_arg = slash(&script);
        let (program, mut args) = match runner {
            Runner::Exe => (script, Vec::new()),
            Runner::Python => (interpreter(PYTHON, path)?, vec!["-I".to_string(), script_arg]),
            Runner::PowerShell => (
                interpreter(POWERSHELL, path)?,
                ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]
                    .into_iter()
                    .map(str::to_string)
                    .chain([script_arg])
                    .collect(),
            ),
            Runner::Shell => (shell(path)?, vec![script_arg]),
            _ => {
                return Err(denied(format!(
                    "the proof runner does not start the operator {}",
                    one_line(call.operator, 120)
                )));
            }
        };
        args.extend(words);
        self.ensure_dirs()?;
        fresh_dir(&self.proof_dir(), &[TMP_DIR, call.step, call.name])?;
        fs::create_dir(&temp).map_err(|e| io_error(&temp, &e))?;
        let opts = RunOpts {
            cwd: Some(prepared.dir.clone()),
            timeout: Some(call.timeout),
            env: EnvPolicy::Clear {
                keep: Vec::new(),
                set: env,
            },
            stdin: None,
        };
        let o = proc::run_tree_noting(&program, &args, &opts, &scratch.join("output.log"), started)?;
        Ok(match o {
            o if o.timed_out => OperatorEnd::TimedOut,
            o if o.code != Some(0) => OperatorEnd::Crashed(match o.code {
                Some(c) => format!("exit {c}"),
                None => "killed".into(),
            }),
            _ if is_file(call.output) => OperatorEnd::Made,
            _ => OperatorEnd::Missing("it exited 0 and wrote no file at --out".into()),
        })
    }

    /// Refuses a tree that is not one of these proof trees, or that was prepared from another integration head than
    /// the harness's.
    fn our_tree(&self, prepared: &Prepared, harness: &Harness<'_>) -> Result<(), CasterError> {
        let ours = [ProofTree::Display, ProofTree::Headless]
            .into_iter()
            .any(|t| same_path(&prepared.dir, &self.tree_dir(t)));
        if !ours || !real_dir(&prepared.dir) {
            return Err(denied(format!(
                "{} is not one of this project's proof trees",
                slash(&prepared.dir)
            )));
        }
        if prepared.integration != harness.integration || prepared.allowed.as_deref() != harness.allowed {
            return Err(usage(format!(
                "the proof tree {} was prepared from {}{}, not from {}{}",
                slash(&prepared.dir),
                prepared.integration,
                prepared
                    .allowed
                    .as_deref()
                    .map(|a| format!(" with {a}'s instruments"))
                    .unwrap_or_default(),
                harness.integration,
                harness
                    .allowed
                    .map(|a| format!(" with {a}'s instruments"))
                    .unwrap_or_default()
            )));
        }
        Ok(())
    }

    /// The item `name` of `harness`, which `prepared` (one of these trees, prepared from the harness's integration
    /// head) was prepared for.
    fn prepared_item<'h>(
        &self,
        prepared: &Prepared,
        harness: &Harness<'h>,
        name: &str,
    ) -> Result<&'h ExamItem, CasterError> {
        self.our_tree(prepared, harness)?;
        if !prepared.items.iter().any(|n| n == name) {
            return Err(usage(format!(
                "the proof tree {} was not prepared for item {}",
                slash(&prepared.dir),
                one_line(name, 80)
            )));
        }
        harness
            .items
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, item)| *item)
            .ok_or_else(|| usage(format!("item {} is not in the harness", one_line(name, 80))))
    }

    /// An instrument's environment: the engine's `PATH` and `SystemRoot`, then each `[proof] env` entry (which may
    /// replace them), `PATH` then kept to its absolute entries, then `TEMP`, `TMP` and `TMPDIR` naming `temp` and
    /// [`OUT_VAR`] naming `out`, which nothing replaces. A name is set once (on Windows whatever its case). `CONFIG_INVALID` for an entry that is not
    /// `KEY=VALUE` (a name with no `=`, space or control character, a value with no NUL).
    fn proof_env(
        &self,
        proof: &ProofSection,
        temp: &Path,
        out: Option<&Path>,
    ) -> Result<Vec<(String, String)>, CasterError> {
        let mut env: Vec<(String, String)> = Vec::new();
        let set = |env: &mut Vec<(String, String)>, k: &str, v: String| {
            env.retain(|(n, _)| !same_var(n, k));
            env.push((k.to_string(), v));
        };
        if let Some(p) = &self.path {
            set(&mut env, "PATH", p.clone());
        }
        if let Some(r) = &self.system_root {
            set(&mut env, "SystemRoot", r.clone());
        }
        for (n, entry) in proof.env.iter().enumerate() {
            let ok = entry.split_once('=').filter(|(k, v)| {
                !k.is_empty() && !k.chars().any(|c| c.is_whitespace() || c.is_control()) && !v.contains('\0')
            });
            let Some((k, v)) = ok else {
                return Err(CasterError::new(
                    ErrorCode::ConfigInvalid,
                    format!("[proof] env entry {} is not KEY=VALUE", n + 1),
                ));
            };
            set(&mut env, k, v.to_string());
        }
        // A relative `PATH` entry would name a directory of the tree, where the instrument runs: dropped.
        if let Some(i) = env.iter().position(|(k, _)| same_var(k, "PATH")) {
            let absolute: Vec<PathBuf> = std::env::split_paths(&env[i].1).filter(|d| d.is_absolute()).collect();
            env[i].1 = std::env::join_paths(absolute)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        let t = temp.to_string_lossy().into_owned();
        for k in ["TEMP", "TMP", "TMPDIR"] {
            set(&mut env, k, t.clone());
        }
        if let Some(out) = out {
            set(&mut env, OUT_VAR, slash(out));
        }
        Ok(env)
    }
}

/// The interpreters the runner looks for on the proof `PATH`, in order.
const PYTHON: &[&str] = if cfg!(windows) {
    &["python"]
} else {
    &["python3", "python"]
};
const POWERSHELL: &[&str] = if cfg!(windows) { &["powershell"] } else { &["pwsh"] };

/// The first of `names` on `path`, or `NOT_FOUND`.
fn interpreter(names: &[&str], path: Option<&str>) -> Result<PathBuf, CasterError> {
    find_on(names, path).ok_or_else(|| {
        CasterError::new(
            ErrorCode::NotFound,
            format!("{} is not on the proof PATH", names.join(" or ")),
        )
    })
}

/// `sh` on the proof `PATH`, else Git for Windows' own `sh.exe`, else `/bin/sh`; or `NOT_FOUND`.
fn shell(path: Option<&str>) -> Result<PathBuf, CasterError> {
    if let Some(sh) = find_on(&["sh"], path) {
        return Ok(sh);
    }
    let fallback = if cfg!(windows) {
        crate::site::git_bundled_sh().map(PathBuf::from)
    } else {
        Some(PathBuf::from("/bin/sh")).filter(|p| p.is_file())
    };
    fallback.ok_or_else(|| CasterError::new(ErrorCode::NotFound, "sh is not on the proof PATH"))
}

/// The first of `names` (on Windows `<name>.exe`, unless it ends so) in an absolute directory of `path`. A relative
/// entry (`.`) is skipped: it would name a directory of the tree, which lane code wrote.
fn find_on(names: &[&str], path: Option<&str>) -> Option<PathBuf> {
    let path = path?;
    for name in names {
        let file = if cfg!(windows) && !name.to_ascii_lowercase().ends_with(".exe") {
            format!("{name}.exe")
        } else {
            (*name).to_string()
        };
        for dir in std::env::split_paths(path) {
            if !dir.is_absolute() {
                continue;
            }
            let at = dir.join(&file);
            if fs::symlink_metadata(&at).is_ok_and(|m| !m.is_dir()) {
                return Some(at);
            }
        }
    }
    None
}

/// Whether two variable names name one variable: on Windows whatever their case.
fn same_var(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Refuses a value for a placeholder the item's `args` does not hold, one that fails `arg_value_ok` (no leading
/// `-`) and a scene outside the item's `scenes`: `exam::value_problem`, the one check BR011 makes of a brief's
/// `proof:` line too.
fn checked_values(name: &str, item: &ExamItem, values: &BTreeMap<String, String>) -> Result<(), CasterError> {
    for (k, v) in values {
        if let Some(why) = exam::value_problem(item, k, v) {
            return Err(usage(format!("item {name}: {why}")));
        }
    }
    Ok(())
}

/// One word of `args` with each placeholder replaced by `value`'s answer (the word's syntax is checked first).
fn fill(word: &str, value: &mut dyn FnMut(Placeholder) -> Result<String, CasterError>) -> Result<String, CasterError> {
    let bad = || usage(format!("args word {:?} does not parse", one_line(word, 80)));
    let mut out = String::new();
    let mut rest = word;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let close = rest[open..].find('}').map(|c| open + c).ok_or_else(bad)?;
        let found = exam::placeholders(&rest[open..=close]).map_err(|_| bad())?;
        let [p] = found.as_slice() else {
            return Err(bad());
        };
        out.push_str(&value(*p)?);
        rest = &rest[close + 1..];
    }
    if rest.contains('}') {
        return Err(bad());
    }
    out.push_str(rest);
    Ok(out)
}

/// The tree's file at `rel`, a plain repository path under a trusted path, reached through no link. `POLICY_DENIED`
/// otherwise, `NOT_FOUND` when the tree lacks it.
fn trusted_file(dir: &Path, trusted: &Trusted, rel: &str) -> Result<PathBuf, CasterError> {
    let rel = rel.trim();
    plain_path(rel).map_err(|why| denied(format!("{why}: an instrument is handed plain repository paths only")))?;
    if !trusted.scope.holds(rel) {
        return Err(denied(format!(
            "{rel} is under no trusted path: the lane's copy would be measured"
        )));
    }
    let parts: Vec<&str> = rel.split('/').collect();
    let mut at = dir.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        at.push(part);
        let last = i + 1 == parts.len();
        match fs::symlink_metadata(&at) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!("{rel} is not in the proof tree {}", slash(dir)),
                ));
            }
            Err(e) => return Err(io_error(&at, &e)),
            Ok(m) if is_link(&m) => {
                return Err(denied(format!(
                    "{rel} in the proof tree {} is reached through a link",
                    slash(dir)
                )));
            }
            Ok(m) if (last && !m.is_file()) || (!last && !m.is_dir()) => {
                return Err(denied(format!("{rel} in the proof tree {} is not a file", slash(dir))));
            }
            Ok(_) => {}
        }
    }
    Ok(at)
}

/// `USAGE` unless `s` is one plain path part: `[A-Za-z0-9][A-Za-z0-9._-]*`, at most 128 characters, no Windows
/// device and no trailing dot. A step ID and an item name are.
fn scratch_part(s: &str) -> Result<(), CasterError> {
    let ok = s.len() <= 128
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && plain_path(s).is_ok();
    if ok {
        Ok(())
    } else {
        Err(usage(format!(
            "{:?} is not a step or item name the proof scratch takes",
            one_line(s, 80)
        )))
    }
}

/// `<root>/<parts...>`, each directory but the last made when missing and required to be real, and the last
/// removed (a link itself, never what it names) and made again empty. `POLICY_DENIED` for a link on the way.
fn fresh_dir(root: &Path, parts: &[&str]) -> Result<PathBuf, CasterError> {
    let mut at = root.to_path_buf();
    if !real_dir(&at) {
        fs::create_dir_all(&at).map_err(|e| io_error(&at, &e))?;
    }
    if !real_dir(&at) {
        return Err(denied(format!("{} is not a real directory", slash(&at))));
    }
    let Some((leaf, dirs)) = parts.split_last() else {
        return Ok(at);
    };
    for d in dirs {
        at.push(d);
        match fs::symlink_metadata(&at) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&at).map_err(|e| io_error(&at, &e))?;
            }
            Err(e) => return Err(io_error(&at, &e)),
            Ok(_) => {}
        }
        if !real_dir(&at) {
            return Err(denied(format!("{} is not a real directory", slash(&at))));
        }
    }
    at.push(leaf);
    match fs::symlink_metadata(&at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_error(&at, &e)),
        Ok(m) if is_link(&m) => {
            fs::remove_dir(&at)
                .or_else(|_| fs::remove_file(&at))
                .map_err(|e| io_error(&at, &e))?;
        }
        Ok(m) if m.is_dir() => fs::remove_dir_all(&at).map_err(|e| io_error(&at, &e))?,
        Ok(_) => remove_file_forced(&at)?,
    }
    fs::create_dir(&at).map_err(|e| io_error(&at, &e))?;
    Ok(at)
}

/// The value of `<out>/result.json`: a JSON object whose `value` is a finite number, in a file (no link) of at most
/// [`RESULT_MAX`] bytes in a real `out` directory; [`ItemEnd::Missing`] otherwise. Every other field is ignored.
fn read_result(out: &Path) -> ItemEnd {
    let missing = |why: &str| ItemEnd::Missing(why.to_string());
    if !real_dir(out) {
        return missing("its out directory is gone or a link");
    }
    let file = out.join(RESULT_FILE);
    match fs::symlink_metadata(&file) {
        Err(_) => return missing("it wrote no result.json"),
        Ok(m) if is_link(&m) || !m.is_file() => return missing("its result.json is not a file"),
        Ok(m) if m.len() > RESULT_MAX => return missing("its result.json is larger than 64 KiB"),
        Ok(_) => {}
    }
    // Read no more than the cap: a process the item left running may still be writing.
    let mut bytes = Vec::new();
    let read = fs::File::open(&file).and_then(|f| f.take(RESULT_MAX + 1).read_to_end(&mut bytes));
    if read.is_err() {
        return missing("its result.json cannot be read");
    }
    if bytes.len() as u64 > RESULT_MAX {
        return missing("its result.json is larger than 64 KiB");
    }
    let value = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|v| v.get("value").and_then(serde_json::Value::as_f64))
        .filter(|v| v.is_finite());
    match value {
        Some(v) => ItemEnd::Value(v),
        None => missing("its result.json has no finite number `value`"),
    }
}

/// A fingerprint command's output from its log: at most [`FINGERPRINT_READ`] bytes read, secrets redacted, each line
/// without control characters or trailing spaces, blank lines dropped, at most [`FINGERPRINT_MAX_CHARS`]
/// characters.
fn fingerprint_text(log: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(f) = fs::File::open(log) {
        let _ = f.take(FINGERPRINT_READ).read_to_end(&mut bytes);
    }
    let text = redact(&String::from_utf8_lossy(&bytes));
    let lines: Vec<String> = text
        .lines()
        .map(|l| {
            l.chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n").chars().take(FINGERPRINT_MAX_CHARS).collect()
}

fn usage(msg: String) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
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

/// Refuses a run whose items need a file the overlay does not restore (`restore`: the integration head's trusted
/// files, an allowed change's instruments from the subject): the instrument, each `uses` entry that names one file
/// (no glob character), each input. One under no trusted path would be the lane's copy (`POLICY_DENIED`); one the
/// overlay lacks fails the run closed (`NOT_FOUND`). The files a `uses` glob matches are held to the instrument paths
/// by the exam's lint (EX006).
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
                    format!(
                        "item {name} needs {p}, which the integration head {sha8}{} does not have: nothing runs",
                        if h.allowed.is_some() {
                            " (with the allowed instruments)"
                        } else {
                            ""
                        }
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// The `[proof] instrument_paths` globs of `h` as one scope (`CONFIG_INVALID` for one that does not compile): the paths
/// an allowed change's instruments are restored from the subject at.
fn instrument_scope(h: &Harness<'_>) -> Result<PathScope, CasterError> {
    let globs: Vec<String> = h
        .proof
        .instrument_paths
        .iter()
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty())
        .collect();
    PathScope::new(&globs).map_err(|g| {
        CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("[proof] instrument_paths: {g:?} is not a valid glob"),
        )
    })
}

/// The entries of `rev`'s tree under `scope`, by path. `POLICY_DENIED` for a symbolic link or a gitlink there.
fn scoped_files(git: &Git, rev: &str, scope: &PathScope) -> Result<BTreeMap<String, TreeFile>, CasterError> {
    let mut out = BTreeMap::new();
    for f in git.tree_files(rev)? {
        if !scope.holds(&f.path) {
            continue;
        }
        if !f.mode.starts_with("100") {
            return Err(denied(format!(
                "{} at {} is not a regular file under the instrument paths: a proof tree restores files only",
                f.path,
                rev.get(..8).unwrap_or(rev)
            )));
        }
        out.insert(f.path.clone(), f);
    }
    Ok(out)
}

/// The instrument files the subject carries for an allowed change (module docs): every entry under `scope` at
/// `subject`, each path's entry there (mode and blob, or none) equal to the integration head's or the allowed
/// commit's. `POLICY_DENIED` for one equal to neither (a merge of both sides the owner never saw), a link or gitlink
/// under the instrument paths of any of the three, or two subject paths a case-insensitive file system reads as one.
fn allowed_instruments(
    git: &Git,
    scope: &PathScope,
    integration: &str,
    allowed: &str,
    subject: &str,
) -> Result<Vec<TreeFile>, CasterError> {
    let at_subject = scoped_files(git, subject, scope)?;
    let at_head = scoped_files(git, integration, scope)?;
    let at_allowed = scoped_files(git, allowed, scope)?;
    let entry = |m: &BTreeMap<String, TreeFile>, p: &str| m.get(p).map(|f| (f.mode.clone(), f.oid.clone()));
    let mut every: BTreeSet<&String> = at_subject.keys().collect();
    every.extend(at_head.keys());
    every.extend(at_allowed.keys());
    for p in every {
        let mine = entry(&at_subject, p);
        if mine != entry(&at_head, p) && mine != entry(&at_allowed, p) {
            return Err(denied(format!(
                "the instrument {p} of the would-be merge commit is neither the integration head's nor the allowed \
                 commit's {}: a merge of both that the owner did not allow; nothing runs",
                allowed.get(..8).unwrap_or(allowed)
            )));
        }
    }
    let mut seen: BTreeMap<String, &String> = BTreeMap::new();
    for p in at_subject.keys() {
        if let Some(other) = seen.insert(lower_reading(p), p) {
            return Err(denied(format!(
                "the instruments {other} and {p} of the would-be merge commit are one file to a case-insensitive file \
                 system: nothing runs"
            )));
        }
    }
    Ok(at_subject.into_values().collect())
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
            allowed: None,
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
