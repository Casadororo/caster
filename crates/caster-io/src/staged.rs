//! The listing of a reviewer's evidence copy (docs/design/specialists.md §7.4): `@ops/engine/steps/<step>.evidence.json`,
//! which the engine writes when it stages the copy for review step `<step>` (`caster_engine::evidence`), hashes the
//! copy against before the review is recorded, and the review packet names the copy's files from
//! (`caster_merge::review::packet`). No agent writes it.

use crate::opsfs::steps_dir;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A review step's listing file beside its record: `steps/<step>.evidence.json`.
const LISTING_SUFFIX: &str = "evidence.json";

/// A review step's staged copy (`steps/<step>.evidence.json`): where it is and every file it holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Staged {
    /// `[engine] worktrees`, absolute: no link may lie below it on the way to the copy.
    pub root: String,
    /// The copy, `<root>/.evidence/<nonce>`.
    pub dir: String,
    /// The proof step whose receipt the copy holds the evidence of.
    pub receipt: String,
    /// The lane head that receipt measured, a full SHA: the review packet's commit must be it.
    pub lane_head: String,
    /// Every file of the copy, by its `/`-separated path.
    pub files: BTreeMap<String, StagedFile>,
}

/// One file of a copy as it was staged: its SHA-256 and its last write time, which a write changes even when the
/// bytes are put back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedFile {
    pub sha256: String,
    /// Nanoseconds since the Unix epoch; 0 when the file system gives none.
    pub modified_ns: u64,
}

/// Whether `step` is a step ID as one plain path component.
pub fn step_ok(step: &str) -> bool {
    !step.is_empty()
        && step.len() <= 200
        && step != "."
        && step != ".."
        && step
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The listing of review step `step`'s copy.
pub fn listing_path(ops: &Path, step: &str) -> PathBuf {
    steps_dir(ops).join(format!("{step}.{LISTING_SUFFIX}"))
}

/// The listing of review step `step`'s copy, when it has one that reads. A caller given a step ID from outside
/// checks it first ([`step_ok`]).
pub fn read_listing(ops: &Path, step: &str) -> Option<Staged> {
    std::fs::read(listing_path(ops, step))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_listing_reads_back_and_steps_are_plain() {
        let dir = tempfile::tempdir().unwrap();
        let ops = dir.path().join("ops");
        std::fs::create_dir_all(steps_dir(&ops)).unwrap();
        let s = Staged {
            lane_head: "a".repeat(40),
            ..Default::default()
        };
        std::fs::write(
            listing_path(&ops, "20260101-1-review-G1-S1"),
            serde_json::to_vec(&s).unwrap(),
        )
        .unwrap();
        assert_eq!(read_listing(&ops, "20260101-1-review-G1-S1"), Some(s));
        assert_eq!(read_listing(&ops, "20260101-2-review-G1-S1"), None);
        assert!(step_ok("20260101-1-review-G1-S1"));
        for bad in ["", ".", "..", "../steps/x", "a/b", "a b"] {
            assert!(!step_ok(bad), "{bad:?}");
        }
    }
}
