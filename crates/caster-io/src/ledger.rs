//! The append-only ledger, `<ops>/ledger.jsonl` (architecture §6.5): locked appends of 4 KiB or less, reads,
//! offsets and rotation.

use caster_contracts::CasterError;
use caster_contracts::ledger::{Event, LedgerLine, Source};
use chrono::{DateTime, Utc};
use std::path::{Path, PathBuf};

/// Which lines a read returns. The default returns every line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Filter {
    /// Only these kinds (`Event::kind`), when not empty.
    pub kinds: Vec<String>,
    /// Only lines about this slice ID.
    pub id: Option<String>,
    pub since: Option<DateTime<Utc>>,
    /// At most this many lines, the newest kept.
    pub limit: Option<usize>,
}

/// A project's ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ledger {
    _ops_dir: PathBuf,
}

impl Ledger {
    pub fn open(_ops_dir: &Path) -> Result<Self, CasterError> {
        todo!("F2")
    }

    /// Appends one line under the ops-dir lock, stamped with the current version and time.
    pub fn append(&self, _ev: Event, _src: Source) -> Result<(), CasterError> {
        todo!("F2")
    }

    pub fn read(&self, _f: &Filter) -> Result<Vec<LedgerLine>, CasterError> {
        todo!("F2")
    }

    /// The lines from a byte offset on, and the offset after them.
    pub fn read_from(&self, _offset: u64) -> Result<(Vec<LedgerLine>, u64), CasterError> {
        todo!("F2")
    }
}
