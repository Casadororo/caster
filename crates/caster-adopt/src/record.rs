//! What `init` and `setup` added, recorded so that `uninstall` removes exactly that (architecture §16).
//!
//! A transaction's journal restores files to their earlier bytes, which is what `rollback` needs. `uninstall`
//! needs something else: it must remove the additions while keeping whatever the project did since (a STATUS
//! line, an edited AGENTS.md, a new settings entry). So after each `init` and `setup`, adopt writes a record next
//! to the journal: `<journal root>/../adopt/<label>-<id>.json`, one entry per added file, managed block, JSON
//! edit, git config key, user config entry and plugin call.

use caster_contracts::adopt::{JsonEdit, Scope, TxnAction};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx::atomic_write;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The record format's version.
pub(crate) const RECORD_VERSION: u32 = 1;

/// One `init` or `setup`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Record {
    pub v: u32,
    /// The record's ID: the transaction's when one applied, else a time stamp.
    pub id: String,
    /// The transaction that applied the steps, if any.
    pub txn: Option<String>,
    /// `init` or `setup`.
    pub label: String,
    pub created: Option<DateTime<Utc>>,
    /// The project ID.
    pub project: String,
    /// The project's main root.
    pub root: String,
    pub steps: Vec<RecStep>,
    /// The plugin calls `setup` made.
    pub plugin: Option<PluginRec>,
}

/// One addition.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RecStep {
    /// The absolute path written (the config file for a git config key).
    pub path: String,
    pub action: TxnAction,
    /// The file did not exist before.
    pub created: bool,
    /// The file's sha256 right after the step.
    pub after_sha256: Option<String>,
    /// The managed blocks a merge added: `(name, comment)`.
    pub blocks: Vec<(String, String)>,
    /// The JSON settings entries a merge added.
    pub json_edits: Vec<JsonEdit>,
    /// A git config key, its value before and the value set.
    pub key: Option<String>,
    pub old: Option<String>,
    pub new: Option<String>,
    /// A `[projects.<id>]` entry added to the user config.
    pub project_entry: Option<String>,
    /// The `repo` value written in that entry.
    pub project_repo: Option<String>,
}

/// The plugin calls of one `setup`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PluginRec {
    /// `local` or `github`.
    pub mode: String,
    /// The marketplace setup added (its name), when it added one.
    pub marketplace: Option<String>,
    /// The plugin installed, as `<name>@<marketplace>`.
    pub plugin: Option<String>,
    pub scope: Scope,
    /// The directory the install ran in.
    pub cwd: String,
}

/// A git config key `uninstall` unsets after its transaction: the config file, the key and the value it holds.
// CR: caster-io::fsx::Txn::git_config_unset — kept beside the consumed records so that `rollback` of the
// uninstall sets the key again; a journaled unset makes this file unnecessary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Unset {
    pub file: String,
    pub key: String,
    pub value: String,
}

/// What an uninstall does after its transaction applies: the git config keys it unsets and the records it
/// consumes. Written with `pending` before the transaction applies, and again without it once both are done, so
/// an uninstall cut in between is finished by the next `uninstall` or `init` (see [`crate::uninstall`]).
// CR: caster-io::fsx::Txn::git_config_unset — with the unsets journaled in the transaction, only the records
// would be left to move after it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Unsets {
    /// The transaction may have applied without the steps after it.
    pub pending: bool,
    pub keys: Vec<Unset>,
    /// The file names, in the records directory, of the records the uninstall consumes.
    pub records: Vec<String>,
}

/// The file of an uninstall's unset keys, in its stash directory.
const UNSETS_FILE: &str = "unset.json";

/// Where an uninstall keeps the records it consumed: `adopt/uninstalled/<txn>/`.
pub(crate) fn stash_dir(dir: &Path, txn: &str) -> PathBuf {
    dir.join("uninstalled").join(txn)
}

/// Writes an uninstall's unset keys into its stash directory. A finished uninstall without keys leaves no file.
pub(crate) fn write_unsets(stash: &Path, unsets: &Unsets) -> Result<(), CasterError> {
    if !unsets.pending && unsets.keys.is_empty() {
        return remove_unsets(stash);
    }
    let mut bytes = serde_json::to_vec_pretty(unsets)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the unset keys do not serialise"))?;
    bytes.push(b'\n');
    atomic_write(&stash.join(UNSETS_FILE), &bytes)
}

/// An uninstall's unset keys, from its stash directory.
pub(crate) fn read_unsets(stash: &Path) -> Unsets {
    std::fs::read(stash.join(UNSETS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The uninstalls of a records directory that did not finish, oldest first: `(transaction, stash dir, unsets)`.
pub(crate) fn pending(dir: &Path) -> Vec<(String, PathBuf, Unsets)> {
    let Ok(rd) = std::fs::read_dir(dir.join("uninstalled")) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf, Unsets)> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter_map(|p| {
            let txn = p.file_name()?.to_str()?.to_string();
            let u = read_unsets(&p);
            u.pending.then_some((txn, p, u))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Removes the unset keys' file from a stash directory; a missing one is no error.
pub(crate) fn remove_unsets(stash: &Path) -> Result<(), CasterError> {
    remove(&stash.join(UNSETS_FILE))
}

/// The records directory beside a journal root (`<ops>/txn` gives `<ops>/adopt`).
pub(crate) fn dir_of(journal_root: &Path) -> PathBuf {
    journal_root
        .parent()
        .map(|p| p.join("adopt"))
        .unwrap_or_else(|| journal_root.join("adopt"))
}

fn file_of(dir: &Path, label: &str, id: &str) -> PathBuf {
    dir.join(format!("{label}-{id}.json"))
}

/// Writes a record.
pub(crate) fn write(dir: &Path, rec: &Record) -> Result<(), CasterError> {
    let mut bytes = serde_json::to_vec_pretty(rec)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the adopt record does not serialise"))?;
    bytes.push(b'\n');
    atomic_write(&file_of(dir, &rec.label, &rec.id), &bytes)
}

/// Every record of a label in a directory, newest first. Unreadable files are skipped.
pub(crate) fn read_all(dir: &Path, label: &str) -> Vec<(PathBuf, Record)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let prefix = format!("{label}-");
    let mut out: Vec<(PathBuf, Record)> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".json"))
        })
        .filter_map(|p| {
            let bytes = std::fs::read(&p).ok()?;
            let rec: Record = serde_json::from_slice(&bytes).ok()?;
            (rec.label == label).then_some((p, rec))
        })
        .collect();
    out.sort_by(|a, b| b.1.created.cmp(&a.1.created).then_with(|| b.1.id.cmp(&a.1.id)));
    out
}

/// The record of a transaction, by its ID, under any label.
pub(crate) fn find_txn(dir: &Path, txn: &str) -> Option<(PathBuf, Record)> {
    ["init", "setup", "uninstall"]
        .iter()
        .flat_map(|l| read_all(dir, l))
        .find(|(_, r)| r.txn.as_deref() == Some(txn))
}

/// Removes a record file; a missing one is no error.
pub(crate) fn remove(path: &Path) -> Result<(), CasterError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot remove {}: {}", path.display(), e.kind()),
        )),
    }
}

/// A record ID for a record without a transaction.
pub(crate) fn stamp_id(now: DateTime<Utc>) -> String {
    format!("{}-norm", now.format("%Y%m%d-%H%M%S%3f"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_records_round_trip_newest_first() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = dir_of(&tmp.path().join("txn"));
        assert_eq!(dir, tmp.path().join("adopt"));
        for (i, id) in ["a", "b"].iter().enumerate() {
            let r = Record {
                v: RECORD_VERSION,
                id: (*id).to_string(),
                txn: Some(format!("t{id}")),
                label: "init".into(),
                created: Some(DateTime::<Utc>::from_timestamp(1_000 + i as i64, 0).unwrap()),
                ..Record::default()
            };
            write(&dir, &r).unwrap();
        }
        let all = read_all(&dir, "init");
        assert_eq!(all.iter().map(|(_, r)| r.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert!(read_all(&dir, "setup").is_empty());
        let (path, found) = find_txn(&dir, "ta").unwrap();
        assert_eq!(found.id, "a");
        remove(&path).unwrap();
        remove(&path).unwrap();
        assert_eq!(read_all(&dir, "init").len(), 1);
    }

    #[test]
    fn adopt_unset_keys_round_trip_in_the_stash() {
        let tmp = tempfile::tempdir().unwrap();
        let stash = stash_dir(tmp.path(), "t1");
        assert_eq!(stash, tmp.path().join("uninstalled").join("t1"));
        write_unsets(&stash, &Unsets::default()).unwrap();
        assert!(!stash.exists(), "a finished uninstall without keys leaves no file");
        let u = Unset {
            file: "/r/.git/config".into(),
            key: "core.hooksPath".into(),
            value: ".caster/hooks".into(),
        };
        let mut unsets = Unsets {
            pending: true,
            keys: vec![u],
            records: vec!["init-t0.json".into()],
        };
        write_unsets(&stash, &unsets).unwrap();
        assert_eq!(read_unsets(&stash), unsets);
        let found = pending(tmp.path());
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0.as_str(), &found[0].1, &found[0].2), ("t1", &stash, &unsets));
        unsets.pending = false;
        write_unsets(&stash, &unsets).unwrap();
        assert!(pending(tmp.path()).is_empty(), "a finished uninstall is not pending");
        assert_eq!(read_unsets(&stash), unsets, "its keys stay for rollback");
        remove_unsets(&stash).unwrap();
        remove_unsets(&stash).unwrap();
        assert_eq!(read_unsets(&stash), Unsets::default());
    }
}
