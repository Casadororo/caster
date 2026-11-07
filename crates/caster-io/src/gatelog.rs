//! `<git-common-dir>/caster/gate.log`: one line per gate result, in the same format the sh hook writes (§6.6).

use caster_contracts::CasterError;
use caster_contracts::flow::GateRecord;
use std::path::{Path, PathBuf};

pub fn path(_common_dir: &Path) -> PathBuf {
    todo!("F2")
}

/// `pass|fail <tree> <full|fast> <seconds> <iso-ts> <verify-sha8>`.
pub fn format(_r: &GateRecord) -> String {
    todo!("F2")
}

pub fn parse_line(_l: &str) -> Option<GateRecord> {
    todo!("F2")
}

/// The newest pass for this tree and verify digest.
pub fn find_pass(_common_dir: &Path, _tree: &str, _verify_sha8: &str) -> Option<GateRecord> {
    todo!("F2")
}

pub fn append(_common_dir: &Path, _r: &GateRecord) -> Result<(), CasterError> {
    todo!("F2")
}

/// The first 8 hex digits of the verify command's sha256.
pub fn verify_digest(_cmd: &str) -> String {
    todo!("F2")
}
