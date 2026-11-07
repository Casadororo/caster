//! Reviews (`caster.review/1`): JSON extraction from a final message, the Markdown form, decisions and the
//! review packet prompt.

use crate::FormatError;
use caster_contracts::config::ReviewSection;
use caster_contracts::flow::ReviewPacket;
use caster_contracts::review::{Decision, Review};
use serde_json::Value;

pub fn from_json(_v: &Value) -> Result<Review, FormatError> {
    todo!("F3")
}

/// The review JSON object in a reviewer's final message, fenced or bare.
pub fn extract_json(_message: &str) -> Option<Value> {
    todo!("F3")
}

pub fn parse_md(_text: &str) -> Result<Review, FormatError> {
    todo!("F3")
}

/// The review in the origin layout, rendered for `paths.reviews`.
pub fn render_md(_r: &Review, _cfg: &ReviewSection) -> String {
    todo!("F3")
}

/// The numbers of the findings with no decision.
pub fn undecided(_r: &Review) -> Vec<u32> {
    todo!("F3")
}

pub fn decide(_r: &mut Review, _n: u32, _d: Decision) -> Result<(), FormatError> {
    todo!("F3")
}

/// The reviewer prompt of a packet: claims only.
pub fn packet_prompt(_p: &ReviewPacket) -> String {
    todo!("F3")
}
