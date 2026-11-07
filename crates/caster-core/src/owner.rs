//! Owner state from the ledger, and owner-act recognition in prompts (architecture §10.5).

use caster_contracts::config::OwnerSection;
use caster_contracts::ledger::{LedgerLine, OwnerAct};
use caster_contracts::locale::Locale;
use caster_contracts::state::HoldState;

pub fn hold_state(_events: &[LedgerLine]) -> HoldState {
    todo!("F1")
}

/// Whether an owner gate is signed off.
pub fn signed_off(_events: &[LedgerLine], _gate: &str) -> bool {
    todo!("F1")
}

/// Whether an `allow_protected` act covers this slice and these paths (§8.3 `merge stage`).
pub fn allowed_protected(_events: &[LedgerLine], _id: &str, _paths: &[String]) -> bool {
    todo!("F1")
}

/// Whether an `attest_private` act covers this exact remote URL (§8.3 `push`).
pub fn attested_private(_events: &[LedgerLine], _remote_url: &str) -> bool {
    todo!("F1")
}

/// The owner act a trimmed prompt is, when it matches one exactly.
pub fn match_owner_act(_prompt: &str, _loc: &Locale, _extra: &OwnerSection) -> Option<OwnerAct> {
    todo!("F1")
}
