//! The ops dir: the exclusive lock on `<ops>/.lock` (2 s, then `LOCK_TIMEOUT`) and JSON state files written
//! atomically.

use caster_contracts::CasterError;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::Path;

/// The held ops-dir lock; released on drop.
#[derive(Debug)]
pub struct OpsLock {
    _file: Option<std::fs::File>,
}

pub fn lock(_ops_dir: &Path) -> Result<OpsLock, CasterError> {
    todo!("F2")
}

/// A JSON file's value; `None` when it is missing or does not parse.
pub fn read_json<T: DeserializeOwned>(_p: &Path) -> Option<T> {
    todo!("F2")
}

pub fn write_json<T: Serialize>(_p: &Path, _v: &T) -> Result<(), CasterError> {
    todo!("F2")
}
