//! The append-only `DECISIONS.md`.

use caster_contracts::owner::DecisionEntry;

pub fn append(_text: &str, _e: &DecisionEntry) -> String {
    todo!("F3")
}

pub fn parse(_text: &str) -> Vec<DecisionEntry> {
    todo!("F3")
}

/// Whether `new` only appends to `old`.
pub fn is_append_only(_old: &str, _new: &str) -> bool {
    todo!("F3")
}
