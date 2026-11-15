//! Transactions: a journaled multi-file write. `plan` shows unified diffs; `apply` backs up every file it will
//! change (with its sha256), writes each one atomically, reads it back, and undoes everything on the first
//! failure; `rollback` restores a journaled transaction later.
//!
//! The journal of transaction `<id>` is `<journal_root>/<id>/`: `txn.json` (the manifest) and `<n>.orig`, the
//! previous bytes of step `n`. Nothing is written before `apply`, so `--plan` writes nothing.

use super::{atomic_write, json_merge, json_unmerge, managed_block, managed_blocks};
use crate::err::{self, sha256_hex};
use crate::gitx::{GitEnv, git_error, git_exec};
use caster_contracts::adopt::{JsonEdit, TxnAction, TxnPlan, TxnResult, TxnState, TxnStep, TxnSummary};
use caster_contracts::{CasterError, ErrorCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// How a transaction writes one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WriteMode {
    /// A new file; refused when it exists.
    Create,
    /// The whole file.
    Replace,
    /// Managed blocks only; the rest of the file is kept.
    Merge,
    /// A JSON settings merge; the edits are journaled for `uninstall`.
    JsonMerge,
}

/// A journaled multi-file write: plan (with diffs), backup with sha256, atomic apply, readback, rollback.
///
/// The bytes a step takes depend on its mode: `Create` and `Replace` take the whole file; `Merge` takes text
/// holding one or more managed blocks (markers included, as [`super::managed_block`] writes them), each merged
/// into the file as it is at apply time; `JsonMerge` takes the JSON fragment. A `Create` whose file already
/// holds exactly those bytes, and any step that would change nothing, is left out of the plan.
#[derive(Debug)]
pub struct Txn {
    root: PathBuf,
    id: String,
    label: String,
    pending: Vec<Pending>,
    git_env: GitEnv,
    /// Roots a step below which may not pass through a link ([`Txn::confine`]).
    confine: Vec<PathBuf>,
    #[cfg(test)]
    tamper: Option<fn(&Path)>,
}

#[derive(Debug)]
enum Pending {
    Write {
        path: PathBuf,
        bytes: Vec<u8>,
        mode: WriteMode,
        exec: bool,
    },
    Delete {
        path: PathBuf,
    },
    GitConfig {
        file: PathBuf,
        key: String,
        /// `None` unsets the key.
        value: Option<String>,
    },
}

/// A step computed against the disk.
#[derive(Debug, Clone)]
enum Prepared {
    File {
        path: PathBuf,
        action: TxnAction,
        before: Option<Vec<u8>>,
        /// `None` deletes the file.
        after: Option<Vec<u8>>,
        exec: bool,
        edits: Vec<JsonEdit>,
    },
    Git {
        file: PathBuf,
        key: String,
        old: Option<String>,
        /// `None` unsets the key.
        new: Option<String>,
    },
}

const MANIFEST: &str = "txn.json";
const MANIFEST_VERSION: u32 = 1;

/// The journal manifest, `<journal>/txn.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Manifest {
    v: u32,
    id: String,
    label: String,
    created: DateTime<Utc>,
    state: TxnState,
    steps: Vec<Entry>,
    /// The roots of [`Txn::confine`], checked again by rollback.
    #[serde(default)]
    confine: Vec<String>,
}

/// One journaled step.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    n: usize,
    action: TxnAction,
    /// The absolute path written (the config file for a git config step).
    path: String,
    /// `None`: the file did not exist.
    before_sha256: Option<String>,
    /// `None`: the step deletes the file.
    after_sha256: Option<String>,
    /// The backup's file name in the journal directory.
    backup: Option<String>,
    /// The unix mode before the step, when the file existed.
    before_mode: Option<u32>,
    /// Directories the step created, deepest first.
    created_dirs: Vec<String>,
    json_edits: Vec<JsonEdit>,
    key: Option<String>,
    old: Option<String>,
    new: Option<String>,
    applied: bool,
}

impl Txn {
    /// A new, empty transaction journaled under `journal_root` (`<ops>/txn/` or `<data_local_dir>/caster/txn/`).
    /// Nothing is written until [`Txn::apply`].
    pub fn begin(journal_root: &Path, label: &str) -> Result<Self, CasterError> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let now = Utc::now();
        let seed = format!(
            "{}-{}-{}-{label}",
            now.timestamp_nanos_opt().unwrap_or_default(),
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        Ok(Self {
            root: journal_root.to_path_buf(),
            id: format!("{}-{}", now.format("%Y%m%d-%H%M%S"), &sha256_hex(seed.as_bytes())[..6]),
            label: label.to_string(),
            pending: Vec::new(),
            git_env: GitEnv::default(),
            confine: Vec::new(),
            #[cfg(test)]
            tamper: None,
        })
    }

    /// Confines the steps below `root` (a repository): a file there is written, deleted or restored only when no
    /// directory between `root` and the file is a symbolic link or a junction, so a link committed to a cloned
    /// repository (`.caster -> ../elsewhere`) cannot send a write outside it. Paths outside `root` are not
    /// affected.
    pub fn confine(mut self, root: &Path) -> Self {
        self.confine.push(root.to_path_buf());
        self
    }

    /// The transaction ID, for `caster rollback <id>`.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// Whether no step was added.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// The extra environment of the git config steps (tests pass the hermetic one).
    pub fn with_git_env(mut self, env: GitEnv) -> Self {
        self.git_env = env;
        self
    }

    pub fn write(&mut self, path: &Path, bytes: Vec<u8>, mode: WriteMode) -> &mut Self {
        self.pending.push(Pending::Write {
            path: path.to_path_buf(),
            bytes,
            mode,
            exec: false,
        });
        self
    }

    /// [`Txn::write`] of an executable file (mode 0755 on unix; the bit is git's business on Windows).
    pub fn write_exec(&mut self, path: &Path, bytes: Vec<u8>, mode: WriteMode) -> &mut Self {
        self.pending.push(Pending::Write {
            path: path.to_path_buf(),
            bytes,
            mode,
            exec: true,
        });
        self
    }

    /// Deletes a file (backed up, restored by rollback). A missing file is no step.
    pub fn delete(&mut self, path: &Path) -> &mut Self {
        self.pending.push(Pending::Delete {
            path: path.to_path_buf(),
        });
        self
    }

    /// Sets a git config key in a config file (`<common-dir>/config` for a repository's local config). Rollback
    /// restores the previous value, or unsets the key when it had none.
    pub fn git_config(&mut self, config_file: &Path, key: &str, value: &str) -> &mut Self {
        self.pending.push(Pending::GitConfig {
            file: config_file.to_path_buf(),
            key: key.to_string(),
            value: Some(value.to_string()),
        });
        self
    }

    /// Unsets a git config key in a config file (a key that is not set is no step). Rollback sets the previous
    /// value back.
    pub fn git_config_unset(&mut self, config_file: &Path, key: &str) -> &mut Self {
        self.pending.push(Pending::GitConfig {
            file: config_file.to_path_buf(),
            key: key.to_string(),
            value: None,
        });
        self
    }

    /// The steps with unified diffs.
    ///
    /// A step that cannot be applied (a `Create` over a different file, a settings file the JSON merge refuses)
    /// appears with a diff that starts with `refused:` and names the reason; [`Txn::try_plan`] returns the
    /// refusal as an error instead, and [`Txn::apply`] refuses the whole transaction.
    pub fn plan(&self) -> TxnPlan {
        let mut steps = Vec::new();
        for p in &self.pending {
            match self.prepare(p) {
                Ok(Some(prep)) => steps.push(step_of(&prep)),
                Ok(None) => {}
                Err(e) => {
                    let (path, action) = pending_target(p);
                    let mut s = TxnStep::default();
                    s.path = path;
                    s.action = action;
                    s.diff = format!("refused: {}\n", e.message);
                    steps.push(s);
                }
            }
        }
        self.plan_of(steps)
    }

    /// The plan, or the first refusal.
    pub fn try_plan(&self) -> Result<TxnPlan, CasterError> {
        let steps = self.prepare_all()?.iter().map(step_of).collect();
        Ok(self.plan_of(steps))
    }

    fn plan_of(&self, steps: Vec<TxnStep>) -> TxnPlan {
        let mut plan = TxnPlan::default();
        plan.id = self.id.clone();
        plan.label = self.label.clone();
        plan.steps = steps;
        plan
    }

    fn prepare_all(&self) -> Result<Vec<Prepared>, CasterError> {
        let mut out = Vec::new();
        for p in &self.pending {
            out.extend(self.prepare(p)?);
        }
        Ok(out)
    }

    /// Computes a step against the disk; `None` when it would change nothing.
    fn prepare(&self, p: &Pending) -> Result<Option<Prepared>, CasterError> {
        if let Pending::Write { path, .. } | Pending::Delete { path } = p {
            check_confined(&self.confine, path)?;
        }
        match p {
            Pending::Write {
                path,
                bytes,
                mode,
                exec,
            } => {
                let before = read_opt(path)?;
                let mut edits = Vec::new();
                let (after, action) = match mode {
                    WriteMode::Create => match &before {
                        Some(b) if b != bytes => {
                            return Err(CasterError::new(
                                ErrorCode::TxnConflict,
                                format!("{} exists with other content", path.display()),
                            ));
                        }
                        _ => (bytes.clone(), TxnAction::Create),
                    },
                    WriteMode::Replace => (bytes.clone(), action_for(&before, TxnAction::Replace)),
                    WriteMode::Merge => {
                        let current = utf8(path, before.as_deref())?;
                        let blocks = std::str::from_utf8(bytes).map(managed_blocks).unwrap_or_default();
                        if blocks.is_empty() {
                            return Err(CasterError::new(
                                ErrorCode::Internal,
                                format!("the merge into {} holds no managed block", path.display()),
                            ));
                        }
                        let merged = blocks.iter().fold(current, |text, (name, comment, body)| {
                            managed_block(&text, name, comment, body)
                        });
                        (merged.into_bytes(), action_for(&before, TxnAction::Merge))
                    }
                    WriteMode::JsonMerge => {
                        let fragment: Value = serde_json::from_slice(bytes).map_err(|_| {
                            CasterError::new(
                                ErrorCode::Internal,
                                format!("the JSON merge into {} is not JSON", path.display()),
                            )
                        })?;
                        let current = utf8(path, before.as_deref())?;
                        let (merged, mut found) = json_merge(&current, &fragment)
                            .map_err(|e| CasterError::new(e.code, format!("{}: {}", path.display(), e.message)))?;
                        let file = path.to_string_lossy().into_owned();
                        for e in &mut found {
                            e.file = file.clone();
                        }
                        edits = found;
                        (merged.into_bytes(), action_for(&before, TxnAction::JsonMerge))
                    }
                };
                let needs_exec = *exec && !is_exec(path);
                if before.as_deref() == Some(after.as_slice()) && !needs_exec {
                    return Ok(None);
                }
                Ok(Some(Prepared::File {
                    path: path.clone(),
                    action,
                    before,
                    after: Some(after),
                    exec: *exec,
                    edits,
                }))
            }
            Pending::Delete { path } => Ok(read_opt(path)?.map(|before| Prepared::File {
                path: path.clone(),
                action: TxnAction::Delete,
                before: Some(before),
                after: None,
                exec: false,
                edits: Vec::new(),
            })),
            Pending::GitConfig { file, key, value } => {
                check_key(key)?;
                let old = config_get(file, key, &self.git_env)?;
                if old == *value {
                    return Ok(None);
                }
                Ok(Some(Prepared::Git {
                    file: file.clone(),
                    key: key.clone(),
                    old,
                    new: value.clone(),
                }))
            }
        }
    }

    /// Applies every step, or none: the first failure undoes the steps already written.
    ///
    /// Fails with `TXN_CONFLICT` when a step cannot apply (or a file changed between its backup and its write),
    /// and with `TXN_FAILED` when a written file does not read back as written.
    pub fn apply(self) -> Result<TxnResult, CasterError> {
        let prepared = self.prepare_all()?;
        let dir = self.root.join(&self.id);
        fs::create_dir_all(&self.root).map_err(|e| err::io("cannot create", &self.root, &e))?;
        fs::create_dir(&dir).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                CasterError::new(ErrorCode::TxnConflict, format!("transaction {} exists", self.id))
            } else {
                err::io("cannot create", &dir, &e)
            }
        })?;
        let mut manifest = Manifest {
            v: MANIFEST_VERSION,
            id: self.id.clone(),
            label: self.label.clone(),
            created: Utc::now(),
            state: TxnState::Planned,
            steps: Vec::new(),
            confine: self.confine.iter().map(|r| r.to_string_lossy().into_owned()).collect(),
        };
        let journaled = (|| {
            for (n, p) in prepared.iter().enumerate() {
                manifest.steps.push(entry_of(n, p, &dir)?);
            }
            write_manifest(&dir, &manifest)
        })();
        if let Err(e) = journaled {
            // Nothing was applied yet: a journal without its backups is worth nothing.
            let _ = fs::remove_dir_all(&dir);
            return Err(e);
        }
        for (i, step) in prepared.iter().enumerate() {
            if let Err(e) = self.apply_step(step, &mut manifest.steps[i]) {
                for j in (0..=i).rev() {
                    if manifest.steps[j].applied {
                        // The failed step itself was written but did not read back: restore it regardless.
                        let _ = undo(&dir, &manifest.steps[j], j == i, &self.git_env);
                    }
                }
                manifest.state = TxnState::Failed;
                let _ = write_manifest(&dir, &manifest);
                return Err(e);
            }
        }
        manifest.state = TxnState::Applied;
        write_manifest(&dir, &manifest)?;
        let mut result = TxnResult::default();
        result.id = self.id.clone();
        result.applied = manifest.steps.iter().map(|s| slashed(Path::new(&s.path))).collect();
        result.json_edits = manifest.steps.iter().flat_map(|s| s.json_edits.clone()).collect();
        result.journal = slashed(&dir);
        Ok(result)
    }

    fn apply_step(&self, p: &Prepared, entry: &mut Entry) -> Result<(), CasterError> {
        match p {
            Prepared::File {
                path,
                before,
                after,
                exec,
                ..
            } => {
                let now = read_opt(path)?;
                if now != *before {
                    return Err(CasterError::new(
                        ErrorCode::TxnConflict,
                        format!("{} changed while the transaction ran", path.display()),
                    ));
                }
                match after {
                    Some(bytes) => {
                        entry.created_dirs = missing_dirs(path);
                        entry.applied = true;
                        atomic_write(path, bytes)?;
                        if *exec {
                            set_exec(path)?;
                        }
                    }
                    None => {
                        entry.applied = true;
                        fs::remove_file(path).map_err(|e| err::io("cannot delete", path, &e))?;
                    }
                }
                #[cfg(test)]
                if let Some(t) = self.tamper {
                    t(path);
                }
                let back = read_opt(path)?;
                if back.as_deref().map(sha256_hex) != entry.after_sha256 {
                    return Err(CasterError::new(
                        ErrorCode::TxnFailed,
                        format!("{} did not read back as written", path.display()),
                    ));
                }
                Ok(())
            }
            Prepared::Git { file, key, old, new } => {
                if config_get(file, key, &self.git_env)? != *old {
                    return Err(CasterError::new(
                        ErrorCode::TxnConflict,
                        format!("git config {key} changed while the transaction ran"),
                    ));
                }
                entry.applied = true;
                match new {
                    Some(v) => config_set(file, key, v, &self.git_env)?,
                    None => config_unset(file, key, &self.git_env)?,
                }
                if config_get(file, key, &self.git_env)? != *new {
                    return Err(CasterError::new(
                        ErrorCode::TxnFailed,
                        format!("git config {key} did not read back as written"),
                    ));
                }
                Ok(())
            }
        }
    }

    /// Restores a journaled transaction: each file goes back to its backup (or is deleted when the transaction
    /// created it), each git config key to its previous value.
    ///
    /// Nothing changes unless every step can be undone: a file changed since the transaction fails the whole
    /// rollback with `TXN_CONFLICT`, except a JSON-merged settings file, from which exactly the journaled entries
    /// are removed (while still present and unchanged). An unknown ID is `NOT_FOUND`.
    pub fn rollback(journal_root: &Path, id: &str) -> Result<TxnResult, CasterError> {
        Self::rollback_with_env(journal_root, id, &GitEnv::default())
    }

    /// [`Txn::rollback`] with an extra environment for the git config steps.
    pub fn rollback_with_env(journal_root: &Path, id: &str, env: &GitEnv) -> Result<TxnResult, CasterError> {
        let dir = journal_dir(journal_root, id)?;
        let mut manifest = read_manifest(&dir)?.ok_or_else(|| {
            CasterError::new(ErrorCode::NotFound, format!("no transaction {id}")).with_run("caster rollback --list")
        })?;
        if manifest.state == TxnState::RolledBack {
            return Err(CasterError::new(
                ErrorCode::TxnConflict,
                format!("transaction {id} is already rolled back"),
            ));
        }
        let roots: Vec<PathBuf> = manifest.confine.iter().map(PathBuf::from).collect();
        for s in &manifest.steps {
            if s.action != TxnAction::GitConfig {
                check_confined(&roots, Path::new(&s.path))?;
            }
        }
        let blocked: Vec<String> = manifest
            .steps
            .iter()
            .rev()
            .filter(|s| !can_undo(s, env))
            .map(|s| s.path.clone())
            .collect();
        if !blocked.is_empty() {
            return Err(CasterError::new(
                ErrorCode::TxnConflict,
                format!("changed since transaction {id}: {}", blocked.join(", ")),
            ));
        }
        for entry in manifest.steps.iter().rev() {
            undo(&dir, entry, false, env)?;
        }
        manifest.state = TxnState::RolledBack;
        write_manifest(&dir, &manifest)?;
        let mut result = TxnResult::default();
        result.id = manifest.id.clone();
        result.applied = manifest
            .steps
            .iter()
            .rev()
            .map(|s| slashed(Path::new(&s.path)))
            .collect();
        result.rolled_back = true;
        result.json_edits = manifest.steps.iter().flat_map(|s| s.json_edits.clone()).collect();
        result.journal = slashed(&dir);
        Ok(result)
    }

    /// The journaled transactions, newest first.
    pub fn list(journal_root: &Path) -> Vec<TxnSummary> {
        let Ok(rd) = fs::read_dir(journal_root) else {
            return Vec::new();
        };
        let mut all: Vec<TxnSummary> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| read_manifest(&e.path()).ok().flatten())
            .map(|m| {
                let mut s = TxnSummary::default();
                s.id = m.id;
                s.label = m.label;
                s.created = Some(m.created);
                s.state = m.state;
                s.paths = m.steps.len() as u32;
                s
            })
            .collect();
        all.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.id.cmp(&a.id)));
        all
    }

    /// Runs `f` on each written path before its readback (tests use it to simulate a failing disk).
    #[cfg(test)]
    pub(crate) fn tamper_after_write(&mut self, f: fn(&Path)) {
        self.tamper = Some(f);
    }
}

fn action_for(before: &Option<Vec<u8>>, existing: TxnAction) -> TxnAction {
    if before.is_some() { existing } else { TxnAction::Create }
}

/// A path as plans and results show it: with `/` on every OS (the journal's own manifest keeps native paths).
fn slashed(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn pending_target(p: &Pending) -> (String, TxnAction) {
    match p {
        Pending::Write { path, mode, .. } => (
            slashed(path),
            match mode {
                WriteMode::Create => TxnAction::Create,
                WriteMode::Replace => TxnAction::Replace,
                WriteMode::Merge => TxnAction::Merge,
                WriteMode::JsonMerge => TxnAction::JsonMerge,
            },
        ),
        Pending::Delete { path } => (slashed(path), TxnAction::Delete),
        Pending::GitConfig { file, .. } => (slashed(file), TxnAction::GitConfig),
    }
}

/// The plan step of a prepared step, with its unified diff.
fn step_of(p: &Prepared) -> TxnStep {
    let mut s = TxnStep::default();
    match p {
        Prepared::File {
            path,
            action,
            before,
            after,
            exec,
            ..
        } => {
            let shown = path.to_string_lossy().replace('\\', "/");
            s.path = shown.clone();
            s.action = *action;
            s.diff = if before == after && *exec {
                format!("--- a/{shown}\n+++ b/{shown}\nold mode 100644\nnew mode 100755\n")
            } else {
                file_diff(&shown, before.as_deref(), after.as_deref())
            };
        }
        Prepared::Git { file, key, old, new } => {
            let shown = file.to_string_lossy().replace('\\', "/");
            s.path = shown.clone();
            s.action = TxnAction::GitConfig;
            let mut d = format!("--- a/{shown}\n+++ b/{shown}\n@@ {key} @@\n");
            if let Some(o) = old {
                d.push_str(&format!("-{key} = {o}\n"));
            }
            if let Some(n) = new {
                d.push_str(&format!(
                    "+{key} = {n}
"
                ));
            }
            s.diff = d;
        }
    }
    s
}

fn file_diff(shown: &str, before: Option<&[u8]>, after: Option<&[u8]>) -> String {
    fn text(b: Option<&[u8]>) -> Result<Option<&str>, std::str::Utf8Error> {
        b.map(std::str::from_utf8).transpose()
    }
    let (Ok(old), Ok(new)) = (text(before), text(after)) else {
        return format!("Binary file {shown} differs\n");
    };
    let a = if before.is_some() {
        format!("a/{shown}")
    } else {
        "/dev/null".into()
    };
    let b = if after.is_some() {
        format!("b/{shown}")
    } else {
        "/dev/null".into()
    };
    similar::udiff::unified_diff(
        similar::Algorithm::Myers,
        old.unwrap_or(""),
        new.unwrap_or(""),
        3,
        Some((&a, &b)),
    )
}

/// The journal entry of a prepared step, writing its backup.
fn entry_of(n: usize, p: &Prepared, dir: &Path) -> Result<Entry, CasterError> {
    let mut e = Entry { n, ..Entry::default() };
    match p {
        Prepared::File {
            path,
            action,
            before,
            after,
            edits,
            ..
        } => {
            let abs = std::path::absolute(path).unwrap_or_else(|_| path.clone());
            e.action = *action;
            e.path = abs.to_string_lossy().into_owned();
            e.before_sha256 = before.as_deref().map(sha256_hex);
            e.after_sha256 = after.as_deref().map(sha256_hex);
            e.json_edits = edits.clone();
            if let Some(bytes) = before {
                let name = format!("{n}.orig");
                let backup = dir.join(&name);
                fs::write(&backup, bytes).map_err(|err| err::io("cannot back up to", &backup, &err))?;
                e.backup = Some(name);
                e.before_mode = mode_of(path);
            }
        }
        Prepared::Git { file, key, old, new } => {
            let abs = std::path::absolute(file).unwrap_or_else(|_| file.clone());
            e.action = TxnAction::GitConfig;
            e.path = abs.to_string_lossy().into_owned();
            e.key = Some(key.clone());
            e.old = old.clone();
            e.new = new.clone();
        }
    }
    Ok(e)
}

/// Whether a journaled step can be undone now (rollback's pre-check).
fn can_undo(e: &Entry, env: &GitEnv) -> bool {
    if e.action == TxnAction::GitConfig {
        let Some(key) = &e.key else {
            return false;
        };
        return match config_get(Path::new(&e.path), key, env) {
            Ok(cur) => cur == e.old || cur == e.new,
            Err(_) => false,
        };
    }
    let Ok(cur) = read_opt(Path::new(&e.path)) else {
        return false;
    };
    let sha = cur.as_deref().map(sha256_hex);
    if sha == e.before_sha256 || sha == e.after_sha256 {
        return true;
    }
    e.action == TxnAction::JsonMerge
        && cur
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .is_some_and(|t| json_unmerge(t, &e.json_edits).is_ok())
}

/// Undoes one journaled step. With `force`, a file that holds neither its old nor its new content is restored
/// anyway (the step that failed its readback).
fn undo(dir: &Path, e: &Entry, force: bool, env: &GitEnv) -> Result<(), CasterError> {
    if e.action == TxnAction::GitConfig {
        let Some(key) = &e.key else {
            return Ok(());
        };
        let file = Path::new(&e.path);
        let cur = config_get(file, key, env)?;
        if cur == e.old {
            return Ok(());
        }
        if !force && cur != e.new {
            return Err(CasterError::new(
                ErrorCode::TxnConflict,
                format!("git config {key} changed since the transaction"),
            ));
        }
        match &e.old {
            Some(v) => config_set(file, key, v, env)?,
            None => config_unset(file, key, env)?,
        }
        return Ok(());
    }
    let path = PathBuf::from(&e.path);
    let cur = read_opt(&path)?;
    let sha = cur.as_deref().map(sha256_hex);
    if sha == e.before_sha256 {
        remove_dirs(&e.created_dirs);
        return Ok(());
    }
    if !force && sha != e.after_sha256 {
        if e.action == TxnAction::JsonMerge
            && let Some(text) = cur.as_deref().and_then(|b| std::str::from_utf8(b).ok())
        {
            let out = json_unmerge(text, &e.json_edits)?;
            return atomic_write(&path, out.as_bytes());
        }
        return Err(CasterError::new(
            ErrorCode::TxnConflict,
            format!("{} changed since the transaction", path.display()),
        ));
    }
    match &e.backup {
        Some(name) => {
            let backup = dir.join(name);
            let bytes = fs::read(&backup).map_err(|err| err::io("cannot read backup", &backup, &err))?;
            if Some(sha256_hex(&bytes)) != e.before_sha256 {
                return Err(CasterError::new(
                    ErrorCode::TxnFailed,
                    format!("the backup of {} is damaged", path.display()),
                ));
            }
            atomic_write(&path, &bytes)?;
            if let Some(mode) = e.before_mode {
                set_mode(&path, mode)?;
            }
        }
        None => match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err::io("cannot delete", &path, &err)),
        },
    }
    remove_dirs(&e.created_dirs);
    if read_opt(&path)?.as_deref().map(sha256_hex) != e.before_sha256 {
        return Err(CasterError::new(
            ErrorCode::TxnFailed,
            format!("{} did not read back as restored", path.display()),
        ));
    }
    Ok(())
}

/// Refuses a path below one of `roots` when a directory between the root and the path, or the path itself, is a
/// symbolic link or a junction (`TXN_CONFLICT`). A path spelled differently from its root (a verbatim `\\?\`
/// prefix, another letter case, an 8.3 short name) is matched by [`below_root`], so it is checked all the same.
fn check_confined(roots: &[PathBuf], path: &Path) -> Result<(), CasterError> {
    for root in roots {
        let Some((base, rel)) = below_root(root, path) else {
            continue;
        };
        let mut at = base;
        for comp in rel.components() {
            at.push(comp);
            if fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink() || is_reparse_dir(&m)) {
                return Err(CasterError::new(
                    ErrorCode::TxnConflict,
                    format!(
                        "{} goes through the link {}; caster writes only real directories inside {}",
                        path.display(),
                        at.display(),
                        root.display()
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Where `path` enters `root`: the directory of `path`'s own spelling that is the root, and the rest of `path`
/// below it. The plain prefix is tried first; otherwise each ancestor of `path`, shallowest first, is compared
/// with the root by its canonical form. Only the ancestor is canonicalised, never the part below it, so a link
/// below the root still shows up in the rest; the shallowest match is the root's real place in the path.
fn below_root(root: &Path, path: &Path) -> Option<(PathBuf, PathBuf)> {
    if let Ok(rel) = path.strip_prefix(root) {
        return Some((root.to_path_buf(), rel.to_path_buf()));
    }
    let real_root = fs::canonicalize(root).ok()?;
    let abs = std::path::absolute(path).ok()?;
    let comps: Vec<std::path::Component<'_>> = abs.components().collect();
    let mut base = PathBuf::new();
    for (n, comp) in comps.iter().enumerate() {
        base.push(comp);
        // A drive or root alone is never the root (`C:` canonicalises to that drive's current directory).
        if matches!(comp, std::path::Component::Normal(_)) && fs::canonicalize(&base).is_ok_and(|b| b == real_root) {
            return Some((base, comps[n + 1..].iter().collect()));
        }
    }
    None
}

/// A directory that is a reparse point (a junction or a mount point) on Windows.
#[cfg(windows)]
fn is_reparse_dir(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_dir(_m: &fs::Metadata) -> bool {
    false
}

/// Removes directories a step created, deepest first, while they are empty.
fn remove_dirs(dirs: &[String]) {
    for d in dirs {
        let _ = fs::remove_dir(d);
    }
}

/// The ancestors of `path` that do not exist yet, deepest first.
fn missing_dirs(path: &Path) -> Vec<String> {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    abs.ancestors()
        .skip(1)
        .take_while(|d| !d.as_os_str().is_empty() && !d.exists())
        .map(|d| d.to_string_lossy().into_owned())
        .collect()
}

/// A file's bytes; `None` when it does not exist.
fn read_opt(path: &Path) -> Result<Option<Vec<u8>>, CasterError> {
    match fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err::io("cannot read", path, &e)),
    }
}

fn utf8(path: &Path, bytes: Option<&[u8]>) -> Result<String, CasterError> {
    match bytes {
        None => Ok(String::new()),
        Some(b) => String::from_utf8(b.to_vec())
            .map_err(|_| CasterError::new(ErrorCode::TxnConflict, format!("{} is not UTF-8 text", path.display()))),
    }
}

#[cfg(unix)]
fn mode_of(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).ok().map(|m| m.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn mode_of(_path: &Path) -> Option<u32> {
    None
}

#[cfg(unix)]
fn is_exec(path: &Path) -> bool {
    mode_of(path).is_some_and(|m| m & 0o111 == 0o111)
}

#[cfg(not(unix))]
fn is_exec(_path: &Path) -> bool {
    true
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), CasterError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|e| err::io("cannot chmod", path, &e))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<(), CasterError> {
    Ok(())
}

fn set_exec(path: &Path) -> Result<(), CasterError> {
    let mode = mode_of(path).unwrap_or(0o644);
    set_mode(path, mode | 0o111)
}

/// `<journal_root>/<id>`, refusing an ID that is not a plain name.
fn journal_dir(root: &Path, id: &str) -> Result<PathBuf, CasterError> {
    let plain = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain {
        return Err(CasterError::new(ErrorCode::NotFound, "no such transaction"));
    }
    Ok(root.join(id))
}

fn read_manifest(dir: &Path) -> Result<Option<Manifest>, CasterError> {
    let path = dir.join(MANIFEST);
    match fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|_| CasterError::new(ErrorCode::TxnFailed, format!("{} does not parse", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err::io("cannot read", &path, &e)),
    }
}

fn write_manifest(dir: &Path, m: &Manifest) -> Result<(), CasterError> {
    let mut bytes = serde_json::to_vec_pretty(m).expect("the manifest serialises");
    bytes.push(b'\n');
    atomic_write(&dir.join(MANIFEST), &bytes)
}

/// A git config key as `git config` accepts it: `section[.subsection].name`.
fn check_key(key: &str) -> Result<(), CasterError> {
    let ok = key.contains('.')
        && !key.starts_with(['-', '.'])
        && !key.ends_with('.')
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(CasterError::new(
            ErrorCode::Internal,
            format!("invalid git config key {key}"),
        ))
    }
}

/// Runs `git config --file <file> …` in the file's directory.
fn config_run(file: &Path, args: &[&str], env: &GitEnv) -> Result<crate::proc::Output, CasterError> {
    let dir = file
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut all: Vec<&OsStr> = vec![OsStr::new("config"), OsStr::new("--file"), file.as_os_str()];
    all.extend(args.iter().map(OsStr::new));
    git_exec(dir, env, &all, None, None)
}

/// The single value of a key; `None` when unset. Several values are a conflict (the step would hide them).
fn config_get(file: &Path, key: &str, env: &GitEnv) -> Result<Option<String>, CasterError> {
    let out = config_run(file, &["--get-all", key], env)?;
    match out.code {
        Some(0) => {
            let values: Vec<&str> = out.stdout.lines().collect();
            if values.len() > 1 {
                return Err(CasterError::new(
                    ErrorCode::TxnConflict,
                    format!("git config {key} has several values"),
                ));
            }
            Ok(values.first().map(|v| v.to_string()))
        }
        Some(1) => Ok(None),
        _ => Err(git_error(ErrorCode::GitFailed, &[OsStr::new("config")], &out)),
    }
}

fn config_set(file: &Path, key: &str, value: &str, env: &GitEnv) -> Result<(), CasterError> {
    let out = config_run(file, &[key, value], env)?;
    if out.success() {
        Ok(())
    } else {
        Err(git_error(ErrorCode::GitFailed, &[OsStr::new("config")], &out))
    }
}

fn config_unset(file: &Path, key: &str, env: &GitEnv) -> Result<(), CasterError> {
    let out = config_run(file, &["--unset", key], env)?;
    // 5: the key was not set.
    if out.success() || out.code == Some(5) {
        Ok(())
    } else {
        Err(git_error(ErrorCode::GitFailed, &[OsStr::new("config")], &out))
    }
}

#[cfg(test)]
mod tests;
