//! The `smoke` stage: the harness end to end at no quota, the minimal stage A1 proves it with. It runs no agent
//! step, so it passes under `--scripted` against a `fake-agents` engine with an empty script.
//!
//! On a project the harness just made, it commits a one-file seed, adopts it (`init` with a gate that checks the
//! file, the caps of acceptance §3 written into `caster.toml`, `setup --plugin none` with the run's user config,
//! `adopt commit`), pushes it to the run's origin and attests that origin private (an owner act). It asks a
//! question with a default, as an agent would, holds all work (an owner act) and starts the engine (an owner act).
//! The poll then finds the question as a card and answers it from the table with its default (an owner act with
//! its card) while the engine ticks held and starts nothing. The checks read the outcome back: the engine held
//! with no step, the answer recorded, every owner act of the ledger under `{tty: {user: "caster-acceptance"}}`, the
//! plugin dir of the run's user config, and the caps of the trusted config. The engine stops when the invocation
//! ends.

use super::owner::OWNER_USER;
use super::report::ledger_acts;
use super::{Halt, Harness, Stage, missing_caps, record};
use caster_contracts::engine::EngineWord;
use caster_contracts::owner::AskList;
use serde_json::json;
use std::time::Duration;

/// The smoke project's ID.
pub const SMOKE_ID: &str = "smoke";

/// How long the engine has to tick held and the card to be answered.
const SETTLE: Duration = Duration::from_secs(120);

pub struct Smoke;

impl Stage for Smoke {
    fn id(&self) -> &'static str {
        "smoke"
    }

    fn run(&self, h: &mut Harness) -> Result<(), Halt> {
        if !h.adopted() {
            adopt(h)?;
        }
        let asked = h.op(
            "ask.add",
            json!({
                "title": "Smoke card",
                "question": "Does the harness answer a card with its default?",
                "options": ["a=Yes", "b=No"],
                "default": "a",
            }),
        )?;
        let n = asked["n"].as_u64().unwrap_or_default();
        let state: caster_contracts::state::OwnerState = h.read("owner.state", json!({}))?;
        if !state.hold.active {
            h.act("stage", "hold", json!({"reason": "the smoke stage starts no work"}))?;
        }
        h.ensure_engine()?;
        let p = h.wait_until("the engine ticks held and the card is answered", SETTLE, |p| {
            p.status.live
                && p.status.state == EngineWord::Held
                && p.status.last_tick.is_some()
                && !p.questions.iter().any(|q| u64::from(q.n) == n)
        })?;
        h.check(
            "the engine runs held",
            p.status.live && p.status.state == EngineWord::Held,
            format!(
                "engine {} (pid {}), last tick {}",
                p.status.state.as_str(),
                p.status.pid.unwrap_or_default(),
                p.status.last_tick.map(|t| t.to_rfc3339()).unwrap_or_default()
            ),
        );
        h.check(
            "a held engine starts nothing",
            p.status.steps.is_empty(),
            format!("{} step records", p.status.steps.len()),
        );
        let asks: AskList = h.read("ask.list", json!({"limit": 100}))?;
        let answer = asks
            .questions
            .iter()
            .find(|q| u64::from(q.n) == n)
            .and_then(|q| q.answer.clone())
            .unwrap_or_default();
        let card = format!("question Q{n} (Smoke card)");
        let acted = h.rec.act.iter().any(|a| a.card == card && a.op == "ask.answer" && a.ok);
        h.check(
            "the card is answered from the table with its default",
            answer.trim() == "a" && acted,
            format!("Q{n} answered {answer:?}; act recorded with its card: {acted}"),
        );
        let (acts, by_harness) = ledger_acts(&h.ledger()?);
        let all = u32::try_from(acts.len()).unwrap_or(u32::MAX);
        h.check(
            "every owner act is the harness's",
            all >= 3 && by_harness == all,
            format!(
                "{all} owner acts in the ledger, {by_harness} under {{tty: {{user: {OWNER_USER}}}}}: {}",
                acts.iter().map(|a| a.1.as_str()).collect::<Vec<_>>().join(", ")
            ),
        );
        let ctx = h.owner.ctx()?;
        let plugin = h.dir.join("plugin");
        let plugin_ok = ctx.user.claude.plugin_dir == record::fwd(&plugin)
            && plugin.join(".claude-plugin").join("plugin.json").is_file()
            && plugin.join("hooks").join("hooks.json").is_file();
        h.check(
            "the steps load the materialised plugin with --plugin-dir",
            plugin_ok,
            format!("[claude] plugin_dir = {}", ctx.user.claude.plugin_dir),
        );
        let missing = missing_caps(&ctx.project()?.config);
        h.check(
            "the trusted config holds the caps",
            missing.is_empty(),
            if missing.is_empty() {
                "max_agents 2, every role on sonnet, the turn and time caps, stall_min 5".to_string()
            } else {
                missing.join("; ")
            },
        );
        Ok(())
    }
}

/// The seed, adopted: one file, a gate that checks it, the caps, the run's machine side, the adoption commit, the
/// origin attested private.
fn adopt(h: &mut Harness) -> Result<(), Halt> {
    h.write(
        "README.md",
        "# Acceptance smoke\n\nA throw-away project the acceptance harness made.\n",
    )?;
    h.git(&["add", "--", "README.md"])?;
    h.git(&["commit", "-q", "-m", "seed"])?;
    h.op(
        "init",
        json!({"preset": "generic", "id": SMOKE_ID, "verify": "test -f README.md"}),
    )?;
    h.apply_caps()?;
    let path = h.project().join("caster.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| Halt::failed(format!("caster.toml: {e}")))?;
    let text = text.replace("require_private = \"verify\"", "require_private = \"attest\"");
    std::fs::write(&path, text).map_err(|e| Halt::failed(format!("caster.toml: {e}")))?;
    h.op("setup", json!({"plugin": "none"}))?;
    h.op("adopt.commit", json!({}))?;
    h.git(&["push", "-q", "origin", "main"])?;
    h.act("stage", "attest-private", json!({"remote": "origin"}))?;
    Ok(())
}
