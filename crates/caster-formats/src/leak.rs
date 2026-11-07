//! The leak lint (architecture §12.4): an executor sees no term of the primary side.

pub use caster_contracts::LEAK_TERMS as TERMS;
use caster_contracts::flow::LintFinding;

/// The static [`TERMS`] plus `extra`, matched case-insensitively.
pub fn scan(_text: &str, _extra: &[String]) -> Vec<LintFinding> {
    todo!("F3")
}
