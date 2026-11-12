//! An agent's cost from its transcript, with usage deduplicated by message ID.
//!
//! Claude Code writes one transcript line per content block of an assistant message, and each line repeats the
//! message's `usage`; counting lines would count a message several times. Usage is therefore kept once per
//! `message.id` (the largest value of each field seen, since a streamed message's output count only grows).
//! Lines without a message ID count once each. Synthetic messages (`<synthetic>` models, API errors) carry no
//! real usage and are skipped.
//!
//! `cost_eq` weighs each token kind per model family (user config `[cost_weights.<family>]`, architecture §4.2):
//! the family is the longest configured key the model name contains (`opus` in `claude-opus-5-5`), else
//! `default`, else the list-price ratios of [`CostWeights::default`].

use crate::subagents::{agent_type_of, meta_path, read_meta};
use caster_contracts::economy::{CostWeights, TokenUsage};
use caster_contracts::measure::{AgentCost, ModelUsage};
use caster_contracts::{CasterError, ErrorCode};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// The cost with the default weights.
pub fn agent_cost(path: &Path) -> Result<AgentCost, CasterError> {
    agent_cost_with(path, &BTreeMap::new())
}

/// The cost with the user's weights per model family.
pub fn agent_cost_with(path: &Path, weights: &BTreeMap<String, CostWeights>) -> Result<AgentCost, CasterError> {
    let bytes = std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => CasterError::new(ErrorCode::NotFound, "no such transcript"),
        _ => CasterError::new(ErrorCode::Io, "the transcript could not be read"),
    })?;
    let lines = bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
        .filter_map(|l| serde_json::from_slice::<Value>(l).ok());
    let mut cost = cost_of_lines(lines, weights);
    cost.path = crate::util::display_path(path);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    if let Some(id) = stem.strip_prefix("agent-") {
        cost.agent_id = Some(id.to_string());
        let meta = read_meta(&meta_path(path));
        let t = agent_type_of(&meta);
        cost.agent_type = (!t.is_empty()).then_some(t);
    }
    Ok(cost)
}

/// The cost of transcript lines (no path, agent ID or type).
pub fn cost_of_lines(lines: impl IntoIterator<Item = Value>, weights: &BTreeMap<String, CostWeights>) -> AgentCost {
    // Message ID (or a line counter for lines without one) to (model, usage), in first-seen order.
    let mut order: Vec<String> = Vec::new();
    let mut seen: HashMap<String, (String, TokenUsage)> = HashMap::new();
    for (n, v) in lines.into_iter().enumerate() {
        if v["type"] != "assistant" || v["isApiErrorMessage"].as_bool().unwrap_or(false) {
            continue;
        }
        let msg = &v["message"];
        let model = msg["model"].as_str().unwrap_or("");
        if model.starts_with('<') || !msg["usage"].is_object() {
            continue;
        }
        let u = usage_of(&msg["usage"]);
        let key = msg["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("line {n}"), String::from);
        match seen.get_mut(&key) {
            Some((m, old)) => {
                old.input = old.input.max(u.input);
                old.cache_write = old.cache_write.max(u.cache_write);
                old.cache_read = old.cache_read.max(u.cache_read);
                old.output = old.output.max(u.output);
                if m.is_empty() {
                    *m = model.to_string();
                }
            }
            None => {
                order.push(key.clone());
                seen.insert(key, (model.to_string(), u));
            }
        }
    }
    let mut by_model: BTreeMap<String, TokenUsage> = BTreeMap::new();
    let mut total = TokenUsage::default();
    for key in &order {
        let (model, u) = &seen[key];
        total.add(u);
        by_model.entry(model.clone()).or_default().add(u);
    }
    let mut cost = AgentCost::default();
    cost.messages = u32::try_from(order.len()).unwrap_or(u32::MAX);
    cost.cost_eq = by_model.iter().map(|(m, u)| cost_eq(u, &weights_for(m, weights))).sum();
    cost.usage = total;
    cost.by_model = by_model
        .into_iter()
        .map(|(model, usage)| {
            let mut m = ModelUsage::default();
            m.model = model;
            m.usage = usage;
            m
        })
        .collect();
    cost
}

/// The token counts of a `usage` object.
pub fn usage_of(u: &Value) -> TokenUsage {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    TokenUsage::new(
        n("input_tokens"),
        n("cache_creation_input_tokens"),
        n("cache_read_input_tokens"),
        n("output_tokens"),
    )
}

/// `in * w.input + cw * w.cache_write + cr * w.cache_read + out * w.output`, in input-token units (the same
/// formula as caster-core's `economy::cost_eq`).
pub fn cost_eq(u: &TokenUsage, w: &CostWeights) -> f64 {
    u.input as f64 * w.input
        + u.cache_write as f64 * w.cache_write
        + u.cache_read as f64 * w.cache_read
        + u.output as f64 * w.output
}

/// The weights of a model: the longest configured family key its name contains, else `default`, else the
/// built-in defaults.
pub fn weights_for(model: &str, weights: &BTreeMap<String, CostWeights>) -> CostWeights {
    let lower = model.to_lowercase();
    weights
        .iter()
        .filter(|(k, _)| k.as_str() != "default" && !k.is_empty() && lower.contains(&k.to_lowercase()))
        .max_by_key(|(k, _)| k.len())
        .or_else(|| weights.get_key_value("default"))
        .map(|(_, w)| w.clone())
        .unwrap_or_default()
}

/// The model family of a model name: `opus`, `sonnet`, `haiku`, else the name itself (empty stays empty).
pub fn model_family(model: &str) -> String {
    let lower = model.to_lowercase();
    ["opus", "sonnet", "haiku"]
        .iter()
        .find(|f| lower.contains(*f))
        .map_or_else(|| model.to_string(), |f| (*f).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/transcripts")
            .join(name)
    }

    #[test]
    fn claude_cost_dedupes_usage_by_message_id() {
        let c = agent_cost(&fixture("lane.jsonl")).unwrap();
        // msg_01 appears on three lines (text, tool_use, tool_use) and counts once, with its largest output.
        assert_eq!(c.messages, 3);
        assert_eq!(c.usage, TokenUsage::new(30, 1200, 20_000, 450));
        assert_eq!(c.by_model.len(), 2);
        assert_eq!(c.by_model[0].model, "claude-opus-5-5");
        assert_eq!(c.by_model[0].usage, TokenUsage::new(20, 1000, 15_000, 400));
        assert_eq!(c.by_model[1].model, "claude-sonnet-5");
        assert!(c.path.ends_with("fixtures/transcripts/lane.jsonl"), "{}", c.path);
        assert_eq!(c.agent_id, None, "not a subagent file");
        let d = CostWeights::default();
        let expected = cost_eq(&c.by_model[0].usage, &d) + cost_eq(&c.by_model[1].usage, &d);
        assert!((c.cost_eq - expected).abs() < 1e-9);
    }

    #[test]
    fn claude_cost_weights_per_family() {
        let mut w = BTreeMap::new();
        let mut opus = CostWeights::default();
        opus.output = 10.0;
        w.insert("opus".to_string(), opus.clone());
        let mut def = CostWeights::default();
        def.output = 2.0;
        w.insert("default".to_string(), def.clone());
        assert_eq!(weights_for("claude-opus-5-5", &w), opus);
        assert_eq!(weights_for("claude-sonnet-5", &w), def);
        assert_eq!(weights_for("x", &BTreeMap::new()), CostWeights::default());
        let u = TokenUsage::new(100, 10, 1000, 10);
        assert!((cost_eq(&u, &CostWeights::default()) - (100.0 + 12.5 + 100.0 + 50.0)).abs() < 1e-9);
        assert_eq!(model_family("claude-opus-5-5"), "opus");
        assert_eq!(model_family("gpt-x"), "gpt-x");
    }

    #[test]
    fn claude_cost_reads_subagent_metadata_and_refuses_missing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("agent-a9.jsonl");
        std::fs::write(
            &f,
            r#"{"type":"assistant","message":{"id":"m1","model":"claude-haiku-5","usage":{"input_tokens":7,"output_tokens":3}}}
{"type":"assistant","isApiErrorMessage":true,"message":{"id":"m2","model":"<synthetic>","usage":{"input_tokens":0}}}
"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("agent-a9.meta.json"),
            r#"{"agentType":"caster:reviewer"}"#,
        )
        .unwrap();
        let c = agent_cost(&f).unwrap();
        assert_eq!(c.agent_id.as_deref(), Some("a9"));
        assert_eq!(c.agent_type.as_deref(), Some("caster:reviewer"));
        assert_eq!(c.messages, 1);
        assert_eq!(c.usage, TokenUsage::new(7, 0, 0, 3));
        let err = agent_cost(&tmp.path().join("none.jsonl")).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }
}
