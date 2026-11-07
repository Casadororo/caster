//! The quota cache and history, `<data_local_dir>/caster/quota/{cache,history}.jsonl`: numbers only.

use caster_contracts::CasterError;
use caster_contracts::economy::{QuotaPoint, Usage};
use chrono::{DateTime, Utc};
use std::path::{Path, PathBuf};

/// The last good reading per provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaCache {
    _dir: PathBuf,
}

impl QuotaCache {
    pub fn new(_dir: PathBuf) -> Self {
        todo!("F2")
    }

    pub fn load(&self, _name: &str) -> Option<Usage> {
        todo!("F2")
    }

    /// Stores the reading and appends it to the history.
    pub fn store(&self, _name: &str, _u: &Usage) {
        todo!("F2")
    }
}

/// History points from `since` on.
pub fn history(_dir: &Path, _since: DateTime<Utc>) -> Vec<QuotaPoint> {
    todo!("F2")
}

/// A fresh reading (stored), or the cached one marked stale with the failure's fixed note.
pub fn read_or_cached(_fresh: Result<Usage, CasterError>, _c: &QuotaCache, _name: &str) -> Option<Usage> {
    todo!("F2")
}
