//! An agent's cost from its transcript, with usage deduplicated by message ID.

use caster_contracts::CasterError;
use caster_contracts::measure::AgentCost;
use std::path::Path;

pub fn agent_cost(_path: &Path) -> Result<AgentCost, CasterError> {
    todo!("F5")
}
