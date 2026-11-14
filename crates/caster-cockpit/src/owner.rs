//! The owner keys (architecture §10.5, §14, R-SEND-01).
//!
//! Three keys put the text of an owner act into the orchestrator's input, after a y/n, without pressing Enter: `g`
//! the go word, `a` an answer `Q<n>: <answer>`, `s` a sign-off `signoff <gate>`. The owner sends it with Enter, and
//! the UserPromptSubmit hook records the act with provenance `user_prompt`. The cockpit never sends anything itself.
//!
//! One key writes an act directly: `H` appends a hold to the project's ledger with provenance `cockpit_key`.
//!
//! Every owner key is refused when the cockpit's own environment carries an agent marker (`CLAUDECODE`,
//! `CASTER_AGENT_SHELL`, `CASTER_SANDBOX`, an executor's sandbox variable): then it was not started by the owner in
//! their own terminal.

use crate::config::Config;
use caster_contracts::ledger::{ActKind, CockpitKeyProvenance, Event, OwnerAct, Provenance, Source};
use chrono::{DateTime, Utc};

/// The text `g` pastes: the project's go word.
pub fn go_text(cfg: &Config) -> String {
    cfg.go_word.clone()
}

/// The text `s` pastes for an owner gate: `signoff <gate>`, when the gate is one token the hook reads as a gate.
pub fn signoff_text(gate: &str) -> Option<String> {
    let gate = gate.trim();
    let token = !gate.is_empty() && !gate.chars().any(|c| c.is_whitespace() || c.is_control());
    token.then(|| format!("signoff {gate}"))
}

/// The text `a` pastes: `Q<n>: <answer>`, the answer's lines joined (a paste is one line).
pub fn answer_text(n: u32, answer: &str) -> Option<String> {
    let one: Vec<&str> = answer
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    (!one.is_empty()).then(|| format!("Q{n}: {}", one.join(" ")))
}

/// `H`: appends a hold to the project's ledger with provenance `cockpit_key`, and returns the act written. Refused
/// under agent markers, outside a project, and when the reason matches a secret pattern (R-SECRET-01).
pub fn write_hold(cfg: &Config, now: DateTime<Utc>, reason: Option<&str>) -> Result<OwnerAct, String> {
    if let Some(r) = cfg.owner_refusal() {
        return Err(r);
    }
    if cfg.ops_dir.as_os_str().is_empty() {
        return Err("no project here: a hold needs the project's ops dir".into());
    }
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    if let Some(r) = reason {
        caster_formats::secrets::guard(r).map_err(|e| format!("hold not written: {}", e.message))?;
    }
    let mut act = OwnerAct::default();
    act.act = ActKind::Hold;
    act.reason = reason.map(str::to_string);
    act.provenance = Some(Provenance::CockpitKey(CockpitKeyProvenance::default()));
    caster_io::ledger::Ledger::open(&cfg.ops_dir)
        .and_then(|l| l.append_at(now, Event::OwnerAct(act.clone()), Source::cockpit()))
        .map_err(|e| format!("hold not written: {}", e.message))?;
    Ok(act)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_io::ledger::{Filter, Ledger};
    use chrono::TimeZone;

    fn cfg_in(ops: &std::path::Path) -> Config {
        Config {
            ops_dir: ops.to_path_buf(),
            ..Config::default()
        }
    }

    #[test]
    fn cockpit_hold_key_writes_a_cockpit_key_act() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path().join("ops");
        let now = Utc.with_ymd_and_hms(2026, 11, 1, 12, 0, 0).unwrap();
        let act = write_hold(&cfg_in(&ops), now, Some("  lunch  ")).expect("written");
        assert_eq!(act.reason.as_deref(), Some("lunch"));
        let lines = Ledger::open(&ops).unwrap().read(&Filter::default()).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].src, Source::cockpit());
        assert_eq!(lines[0].ts, now);
        let Event::OwnerAct(a) = &lines[0].event else {
            panic!("an owner act: {:?}", lines[0].event)
        };
        assert_eq!(
            a.provenance,
            Some(Provenance::CockpitKey(CockpitKeyProvenance::default()))
        );
        let raw = std::fs::read_to_string(ops.join("ledger.jsonl")).unwrap();
        assert!(raw.contains(r#""provenance":{"cockpit_key":{}}"#), "{raw}");
        let hold = caster_core::owner::hold_state(&lines);
        assert!(hold.active, "the state reads it as the owner's hold");
        assert_eq!(hold.since, Some(now));
        assert_eq!(hold.reason.as_deref(), Some("lunch"));
    }

    #[test]
    fn cockpit_hold_key_is_refused_under_agent_markers() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path().join("ops");
        let mut cfg = cfg_in(&ops);
        cfg.agent_markers = vec!["CASTER_AGENT_SHELL".into()];
        let err = write_hold(&cfg, Utc::now(), None).unwrap_err();
        assert!(err.contains("agent markers"), "{err}");
        assert!(!ops.join("ledger.jsonl").exists(), "nothing written");
        let err = write_hold(&Config::default(), Utc::now(), None).unwrap_err();
        assert!(err.contains("no project"), "{err}");
        let secret = format!("-----BEGIN {} KEY-----", "PRIVATE");
        let err = write_hold(&cfg_in(&ops), Utc::now(), Some(&secret)).unwrap_err();
        assert!(err.contains("private key") && !err.contains("BEGIN"), "{err}");
        assert!(!ops.join("ledger.jsonl").exists(), "nothing written");
    }

    #[test]
    fn cockpit_owner_texts_are_owner_acts() {
        let loc = caster_core::locale::preset("en");
        let extra = Default::default();
        let read = |t: &str| caster_core::owner::match_owner_act(t, &loc, &extra);
        let go = read(&go_text(&Config::default())).expect("the go word is an act");
        assert_eq!(go.act, ActKind::Go);
        let s = read(&signoff_text("milestone-1").unwrap()).expect("a sign-off");
        assert_eq!((s.act, s.gate.as_deref()), (ActKind::Signoff, Some("milestone-1")));
        assert_eq!(signoff_text("two words"), None, "a gate is one token");
        let a = read(&answer_text(3, "b\nbecause it is simpler").unwrap()).expect("an answer");
        assert_eq!((a.act, a.question), (ActKind::Answer, Some(3)));
        assert_eq!(a.answer.as_deref(), Some("b because it is simpler"));
        assert_eq!(answer_text(3, " \n "), None);
    }
}
