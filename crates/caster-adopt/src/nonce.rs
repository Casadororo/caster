//! Nonces for the engine's start and step tokens.

use caster_contracts::{CasterError, ErrorCode};
use chrono::{DateTime, Utc};

/// A fresh nonce: 32 hex digits from the operating system's CSPRNG. Nothing a model could read or predict.
pub fn try_nonce() -> Result<String, CasterError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| {
        CasterError::new(
            ErrorCode::Internal,
            "the operating system gave no random bytes for an engine token",
        )
    })?;
    Ok(hex::encode(bytes))
}

/// [`try_nonce`] for callers with no error channel.
///
/// # Panics
///
/// When the operating system's random source fails: a predictable nonce would be worse than none.
pub fn new_nonce(_now: DateTime<Utc>) -> String {
    try_nonce().expect("the operating system's random source failed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_nonces_differ_and_are_hex() {
        let now = Utc::now();
        let a = new_nonce(now);
        let b = new_nonce(now);
        assert_ne!(a, b);
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
