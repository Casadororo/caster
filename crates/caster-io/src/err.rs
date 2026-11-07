//! Error helpers shared by the modules: fixed messages plus non-secret values (architecture §6.2).

use caster_contracts::{CasterError, ErrorCode};
use std::path::Path;

/// An `IO` error naming what failed and on which path.
pub(crate) fn io(what: &str, path: &Path, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("{what} {}: {}", path.display(), kind(e)))
}

/// A short, stable description of an I/O error.
pub(crate) fn kind(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::NotFound => "not found".into(),
        K::PermissionDenied => "permission denied".into(),
        K::AlreadyExists => "already exists".into(),
        K::InvalidData => "invalid data".into(),
        K::TimedOut => "timed out".into(),
        K::WouldBlock => "would block".into(),
        _ => match e.raw_os_error() {
            Some(code) => format!("os error {code}"),
            None => "error".into(),
        },
    }
}

/// The lowercase hex sha256 of some bytes.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}
