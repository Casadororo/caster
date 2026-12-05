//! Git access. Every call runs with `--no-optional-locks`, `-c core.quotePath=false`, `LC_ALL=C` and
//! `GIT_TERMINAL_PROMPT=0`.
//!
//! Errors are `GIT_FAILED` unless a more precise code applies (`MERGE_CONFLICT`, `NOT_FAST_FORWARD`). Their
//! messages carry one line of git's own output with any URL credentials removed. Revisions, ranges, remotes and
//! patterns that git would read as options are refused before any call.
//!
//! Needs git 2.40 or later (`merge-tree --write-tree --merge-base`, `worktree list -z`).
//!
//! **Pinned handles.** A handle from [`Git::open_pinned`] runs every call, its own probe included, with the
//! options of [`PINNED`] and `-c core.hooksPath=<an empty directory>`, placed after any `-c` the call itself
//! passes so that nothing overrides them, and refuses a call (`POLICY_DENIED`) unless that directory is still an
//! empty real directory. It is for trees whose content a lane wrote (the proof trees): a relative hooks path such
//! as `.caster/hooks` would otherwise run the hooks the checked-out commit carries.

use crate::proc::{self, Output};
use crate::text::{one_line, parse_time};
use caster_contracts::state::Integration;
use caster_contracts::{CasterError, ErrorCode};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

/// A repository or worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Git {
    /// The top level of the work tree, or the git dir of a bare repository.
    dir: PathBuf,
    env: GitEnv,
    timeout: Option<Duration>,
    /// The empty hooks directory of a pinned handle ([`Git::open_pinned`]).
    pinned: Option<PathBuf>,
    /// `<key>=<value>` options every call passes first ([`Git::with_config`]).
    config: Vec<String>,
}

/// The options every call of a pinned handle passes besides its hooks path: no fsmonitor program, no submodule
/// recursion, and the checks that refuse paths which alias `.git` on NTFS or HFS+.
pub const PINNED: [&str; 4] = [
    "core.fsmonitor=false",
    "submodule.recurse=false",
    "core.protectNTFS=true",
    "core.protectHFS=true",
];

/// The author and committer of a commit made with [`Git::commit_tree`]: a name, an email, and a date in git's
/// internal format with a leading `@` (`@<seconds> <+hhmm>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ident<'a> {
    pub name: &'a str,
    pub email: &'a str,
    pub date: &'a str,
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

/// One entry of a commit's tree, as [`Git::tree_files`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeFile {
    /// The octal mode: `100644` or `100755` for a file, `120000` for a symbolic link, `160000` for a gitlink.
    pub mode: String,
    /// The object name.
    pub oid: String,
    /// The blob's size in bytes where the listing gives it ([`Git::children`]); `None` for a tree or a gitlink.
    pub size: Option<u64>,
    /// The path from the top of the tree, `/`-separated.
    pub path: String,
}

/// One path's entry in the index, as [`Git::index_entry`] reads it, so [`Git::restore_index_entry`] can put it
/// back after a refused commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    /// The octal mode, for example `100644`.
    pub mode: String,
    /// The blob's object name.
    pub oid: String,
}

/// The modification times of the watched files: equal stamps mean nothing git-visible changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Stamp(pub Vec<Option<SystemTime>>);

/// Extra environment for every git call of a [`Git`] handle (and of a transaction's git config steps): variables
/// removed, then variables set. Production code uses the default (nothing extra); tests pass the hermetic
/// environment of `caster_op::fakes::git_test_env` (architecture §17):
///
/// ```no_run
/// # use caster_io::gitx::{Git, GitEnv};
/// # fn main() -> Result<(), caster_contracts::CasterError> {
/// # let scratch = std::path::Path::new("scratch");
/// # let repo = scratch.join("repo");
/// let hermetic = caster_op::fakes::git_test_env(scratch);
/// let env = GitEnv::new(hermetic.vars().iter().cloned(), hermetic.removed().iter().copied());
/// let git = Git::open_with(&repo, env)?;
/// # let _ = git;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitEnv {
    set: Vec<(OsString, OsString)>,
    remove: Vec<OsString>,
}

impl GitEnv {
    pub fn new<K, V, R>(set: impl IntoIterator<Item = (K, V)>, remove: impl IntoIterator<Item = R>) -> Self
    where
        K: Into<OsString>,
        V: Into<OsString>,
        R: Into<OsString>,
    {
        Self {
            set: set.into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
            remove: remove.into_iter().map(Into::into).collect(),
        }
    }

    /// Applies the environment to a command: removals first, then the variables set.
    pub fn apply(&self, cmd: &mut Command) {
        for k in &self.remove {
            cmd.env_remove(k);
        }
        for (k, v) in &self.set {
            cmd.env(k, v);
        }
    }
}

/// A `git` command with the fixed options and environment of every call (module docs), run in `dir`.
pub(crate) fn git_command(dir: &Path, env: &GitEnv, args: &[&OsStr]) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .arg("--no-optional-locks")
        .args(["-c", "core.quotePath=false"])
        .args(args)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0");
    env.apply(&mut cmd);
    // Replace refs never stand in for an object (`git replace` would make one commit read as another).
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1");
    cmd
}

/// Runs git in `dir`; spawn failures become `GIT_FAILED`.
pub(crate) fn git_exec(
    dir: &Path,
    env: &GitEnv,
    args: &[&OsStr],
    stdin: Option<&[u8]>,
    timeout: Option<Duration>,
) -> Result<Output, CasterError> {
    proc::execute(git_command(dir, env, args), "git", stdin, timeout)
        .map_err(|e| CasterError::new(ErrorCode::GitFailed, e.message))
}

/// The error for a failed git call: the subcommand and one line of its output.
pub(crate) fn git_error(code: ErrorCode, args: &[&OsStr], out: &Output) -> CasterError {
    let sub = args
        .iter()
        .map(|a| a.to_string_lossy())
        .find(|a| !a.starts_with('-') && !a.contains('='))
        .unwrap_or_default();
    let what = if out.timed_out {
        "timed out".to_string()
    } else {
        summarize(&out.stderr)
    };
    CasterError::new(code, format!("git {sub} failed: {what}"))
}

/// The line of git's stderr that says what went wrong, flattened, shortened and without URL credentials.
pub(crate) fn summarize(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let pick = lines
        .iter()
        .rev()
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
        .or(lines.last())
        .copied()
        .unwrap_or("no output");
    one_line(&scrub_urls(pick), 240)
}

/// Removes the user-info part (`user:token@`) of every URL in a text.
pub fn scrub_urls(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)\b([a-z][a-z0-9+.\-]*://)[^/@\s'\x22]*@").expect("valid regex"));
    re.replace_all(text, "$1").into_owned()
}

/// Refuses a revision, range, remote or pattern that git would read as an option.
fn arg_ok(what: &str, value: &str) -> Result<(), CasterError> {
    if value.is_empty() || value.starts_with('-') || value.contains(['\n', '\r', '\0']) {
        return Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("invalid {what}: {}", one_line(value, 80)),
        ));
    }
    Ok(())
}

/// Refuses a pinned call whose hooks directory is not an empty real directory: a hook that appeared there (or a
/// link put in its place) would run.
fn hooks_dir_empty(dir: &Path) -> Result<(), CasterError> {
    let refuse = |why: &str| {
        Err(CasterError::new(
            ErrorCode::PolicyDenied,
            format!("the empty hooks dir {} {why}: no git call runs with it", dir.display()),
        ))
    };
    if !crate::fsx::real_dir(dir) {
        return refuse("is not a real directory");
    }
    match std::fs::read_dir(dir).map(|mut entries| entries.next().is_none()) {
        Ok(true) => Ok(()),
        Ok(false) => refuse("is not empty"),
        Err(_) => refuse("cannot be read"),
    }
}

impl Git {
    /// Opens the repository or worktree containing `dir`.
    pub fn open(dir: &Path) -> Result<Self, CasterError> {
        Self::open_with(dir, GitEnv::default())
    }

    /// [`Git::open`] with an extra environment for every call.
    pub fn open_with(dir: &Path, env: GitEnv) -> Result<Self, CasterError> {
        Self::open_inner(dir, env, None)
    }

    /// [`Git::open_with`] for a pinned handle (module docs): every call runs with `hooks` as its hooks path and
    /// the options of [`PINNED`], and is refused unless `hooks` is an empty real directory.
    pub fn open_pinned(dir: &Path, env: GitEnv, hooks: &Path) -> Result<Self, CasterError> {
        Self::open_inner(dir, env, Some(hooks.to_path_buf()))
    }

    fn open_inner(dir: &Path, env: GitEnv, pinned: Option<PathBuf>) -> Result<Self, CasterError> {
        if !dir.is_dir() {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("not a git repository: {}", dir.display()),
            ));
        }
        let probe = Self {
            dir: dir.to_path_buf(),
            env,
            timeout: None,
            pinned,
            config: Vec::new(),
        };
        let top = probe.exec(&["rev-parse", "--show-toplevel"], None)?;
        let root = if top.success() {
            top.stdout.trim().to_string()
        } else {
            let bare = probe.exec(&["rev-parse", "--is-bare-repository"], None)?;
            if !(bare.success() && bare.stdout.trim() == "true") {
                return Err(CasterError::new(
                    ErrorCode::GitFailed,
                    format!("not a git repository: {}", dir.display()),
                ));
            }
            probe.text(&["rev-parse", "--absolute-git-dir"])?.trim().to_string()
        };
        Ok(Self {
            dir: PathBuf::from(root),
            ..probe
        })
    }

    /// Bounds every later call of this handle (push and fetch included) by a timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// The environment this handle adds to every call.
    pub fn env(&self) -> &GitEnv {
        &self.env
    }

    /// This handle with `-c <key>=<value>` for every later call, passed before the call's own `-c` options and,
    /// on a pinned handle, before the pins, so neither these nor the call's options override a pin. An option that
    /// is not `<key>=<value>` with a key git would not read as an option is `GIT_FAILED`.
    pub fn with_config(mut self, options: &[String]) -> Result<Self, CasterError> {
        for o in options {
            let key = o.split_once('=').map(|(k, _)| k).unwrap_or("");
            if key.is_empty() || key.starts_with('-') || o.contains(['\n', '\r', '\0']) {
                return Err(CasterError::new(
                    ErrorCode::GitFailed,
                    format!("invalid config option: {}", one_line(o, 80)),
                ));
            }
        }
        self.config.extend(options.iter().cloned());
        Ok(self)
    }

    /// The same repository's handle for another worktree (or any directory inside it), pinned as this one is,
    /// without the options of [`Git::with_config`].
    pub fn at(&self, dir: &Path) -> Result<Self, CasterError> {
        let mut g = Self::open_inner(dir, self.env.clone(), self.pinned.clone())?;
        g.timeout = self.timeout;
        Ok(g)
    }

    /// Whether this handle is pinned ([`Git::open_pinned`]).
    pub fn is_pinned(&self) -> bool {
        self.pinned.is_some()
    }

    fn exec(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<Output, CasterError> {
        self.exec_env(args, stdin, &[])
    }

    /// [`Git::exec`] with extra variables set after the handle's own. The handle's [`Git::with_config`] options
    /// come first; a pinned handle checks its hooks directory and puts its options after the call's own leading
    /// `-c` options.
    fn exec_env(&self, args: &[&str], stdin: Option<&[u8]>, extra: &[(&str, &str)]) -> Result<Output, CasterError> {
        let extended;
        let env = if extra.is_empty() {
            &self.env
        } else {
            let mut e = self.env.clone();
            e.set.extend(extra.iter().map(|(k, v)| ((*k).into(), (*v).into())));
            extended = e;
            &extended
        };
        let mut all: Vec<&OsStr> = Vec::new();
        for o in &self.config {
            all.extend([OsStr::new("-c"), OsStr::new(o.as_str())]);
        }
        let Some(hooks) = &self.pinned else {
            all.extend(args.iter().map(OsStr::new));
            return git_exec(&self.dir, env, &all, stdin, self.timeout);
        };
        hooks_dir_empty(hooks)?;
        let hooks_pin = format!("core.hooksPath={}", hooks.to_string_lossy().replace('\\', "/"));
        let lead = args.chunks(2).take_while(|c| c.len() == 2 && c[0] == "-c").count() * 2;
        all.extend(args[..lead].iter().map(OsStr::new));
        all.extend([OsStr::new("-c"), OsStr::new(hooks_pin.as_str())]);
        for pin in PINNED {
            all.extend([OsStr::new("-c"), OsStr::new(pin)]);
        }
        all.extend(args[lead..].iter().map(OsStr::new));
        git_exec(&self.dir, env, &all, stdin, self.timeout)
    }

    /// Stdout of a call that must succeed.
    fn text(&self, args: &[&str]) -> Result<String, CasterError> {
        let out = self.exec(args, None)?;
        if out.success() {
            Ok(out.stdout)
        } else {
            Err(fail(args, &out))
        }
    }

    /// A file at a revision; `None` when the path does not exist there (trusted reads, §4.3).
    ///
    /// The blob is read with `git cat-file blob`, so no textconv, filter or line-ending conversion applies.
    pub fn show_file(&self, rev: &str, path: &str) -> Result<Option<String>, CasterError> {
        arg_ok("revision", rev)?;
        let path = path.replace('\\', "/");
        let path = path.trim_start_matches("./");
        let spec = format!("{rev}:{path}");
        let out = self.exec(&["cat-file", "blob", &spec], None)?;
        if out.success() {
            return Ok(Some(out.stdout));
        }
        if self.resolves(&format!("{rev}^{{tree}}"))? {
            Ok(None)
        } else {
            Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("unknown revision {}", one_line(rev, 80)),
            ))
        }
    }

    /// [`Git::show_file`] as bytes, for a binary file (an image): `git cat-file blob`, no filter, no conversion. A
    /// Git LFS file reads as its pointer.
    pub fn show_bytes(&self, rev: &str, path: &str) -> Result<Option<Vec<u8>>, CasterError> {
        arg_ok("revision", rev)?;
        let path = path.replace('\\', "/");
        let spec = format!("{rev}:{}", path.trim_start_matches("./"));
        let args = [OsStr::new("cat-file"), OsStr::new("blob"), OsStr::new(spec.as_str())];
        let (out, bytes) = proc::execute_bytes(git_command(&self.dir, &self.env, &args), "git", None, self.timeout)
            .map_err(|e| CasterError::new(ErrorCode::GitFailed, e.message))?;
        if out.success() {
            return Ok(Some(bytes));
        }
        if self.resolves(&format!("{rev}^{{tree}}"))? {
            Ok(None)
        } else {
            Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("unknown revision {}", one_line(rev, 80)),
            ))
        }
    }

    /// Whether a revision expression names an object.
    fn resolves(&self, spec: &str) -> Result<bool, CasterError> {
        Ok(self.exec(&["rev-parse", "--verify", "--quiet", spec], None)?.success())
    }

    /// The full SHA of a revision.
    pub fn rev_parse(&self, rev: &str) -> Result<String, CasterError> {
        arg_ok("revision", rev)?;
        Ok(self
            .text(&["rev-parse", "--verify", &format!("{rev}^{{commit}}")])?
            .trim()
            .to_string())
    }

    /// The full SHA of the tree of a revision (`<rev>^{tree}`).
    pub fn tree(&self, rev: &str) -> Result<String, CasterError> {
        arg_ok("revision", rev)?;
        Ok(self
            .text(&["rev-parse", "--verify", &format!("{rev}^{{tree}}")])?
            .trim()
            .to_string())
    }

    /// The paths a range changes (the protected-path check): the diff between the range's endpoints, `A..B` for
    /// the two commits and `A...B` from their merge base. Renames count as the old and the new path.
    pub fn changed_paths(&self, range: &str) -> Result<Vec<String>, CasterError> {
        arg_ok("range", range)?;
        let out = self.text(&[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            range,
            "--",
        ])?;
        Ok(out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
    }

    /// Every path a slice's work touches: the diff from the merge base of `integration` and `lane` to `lane`
    /// ([`Git::changed_paths`] of `integration...lane`), a rename as both its old and its new path. The one reading
    /// of a slice's diff: the merge's protection and charter checks and the proof step's item selection
    /// (`caster_core::proof::select`) both take it, so the two never see different paths.
    pub fn slice_paths(&self, integration: &str, lane: &str) -> Result<Vec<String>, CasterError> {
        self.changed_paths(&format!("{integration}...{lane}"))
    }

    /// The staged paths: `git diff --cached --name-only -z --no-renames`.
    pub fn staged_paths(&self) -> Result<Vec<String>, CasterError> {
        let out = self.text(&[
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--",
        ])?;
        Ok(out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
    }

    /// `git add -- <paths>` (paths relative to the top level, `/`-separated).
    pub fn add(&self, paths: &[&str]) -> Result<(), CasterError> {
        let mut args = vec!["add", "--"];
        args.extend_from_slice(paths);
        self.text(&args).map(|_| ())
    }

    /// The index entry of one path (`git ls-files -s`), or `None` when the path is not in the index. A path with
    /// unmerged stages fails with `GIT_FAILED`.
    pub fn index_entry(&self, path: &str) -> Result<Option<IndexEntry>, CasterError> {
        arg_ok("path", path)?;
        let out = self.text(&["ls-files", "-s", "-z", "--", path])?;
        let mut entries = out.split('\0').filter(|l| !l.is_empty());
        let Some(line) = entries.next() else {
            return Ok(None);
        };
        let (meta, name) = line.split_once('\t').unwrap_or((line, ""));
        let mut meta = meta.split(' ');
        let (mode, oid, stage) = (meta.next(), meta.next(), meta.next());
        match (mode, oid, stage) {
            (Some(mode), Some(oid), Some("0")) if name == path && entries.next().is_none() => Ok(Some(IndexEntry {
                mode: mode.to_string(),
                oid: oid.to_string(),
            })),
            _ => Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("{} is unmerged or not a single index entry", one_line(path, 80)),
            )),
        }
    }

    /// Puts back what [`Git::index_entry`] read: the same mode and blob, or no entry at all. The work tree is
    /// not touched.
    pub fn restore_index_entry(&self, path: &str, entry: Option<&IndexEntry>) -> Result<(), CasterError> {
        arg_ok("path", path)?;
        match entry {
            Some(e) => {
                let info = format!("{},{},{path}", e.mode, e.oid);
                self.text(&["update-index", "--add", "--cacheinfo", &info])
            }
            None => self.text(&["update-index", "--force-remove", "--", path]),
        }
        .map(|_| ())
    }

    /// A non-cone sparse checkout of exactly these patterns (§12.2).
    pub fn sparse_checkout(&self, patterns: &[String]) -> Result<(), CasterError> {
        if let Some(bad) = patterns.iter().find(|p| p.contains(['\n', '\r', '\0'])) {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("invalid sparse pattern: {}", one_line(bad, 80)),
            ));
        }
        let mut input = patterns.join("\n");
        input.push('\n');
        let args = ["sparse-checkout", "set", "--no-cone", "--stdin"];
        let out = self.exec(&args, Some(input.as_bytes()))?;
        if out.success() { Ok(()) } else { Err(fail(&args, &out)) }
    }

    /// The top level of the work tree (the git dir for a bare repository).
    pub fn toplevel(&self) -> &Path {
        &self.dir
    }

    /// The directory the refs, objects and shared config live in (the git dir of the main worktree).
    pub fn common_dir(&self) -> Result<PathBuf, CasterError> {
        let out = self.text(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        Ok(PathBuf::from(out.trim()))
    }

    /// This worktree's own git dir (its `HEAD` and index).
    pub fn git_dir(&self) -> Result<PathBuf, CasterError> {
        let out = self.text(&["rev-parse", "--absolute-git-dir"])?;
        Ok(PathBuf::from(out.trim()))
    }

    /// The full SHA of `HEAD`; `GIT_FAILED` before the first commit.
    pub fn head(&self) -> Result<String, CasterError> {
        Ok(self
            .text(&["rev-parse", "--verify", "HEAD^{commit}"])?
            .trim()
            .to_string())
    }

    /// The branch `HEAD` points to, without `refs/heads/`; `None` when detached.
    pub fn current_branch(&self) -> Result<Option<String>, CasterError> {
        let out = self.exec(&["symbolic-ref", "--quiet", "--short", "HEAD"], None)?;
        Ok(match out.code {
            Some(0) => Some(out.stdout.trim().to_string()),
            Some(1) => None,
            _ => return Err(fail(&["symbolic-ref"], &out)),
        })
    }

    /// The integration branch against its remote, over the last `days`.
    ///
    /// `head` is the abbreviated SHA of the branch tip; `ahead` and `behind` count against
    /// `refs/remotes/<remote>/<branch>` and are 0 when that ref does not exist; `dirty` counts the changed and
    /// untracked paths of the worktree that has the branch checked out (0 when none has). `_days` is the
    /// legacy recent-commit window: the contract carries no commit list, so nothing depends on it.
    ///
    /// The branch `HEAD` names before its first commit (a repository just adopted) has an empty `head` and counts
    /// nothing against the remote; a branch that is neither there nor `HEAD`'s stays an error.
    pub fn integration(&self, branch: &str, remote: &str, _days: i64) -> Result<Integration, CasterError> {
        arg_ok("branch", branch)?;
        arg_ok("remote", remote)?;
        let local = format!("refs/heads/{branch}");
        if !self.resolves(&format!("{local}^{{commit}}"))?
            && self
                .text(&["symbolic-ref", "-q", "HEAD"])
                .is_ok_and(|h| h.trim() == local)
        {
            let mut i = Integration::default();
            i.branch = branch.to_string();
            i.dirty = self.dirty()?;
            return Ok(i);
        }
        let head = self
            .text(&["rev-parse", "--short=7", "--verify", &format!("{local}^{{commit}}")])?
            .trim()
            .to_string();
        let tracking = format!("refs/remotes/{remote}/{branch}");
        let (mut ahead, mut behind) = (0, 0);
        if self.resolves(&format!("{tracking}^{{commit}}"))? {
            let counts = self.text(&["rev-list", "--left-right", "--count", &format!("{local}...{tracking}")])?;
            let mut it = counts.split_whitespace().map(|n| n.parse::<u32>().unwrap_or(0));
            ahead = it.next().unwrap_or(0);
            behind = it.next().unwrap_or(0);
        }
        let dirty = self
            .worktrees()?
            .into_iter()
            .find(|w| !w.bare && w.branch.as_deref() == Some(branch) && w.path.is_dir())
            .and_then(|w| self.at(&w.path).ok())
            .map(|g| g.dirty())
            .transpose()?
            .unwrap_or(0);
        let mut i = Integration::default();
        i.branch = branch.to_string();
        i.head = head;
        i.ahead = ahead;
        i.behind = behind;
        i.dirty = dirty;
        Ok(i)
    }

    /// Commits of a range, with trailers; `grep_ere` filters messages (`git log -E --grep`).
    pub fn log(&self, range: &str, grep_ere: Option<&str>, days: Option<i64>) -> Result<Vec<CommitInfo>, CasterError> {
        arg_ok("range", range)?;
        let format = "--format=%H%x1f%P%x1f%an%x1f%cI%x1f%s%x1f%b%x1f%(trailers:only=true,unfold=true)%x1e";
        let mut args: Vec<String> = vec!["log".into(), "--no-color".into(), format.into()];
        if let Some(ere) = grep_ere {
            args.push("-E".into());
            args.push(format!("--grep={ere}"));
        }
        if let Some(d) = days {
            args.push(format!("--since={d}.days.ago"));
        }
        args.push(range.into());
        args.push("--".into());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        Ok(parse_log(&self.text(&args)?))
    }

    pub fn refs(&self, glob: &str) -> Result<Vec<RefInfo>, CasterError> {
        let format = "--format=%(refname)%09%(objectname)%09%(committerdate:iso-strict)%09%(subject)";
        let out = if glob.is_empty() {
            self.text(&["for-each-ref", format])?
        } else {
            arg_ok("ref pattern", glob)?;
            self.text(&["for-each-ref", format, glob])?
        };
        Ok(parse_refs(&out))
    }

    pub fn worktrees(&self) -> Result<Vec<WorktreeInfo>, CasterError> {
        Ok(parse_worktrees(&self.text(&[
            "worktree",
            "list",
            "--porcelain",
            "-z",
        ])?))
    }

    /// The number of changed and untracked paths.
    pub fn dirty(&self) -> Result<u32, CasterError> {
        let out = self.text(&["status", "--porcelain=v1", "-z", "--untracked-files=normal"])?;
        Ok(count_status(&out))
    }

    /// `git write-tree` of the index.
    pub fn write_tree(&self) -> Result<String, CasterError> {
        Ok(self.text(&["write-tree"])?.trim().to_string())
    }

    /// Whether the worktree matches the index (no unstaged change). An untracked, not ignored file is a
    /// mismatch too: a gate that ran with it present did not test the tree the index holds.
    pub fn worktree_matches_index(&self) -> Result<bool, CasterError> {
        let args = ["diff", "--quiet", "--no-ext-diff"];
        let out = self.exec(&args, None)?;
        match out.code {
            Some(0) => {}
            Some(1) => return Ok(false),
            _ => return Err(fail(&args, &out)),
        }
        let untracked = self.text(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        Ok(untracked.is_empty())
    }

    /// A merge of `theirs` into `ours` computed without touching the worktree or the index
    /// (`git merge-tree --write-tree`). An empty `base` lets git find the merge base.
    pub fn merge_tree(&self, base: &str, ours: &str, theirs: &str) -> Result<MergeTreeOutcome, CasterError> {
        arg_ok("revision", ours)?;
        arg_ok("revision", theirs)?;
        let mut args = vec![
            "merge-tree".to_string(),
            "--write-tree".into(),
            "--name-only".into(),
            "-z".into(),
            "--no-messages".into(),
        ];
        if !base.is_empty() {
            arg_ok("revision", base)?;
            args.push(format!("--merge-base={base}"));
        }
        args.push(ours.into());
        args.push(theirs.into());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = self.exec(&args, None)?;
        let mut fields = out.stdout.split('\0');
        let tree = fields.next().unwrap_or("").trim().to_string();
        match out.code {
            Some(0) if !tree.is_empty() => Ok(MergeTreeOutcome::Clean { tree }),
            Some(1) if !tree.is_empty() => {
                let mut paths: Vec<String> = Vec::new();
                for p in fields.take_while(|f| !f.is_empty()) {
                    if !paths.iter().any(|q| q == p) {
                        paths.push(p.to_string());
                    }
                }
                Ok(MergeTreeOutcome::Conflicts { tree, paths })
            }
            _ => Err(fail(&args, &out)),
        }
    }

    /// Applies commits to the index and worktree without committing. A conflict fails with `MERGE_CONFLICT`
    /// naming the conflicted paths, and leaves the conflict in place for the caller to resolve or abort.
    pub fn cherry_pick_no_commit(&self, shas: &[String]) -> Result<(), CasterError> {
        if shas.is_empty() {
            return Ok(());
        }
        let mut args = vec!["cherry-pick", "--no-commit"];
        for s in shas {
            arg_ok("revision", s)?;
            args.push(s);
        }
        let out = self.exec(&args, None)?;
        if out.success() {
            return Ok(());
        }
        let conflicted = self
            .text(&["diff", "--name-only", "-z", "--diff-filter=U"])
            .unwrap_or_default();
        let paths: Vec<&str> = conflicted.split('\0').filter(|p| !p.is_empty()).collect();
        if paths.is_empty() {
            Err(fail(&args, &out))
        } else {
            Err(CasterError::new(
                ErrorCode::MergeConflict,
                format!("cherry-pick conflicts in {}", one_line(&paths.join(", "), 200)),
            ))
        }
    }

    /// A commit through the hooks in `hooks_path` (pinned with `-c core.hooksPath=`); returns the new SHA.
    ///
    /// The message is the subject, a blank line, the body and a blank line before the trailers, committed
    /// verbatim except for surrounding whitespace (`--cleanup=whitespace`, so a body line starting with `#`
    /// stays). Hooks run; a hook that refuses fails the commit with `GIT_FAILED`.
    pub fn commit(
        &self,
        subject: &str,
        body: &str,
        trailers: &[(String, String)],
        hooks_path: &Path,
    ) -> Result<String, CasterError> {
        match self.commit_or_output(subject, body, trailers, hooks_path)? {
            Ok(sha) => Ok(sha),
            Err(out) => Err(fail(&COMMIT_ARGS, &out)),
        }
    }

    /// [`Git::commit`], handing back the output of a commit that failed or timed out (its hooks' output, which a
    /// caller keeps as a log) instead of an error built from its first line. `Err` is for a git that cannot start.
    pub fn commit_or_output(
        &self,
        subject: &str,
        body: &str,
        trailers: &[(String, String)],
        hooks_path: &Path,
    ) -> Result<Result<String, Output>, CasterError> {
        let message = commit_message(subject, body, trailers)?;
        let hooks = format!("core.hooksPath={}", hooks_path.to_string_lossy().replace('\\', "/"));
        let mut args: Vec<&str> = vec!["-c", hooks.as_str()];
        args.extend_from_slice(&COMMIT_ARGS);
        let out = self.exec(&args, Some(message.as_bytes()))?;
        if !out.success() {
            return Ok(Err(out));
        }
        self.head().map(Ok)
    }

    /// [`Git::commit`] of what is staged, for a commit caster makes on the integration branch: when `hooks_path`
    /// holds caster's generated pre-commit hook ([`crate::gatelog::hook_digest`]), the commit must leave a gate
    /// pass for its exact tree in `gate.log`, or it does not stay.
    ///
    /// - Before the commit, any change it leaves out ([`Git::left_out`]: an unstaged change, an untracked file)
    ///   refuses it with `DIRTY_TREE`: the hook's gate would run on those files too, so it records no pass, and the
    ///   commit would land without one.
    /// - After the commit, no pass recorded for the new tree with the hook's digest puts it back: `HEAD`'s branch
    ///   moves to the parent again (only while it still points at the commit), its changes stay staged, and the
    ///   error is `GATE_MISSING`. A commit that cannot be put back (a root commit, or a branch that moved on) is
    ///   still `GATE_MISSING`, saying so.
    ///
    /// Without caster's hook (none, or another program's) it is [`Git::commit`]: no gate runs, so none can record.
    /// A caller restores its own index entries on any error, as after a refusing hook.
    pub fn commit_gated(
        &self,
        subject: &str,
        body: &str,
        trailers: &[(String, String)],
        hooks_path: &Path,
    ) -> Result<String, CasterError> {
        let Some(digest) = crate::gatelog::hook_digest(&hooks_path.join("pre-commit")) else {
            return self.commit(subject, body, trailers, hooks_path);
        };
        let left = self.left_out()?;
        if !left.is_empty() {
            return Err(CasterError::new(
                ErrorCode::DirtyTree,
                format!(
                    "{} holds changes this commit leaves out ({}): the gate would run on them too and record no pass \
                     for the commit's tree, so nothing was committed; commit, move or remove them first",
                    self.dir.display(),
                    one_line(&left.join(", "), 160)
                ),
            ));
        }
        let sha = self.commit(subject, body, trailers, hooks_path)?;
        let tree = self.text(&["rev-parse", "--verify", &format!("{sha}^{{tree}}")])?;
        let common = self.common_dir()?;
        if crate::gatelog::find_pass(&common, tree.trim(), &digest).is_some() {
            return Ok(sha);
        }
        let short = |s: &str| s.chars().take(7).collect::<String>();
        let parent = self
            .text(&["rev-parse", "--verify", "--quiet", &format!("{sha}^1^{{commit}}")])
            .map(|p| p.trim().to_string())
            .unwrap_or_default();
        let put_back = !parent.is_empty()
            && self
                .exec(
                    &[
                        "update-ref",
                        "-m",
                        "caster: no gate pass recorded for the commit's tree",
                        "HEAD",
                        &parent,
                        &sha,
                    ],
                    None,
                )
                .is_ok_and(|o| o.success());
        let what = if put_back {
            format!(
                "so it was put back: HEAD is at {} again, its changes staged",
                short(&parent)
            )
        } else {
            "and it could not be put back".to_string()
        };
        let e = CasterError::new(
            ErrorCode::GateMissing,
            format!(
                "committed {} ({}), but the gate recorded no pass for its tree, {what}",
                short(&sha),
                one_line(subject, 80)
            ),
        );
        Err(if put_back {
            e
        } else {
            e.with_run("caster gate run --full")
        })
    }

    /// The paths a commit of the index leaves out of its tree: unstaged changes to tracked files and untracked
    /// files that are not ignored, each once. The generated pre-commit hook records its gate's result only when
    /// there are none.
    pub fn left_out(&self) -> Result<Vec<String>, CasterError> {
        let changed = self.text(&["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff", "--"])?;
        let untracked = self.text(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        let mut out: Vec<String> = Vec::new();
        for p in changed
            .split('\0')
            .chain(untracked.split('\0'))
            .filter(|p| !p.is_empty())
        {
            if !out.iter().any(|q| q == p) {
                out.push(p.to_string());
            }
        }
        Ok(out)
    }

    /// Never `--force`: `git -c push.default=nothing push --porcelain --no-recurse-submodules --no-follow-tags
    /// <remote> refs/heads/<b>:refs/heads/<b>`, so a configured `remote.*.push` cannot force.
    ///
    /// A rejected non-fast-forward fails with `NOT_FAST_FORWARD`; a remote refusal or a refusing `pre-push` hook
    /// fails with `GIT_FAILED`.
    pub fn push(&self, remote: &str, branch: &str) -> Result<PushOutcome, CasterError> {
        arg_ok("remote", remote)?;
        self.check_branch(branch)?;
        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        let local = self.rev_parse(&format!("refs/heads/{branch}"))?;
        let args = [
            "-c",
            "push.default=nothing",
            "push",
            "--porcelain",
            "--no-recurse-submodules",
            "--no-follow-tags",
            "--",
            remote,
            refspec.as_str(),
        ];
        let out = self.exec(&args, None)?;
        let Some((flag, summary)) = porcelain_status(&out.stdout, &refspec) else {
            return Err(fail(&args, &out));
        };
        let mut outcome = PushOutcome {
            remote: remote.to_string(),
            refspec: refspec.clone(),
            old: None,
            new: local.clone(),
            up_to_date: false,
        };
        match flag {
            '=' => {
                outcome.old = Some(local);
                outcome.up_to_date = true;
            }
            ' ' => {
                let old = summary.split("..").next().unwrap_or("").trim();
                outcome.old = Some(self.rev_parse(old).unwrap_or_else(|_| old.to_string()));
            }
            '*' => {}
            '!' => {
                let reason = summary
                    .split_once('(')
                    .map(|(_, r)| r.trim_end_matches(')').trim())
                    .unwrap_or(summary.as_str());
                let code = if ["non-fast-forward", "fetch first", "stale info"]
                    .iter()
                    .any(|r| reason.contains(r))
                {
                    ErrorCode::NotFastForward
                } else {
                    ErrorCode::GitFailed
                };
                return Err(CasterError::new(
                    code,
                    format!("push of {branch} rejected: {}", one_line(&scrub_urls(reason), 160)),
                ));
            }
            other => {
                return Err(CasterError::new(
                    ErrorCode::GitFailed,
                    format!("push of {branch} reported an unexpected update ({other:?})"),
                ));
            }
        }
        if !out.success() {
            return Err(fail(&args, &out));
        }
        Ok(outcome)
    }

    /// Refuses a name that is not a valid branch name.
    fn check_branch(&self, branch: &str) -> Result<(), CasterError> {
        arg_ok("branch", branch)?;
        let out = self.exec(&["check-ref-format", &format!("refs/heads/{branch}")], None)?;
        if out.success() {
            Ok(())
        } else {
            Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("invalid branch name: {}", one_line(branch, 80)),
            ))
        }
    }

    /// The fetch or push URL of a remote, as configured (it may carry credentials: do not print it).
    pub fn remote_url(&self, remote: &str, push: bool) -> Result<String, CasterError> {
        arg_ok("remote", remote)?;
        let mut args = vec!["remote", "get-url"];
        if push {
            args.push("--push");
        }
        args.push(remote);
        let out = self.exec(&args, None)?;
        if out.success() {
            Ok(out.stdout.trim().to_string())
        } else {
            Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("no remote {}", one_line(remote, 80)),
            ))
        }
    }

    /// Whether `a` is an ancestor of (or equal to) `b`.
    pub fn is_ancestor(&self, a: &str, b: &str) -> Result<bool, CasterError> {
        arg_ok("revision", a)?;
        arg_ok("revision", b)?;
        let args = ["merge-base", "--is-ancestor", a, b];
        let out = self.exec(&args, None)?;
        match out.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(fail(&args, &out)),
        }
    }

    /// The commits on `rev`'s first-parent history whose change against their first parent brings the blob `oid` to
    /// a path (added there, or changed to it), newest first, each with that path as `git log --raw` prints it (a
    /// path git quotes, with a character outside plain ASCII or a quote, is printed quoted and so matches no plain
    /// path). `git log --first-parent -m --find-object`: no pathspec, so a merge's own change is read against its
    /// first parent, never simplified away.
    pub fn first_parent_bringers(&self, rev: &str, oid: &str) -> Result<Vec<(String, String)>, CasterError> {
        arg_ok("revision", rev)?;
        if oid.is_empty() || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("invalid object name: {}", one_line(oid, 80)),
            ));
        }
        let find = format!("--find-object={oid}");
        let out = self.text(&[
            "log",
            "--first-parent",
            "-m",
            "--no-renames",
            "--no-textconv",
            "--no-ext-diff",
            "--raw",
            "--no-abbrev",
            "--format=commit %H",
            &find,
            rev,
            "--",
        ])?;
        let mut commit: Option<&str> = None;
        let mut found = Vec::new();
        for line in out.lines() {
            if let Some(c) = line.strip_prefix("commit ") {
                commit = Some(c.trim());
            } else if let Some((raw, to)) = line.strip_prefix(':').and_then(|l| l.split_once('\t'))
                && raw
                    .split_whitespace()
                    .nth(3)
                    .is_some_and(|n| n.eq_ignore_ascii_case(oid))
                && let Some(c) = commit
            {
                found.push((c.to_ascii_lowercase(), to.to_string()));
            }
        }
        Ok(found)
    }

    /// Fetches one refspec from a remote name, URL or path, without tags or submodules.
    pub fn fetch(&self, from: &str, refspec: &str) -> Result<(), CasterError> {
        arg_ok("remote", from)?;
        arg_ok("refspec", refspec)?;
        let args = [
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--",
            from,
            refspec,
        ];
        let out = self.exec(&args, None)?;
        if out.success() { Ok(()) } else { Err(fail(&args, &out)) }
    }

    /// `git commit-tree` of `tree` with these parents, `message` on stdin and `ident` as author and committer;
    /// returns the new commit's SHA. No ref is written and no hook runs; a configured `commit.gpgSign` is
    /// countermanded, so no signing program runs either.
    pub fn commit_tree(
        &self,
        tree: &str,
        parents: &[&str],
        message: &str,
        ident: &Ident<'_>,
    ) -> Result<String, CasterError> {
        arg_ok("tree", tree)?;
        let mut args = vec!["commit-tree", "--no-gpg-sign"];
        for p in parents {
            arg_ok("revision", p)?;
            args.extend(["-p", *p]);
        }
        args.extend([tree, "-F", "-"]);
        let env = [
            ("GIT_AUTHOR_NAME", ident.name),
            ("GIT_AUTHOR_EMAIL", ident.email),
            ("GIT_AUTHOR_DATE", ident.date),
            ("GIT_COMMITTER_NAME", ident.name),
            ("GIT_COMMITTER_EMAIL", ident.email),
            ("GIT_COMMITTER_DATE", ident.date),
        ];
        let out = self.exec_env(&args, Some(message.as_bytes()), &env)?;
        if out.success() {
            Ok(out.stdout.trim().to_string())
        } else {
            Err(fail(&args, &out))
        }
    }

    /// `git worktree add --force --detach --no-checkout <path> <commit>`: a new worktree at `path` whose `HEAD` is
    /// `commit`, with nothing checked out (so no `post-checkout` hook either). `--force` lets it reuse a path a
    /// deleted worktree left registered.
    pub fn add_detached_worktree(&self, path: &Path, commit: &str) -> Result<(), CasterError> {
        arg_ok("revision", commit)?;
        let path = path.to_string_lossy();
        arg_ok("path", &path)?;
        let args = ["worktree", "add", "--force", "--detach", "--no-checkout", &path, commit];
        let out = self.exec(&args, None)?;
        if out.success() { Ok(()) } else { Err(fail(&args, &out)) }
    }

    /// `git checkout --force --detach <commit>`: `HEAD`, the index and the tracked files become `commit`'s, local
    /// changes are thrown away, and submodules are left alone.
    pub fn checkout_detached(&self, commit: &str) -> Result<(), CasterError> {
        arg_ok("revision", commit)?;
        let args = [
            "checkout",
            "--quiet",
            "--force",
            "--no-recurse-submodules",
            "--detach",
            commit,
            "--",
        ];
        let out = self.exec(&args, None)?;
        if out.success() { Ok(()) } else { Err(fail(&args, &out)) }
    }

    /// The index entries git would not compare with the work tree: marked skip-worktree or assume-unchanged
    /// (any `git ls-files -v` tag other than `H`), so a later checkout leaves their files as they are. With
    /// `sparse`, a skip-worktree mark alone (`S`) is not counted: a sparse checkout sets it on each path its
    /// patterns leave out, and sets it again from the patterns at every checkout.
    pub fn flagged_index_paths(&self, sparse: bool) -> Result<Vec<String>, CasterError> {
        let out = self.text(&["ls-files", "-v", "-z"])?;
        Ok(out
            .split('\0')
            .filter_map(|e| e.split_once(' '))
            .filter(|(tag, _)| *tag != "H" && !(sparse && *tag == "S"))
            .map(|(_, path)| path.to_string())
            .collect())
    }

    /// Clears the skip-worktree and assume-unchanged marks of these index entries (one `update-index` per mark:
    /// it applies only the first mark option of a call).
    pub fn clear_index_flags(&self, paths: &[String]) -> Result<(), CasterError> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut input = paths.join("\0");
        input.push('\0');
        for mark in ["--no-skip-worktree", "--no-assume-unchanged"] {
            let args = ["update-index", mark, "-z", "--stdin"];
            let out = self.exec(&args, Some(input.as_bytes()))?;
            if !out.success() {
                return Err(fail(&args, &out));
            }
        }
        Ok(())
    }

    /// The entries directly under the directory `dir` of `rev`'s tree (`git --literal-pathspecs ls-tree -l -z
    /// --full-tree <rev> -- <dir>/`), each path from the top, `/`-separated, each blob with its size; none when
    /// `rev` has no such directory. A subdirectory's mode is `040000`.
    pub fn children(&self, rev: &str, dir: &str) -> Result<Vec<TreeFile>, CasterError> {
        arg_ok("revision", rev)?;
        let spec = format!("{}/", dir.trim_end_matches('/'));
        let out = self.text(&[
            "--literal-pathspecs",
            "ls-tree",
            "-l",
            "-z",
            "--full-tree",
            rev,
            "--",
            &spec,
        ])?;
        Ok(tree_entries(&out))
    }

    /// Every entry of `rev`'s tree, recursively (`git ls-tree -r -z --full-tree`): files, symbolic links and
    /// gitlinks, never a submodule's content.
    pub fn tree_files(&self, rev: &str) -> Result<Vec<TreeFile>, CasterError> {
        arg_ok("revision", rev)?;
        let out = self.text(&["ls-tree", "-r", "-z", "--full-tree", rev])?;
        Ok(tree_entries(&out))
    }
}

/// The entries of `git ls-tree -z` output: `<mode> <type> <oid>\t<path>`, NUL-terminated, with `-l` a padded
/// `<size>` (`-` for a tree or a gitlink) after the object name.
fn tree_entries(out: &str) -> Vec<TreeFile> {
    out.split('\0')
        .filter_map(|e| e.split_once('\t'))
        .filter_map(|(info, path)| {
            let mut info = info.split_whitespace();
            let (mode, _kind, oid) = (info.next()?, info.next()?, info.next()?);
            Some(TreeFile {
                mode: mode.to_string(),
                oid: oid.to_string(),
                size: info.next().and_then(|n| n.parse().ok()),
                path: path.to_string(),
            })
        })
        .collect()
}

impl Git {
    /// `git --literal-pathspecs --attr-source=<rev> checkout --ignore-skip-worktree-bits <rev> -- <paths>`: each
    /// path (from the top level, `/`-separated, read literally, never as a pattern) becomes `rev`'s in the index
    /// and the work tree, through the filters and line-ending rules `rev`'s own `.gitattributes` gives (not the work
    /// tree's), also where a sparse checkout left it out (its skip-worktree mark stays, so the next sparse checkout
    /// removes the file again). Every path must exist in `rev`. Submodules are left alone.
    pub fn checkout_paths_from(&self, rev: &str, paths: &[String]) -> Result<(), CasterError> {
        arg_ok("revision", rev)?;
        if paths.is_empty() {
            return Ok(());
        }
        if let Some(bad) = paths.iter().find(|p| p.is_empty() || p.contains('\0')) {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("invalid path: {}", one_line(bad, 80)),
            ));
        }
        let mut input = paths.join("\0");
        input.push('\0');
        let attr = format!("--attr-source={rev}");
        let args = [
            "--literal-pathspecs",
            attr.as_str(),
            "checkout",
            "--quiet",
            "--no-recurse-submodules",
            "--ignore-skip-worktree-bits",
            rev,
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ];
        let out = self.exec(&args, Some(input.as_bytes()))?;
        if out.success() { Ok(()) } else { Err(fail(&args, &out)) }
    }

    /// The paths of the index's gitlinks (mode `160000`, a submodule's commit).
    pub fn gitlinks(&self) -> Result<Vec<String>, CasterError> {
        let out = self.text(&["ls-files", "--stage", "-z"])?;
        Ok(out
            .split('\0')
            .filter_map(|e| e.split_once('\t'))
            .filter(|(info, _)| info.starts_with("160000 "))
            .map(|(_, path)| path.to_string())
            .collect())
    }

    /// `git clean -ffdx`: every untracked file and directory goes, nested repositories and ignored files
    /// included, except what the `keep` patterns (gitignore syntax, `--exclude`) match.
    pub fn clean_untracked(&self, keep: &[String]) -> Result<(), CasterError> {
        if let Some(bad) = keep.iter().find(|p| p.is_empty() || p.contains(['\n', '\r', '\0'])) {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("invalid exclude pattern: {}", one_line(bad, 80)),
            ));
        }
        let excludes: Vec<String> = keep.iter().map(|p| format!("--exclude={p}")).collect();
        let mut args = vec!["clean", "--quiet", "-f", "-f", "-d", "-x"];
        args.extend(excludes.iter().map(String::as_str));
        let out = self.exec(&args, None)?;
        if out.success() { Ok(()) } else { Err(fail(&args, &out)) }
    }

    /// The files whose modification times stamp the repository state for these branches: this worktree's
    /// `HEAD` and index, the packed refs, the ref folders new branches appear in, each branch's local and
    /// remote-tracking ref, the worktree list and the reftable list. Empty when git cannot be asked.
    pub fn watched(&self, branches: &[&str]) -> Vec<PathBuf> {
        let Ok(out) = self.text(&["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"]) else {
            return Vec::new();
        };
        let mut lines = out.lines().map(|l| PathBuf::from(l.trim()));
        let (Some(git), Some(common)) = (lines.next(), lines.next()) else {
            return Vec::new();
        };
        let under = |base: &Path, rel: &str| rel.split('/').fold(base.to_path_buf(), |p, s| p.join(s));
        let mut w = vec![
            git.join("HEAD"),
            git.join("index"),
            common.join("packed-refs"),
            under(&common, "refs/heads"),
            under(&common, "refs/remotes"),
            common.join("worktrees"),
            under(&common, "reftable/tables.list"),
        ];
        let remotes: Vec<PathBuf> = std::fs::read_dir(under(&common, "refs/remotes"))
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        w.extend(remotes.iter().cloned());
        for b in branches {
            w.push(under(&common, &format!("refs/heads/{b}")));
            for r in &remotes {
                w.push(under(r, b));
            }
        }
        w
    }

    pub fn stamp(paths: &[PathBuf]) -> Stamp {
        Stamp(
            paths
                .iter()
                .map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
                .collect(),
        )
    }
}

/// The error for a failed call of this module.
/// The arguments of [`Git::commit`] after its `-c core.hooksPath=` pin.
const COMMIT_ARGS: [&str; 4] = ["commit", "--quiet", "--cleanup=whitespace", "--file=-"];

fn fail(args: &[&str], out: &Output) -> CasterError {
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    git_error(ErrorCode::GitFailed, &args, out)
}

/// The message `commit` writes: subject, body and trailers, separated by blank lines.
fn commit_message(subject: &str, body: &str, trailers: &[(String, String)]) -> Result<String, CasterError> {
    let subject = subject.split_whitespace().collect::<Vec<_>>().join(" ");
    if subject.is_empty() {
        return Err(CasterError::new(ErrorCode::Internal, "a commit needs a subject"));
    }
    let mut msg = subject;
    let body = body.trim();
    if !body.is_empty() {
        msg.push_str("\n\n");
        msg.push_str(body);
    }
    if !trailers.is_empty() {
        msg.push_str("\n\n");
        for (k, v) in trailers {
            let key_ok = !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            if !key_ok || v.contains(['\n', '\r']) {
                return Err(CasterError::new(
                    ErrorCode::Internal,
                    format!("invalid trailer {}", one_line(k, 40)),
                ));
            }
            msg.push_str(&format!("{k}: {}\n", v.trim()));
        }
    }
    if !msg.ends_with('\n') {
        msg.push('\n');
    }
    Ok(msg)
}

/// The flag and summary of the porcelain status line for `refspec`.
fn porcelain_status(stdout: &str, refspec: &str) -> Option<(char, String)> {
    stdout.lines().find_map(|line| {
        let mut f = line.splitn(3, '\t');
        let flag = f.next()?;
        let spec = f.next()?;
        if spec != refspec || flag.chars().count() != 1 {
            return None;
        }
        Some((flag.chars().next()?, f.next().unwrap_or("").to_string()))
    })
}

/// Parses `git log` output in the format of [`Git::log`].
pub fn parse_log(out: &str) -> Vec<CommitInfo> {
    out.split('\x1e')
        .map(|r| r.trim_start_matches(['\n', '\r']))
        .filter(|r| !r.trim().is_empty())
        .filter_map(|r| {
            let mut p = r.splitn(7, '\x1f');
            let sha = p.next()?.trim().to_string();
            let parents = p.next()?.split_whitespace().map(str::to_string).collect();
            let author = p.next()?.to_string();
            let when = parse_time(p.next()?);
            let subject = p.next()?.to_string();
            let body = p.next().unwrap_or("").trim_end().to_string();
            let trailers = p
                .next()
                .unwrap_or("")
                .lines()
                .filter_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    let k = k.trim();
                    (!k.is_empty() && !k.contains(char::is_whitespace)).then(|| (k.to_string(), v.trim().to_string()))
                })
                .collect();
            Some(CommitInfo {
                sha,
                parents,
                author,
                when,
                subject,
                body,
                trailers,
            })
        })
        .collect()
}

/// Parses `git for-each-ref` output: name, SHA, committer date and subject, tab-separated.
pub fn parse_refs(out: &str) -> Vec<RefInfo> {
    out.lines()
        .filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            let name = p.next()?.to_string();
            Some(RefInfo {
                name,
                sha: p.next()?.to_string(),
                when: parse_time(p.next()?),
                subject: p.next().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// Parses `git worktree list --porcelain -z`.
pub fn parse_worktrees(out: &str) -> Vec<WorktreeInfo> {
    let mut all = Vec::new();
    let mut cur: Option<WorktreeInfo> = None;
    for field in out.split('\0') {
        if field.is_empty() {
            all.extend(cur.take());
            continue;
        }
        let (key, value) = field.split_once(' ').unwrap_or((field, ""));
        match key {
            "worktree" => {
                all.extend(cur.take());
                cur = Some(WorktreeInfo {
                    path: PathBuf::from(value),
                    ..WorktreeInfo::default()
                });
            }
            "HEAD" => cur.iter_mut().for_each(|w| w.head = value.to_string()),
            "branch" => cur
                .iter_mut()
                .for_each(|w| w.branch = Some(value.strip_prefix("refs/heads/").unwrap_or(value).to_string())),
            "bare" => cur.iter_mut().for_each(|w| w.bare = true),
            "locked" => cur.iter_mut().for_each(|w| w.locked = true),
            "prunable" => cur.iter_mut().for_each(|w| w.prunable = true),
            _ => {}
        }
    }
    all.extend(cur);
    all
}

/// Counts the entries of `git status --porcelain=v1 -z` (a rename or copy carries its old path as an extra field).
fn count_status(out: &str) -> u32 {
    let mut n = 0;
    let mut fields = out.split('\0').filter(|f| !f.is_empty());
    while let Some(entry) = fields.next() {
        n += 1;
        let xy = entry.get(..2).unwrap_or("");
        if xy.contains(['R', 'C']) {
            fields.next();
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_parse() {
        let r = parse_refs(
            "refs/heads/worktree-agent-a3a8\t37b4ec7\t2026-10-31T17:20:00-03:00\tG21-S2: fix heads\nrefs/heads/kimi/D1\t7ac0beb\t2026-10-31T13:00:00-03:00\tD1: package\n",
        );
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].sha, "37b4ec7");
        assert_eq!(r[1].subject, "D1: package");
        assert!(r[0].when.is_some());
        assert_eq!(r[1].name, "refs/heads/kimi/D1");
    }

    #[test]
    fn io_scrub_urls_drops_credentials() {
        let s = scrub_urls("fatal: unable to access 'https://user:ghp_secret@example.com/r.git/': 403");
        assert!(!s.contains("ghp_secret") && !s.contains("user:"), "{s}");
        assert!(s.contains("https://example.com/r.git/"));
        assert_eq!(scrub_urls("ssh://git@host/x"), "ssh://host/x");
        assert_eq!(scrub_urls("no url here"), "no url here");
    }

    #[test]
    fn io_summarize_prefers_fatal_lines() {
        let s = summarize("hint: something\nfatal: bad revision 'x'\nhint: more\n");
        assert_eq!(s, "fatal: bad revision 'x'");
        assert_eq!(summarize(""), "no output");
    }

    #[test]
    fn io_log_records_split_with_trailers() {
        let out = "abc\x1fp1 p2\x1fAda\x1f2026-11-01T10:00:00+00:00\x1fG1-S2: subject\x1fbody line\n\nSlice: G1-S2\n\x1fSlice: G1-S2\nGate: passed\n\x1e\n\
                   def\x1f\x1fBob\x1f2026-11-01T09:00:00Z\x1froot\x1f\x1f\x1e\n";
        let c = parse_log(out);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].parents, ["p1", "p2"]);
        assert_eq!(c[0].body, "body line\n\nSlice: G1-S2");
        assert_eq!(
            c[0].trailers,
            [("Slice".into(), "G1-S2".into()), ("Gate".into(), "passed".into())]
        );
        assert!(c[0].when.is_some());
        assert_eq!(c[1].sha, "def");
        assert!(c[1].parents.is_empty() && c[1].trailers.is_empty() && c[1].body.is_empty());
    }

    #[test]
    fn io_worktree_porcelain_parses() {
        let out = "worktree /r\0HEAD aaa\0branch refs/heads/main\0\0worktree /r/wt\0HEAD bbb\0detached\0locked\0\0\
                   worktree /bare\0bare\0\0";
        let w = parse_worktrees(out);
        assert_eq!(w.len(), 3);
        assert_eq!(w[0].branch.as_deref(), Some("main"));
        assert_eq!(w[1].branch, None);
        assert!(w[1].locked && !w[1].prunable);
        assert!(w[2].bare);
    }

    #[test]
    fn io_status_counts_renames_once() {
        assert_eq!(count_status(" M a\0R  new\0old\0?? u\0"), 3);
        assert_eq!(count_status(""), 0);
    }

    #[test]
    fn io_commit_message_layout() {
        let m = commit_message(
            "G1-S2: do it",
            "# a heading\n\ntext\n",
            &[("Slice".into(), "G1-S2".into())],
        )
        .unwrap();
        assert_eq!(m, "G1-S2: do it\n\n# a heading\n\ntext\n\nSlice: G1-S2\n");
        assert!(commit_message("  ", "", &[]).is_err());
        assert!(commit_message("s", "", &[("Bad Key".into(), "v".into())]).is_err());
        assert!(commit_message("s", "", &[("K".into(), "a\nb".into())]).is_err());
    }

    #[test]
    fn io_porcelain_status_matches_the_refspec() {
        let out = "To /tmp/origin.git\n \trefs/heads/main:refs/heads/main\tabc1234..def5678\n\
                   !\trefs/heads/x:refs/heads/x\t[rejected] (non-fast-forward)\nDone\n";
        let (flag, summary) = porcelain_status(out, "refs/heads/main:refs/heads/main").unwrap();
        assert_eq!((flag, summary.as_str()), (' ', "abc1234..def5678"));
        assert_eq!(porcelain_status(out, "refs/heads/x:refs/heads/x").unwrap().0, '!');
        assert!(porcelain_status(out, "refs/heads/y:refs/heads/y").is_none());
    }
}
