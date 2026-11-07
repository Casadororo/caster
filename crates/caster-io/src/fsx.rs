//! Files: atomic writes, managed blocks, worktree roots, the JSON settings merge (§16) and transactions.

use caster_contracts::CasterError;
use caster_contracts::adopt::{JsonEdit, TxnPlan, TxnResult, TxnSummary};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Writes a temp file next to `p`, then renames it over `p`.
pub fn atomic_write(_p: &Path, _bytes: &[u8]) -> Result<(), CasterError> {
    todo!("F2")
}

/// `text` with the block `name` set to `body`, between `<comment> >>> caster <name>` and
/// `<comment> <<< caster <name>` markers; added at the end when absent.
pub fn managed_block(_text: &str, _name: &str, _comment: &str, _body: &str) -> String {
    todo!("F2")
}

/// Walks up from `cwd` to a directory holding a `.git` file or directory, without calling git.
pub fn worktree_root(_cwd: &Path) -> Option<PathBuf> {
    todo!("F2")
}

/// Merges a JSON fragment into a settings file's text and journals each edit. Refuses a file with comments, or
/// one that does not re-serialise identically.
pub fn json_merge(_text: &str, _fragment: &Value) -> Result<(String, Vec<JsonEdit>), CasterError> {
    todo!("F2")
}

/// Removes exactly the journaled edits.
pub fn json_unmerge(_text: &str, _edits: &[JsonEdit]) -> Result<String, CasterError> {
    todo!("F2")
}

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
#[derive(Debug)]
pub struct Txn {
    _journal: PathBuf,
}

impl Txn {
    pub fn begin(_journal_root: &Path, _label: &str) -> Result<Self, CasterError> {
        todo!("F2")
    }

    pub fn write(&mut self, _path: &Path, _bytes: Vec<u8>, _mode: WriteMode) -> &mut Self {
        todo!("F2")
    }

    /// The steps with unified diffs.
    pub fn plan(&self) -> TxnPlan {
        todo!("F2")
    }

    pub fn apply(self) -> Result<TxnResult, CasterError> {
        todo!("F2")
    }

    pub fn rollback(_journal_root: &Path, _id: &str) -> Result<TxnResult, CasterError> {
        todo!("F2")
    }

    pub fn list(_journal_root: &Path) -> Vec<TxnSummary> {
        todo!("F2")
    }
}
