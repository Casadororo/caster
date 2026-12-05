//! FCT001: the Claude Code facts of architecture §20 that are not verified yet. Each ships with its fallback
//! active; `cargo xtask real --owner-go`, an agent-run real session that spends quota, confirms the `live` ones
//! locally.
//!
//! The verdicts come from the facts files embedded at build time (`fixtures/claude-code-facts.toml` and the
//! per-slice files under `fixtures/claude-code-facts/`), keyed by fact ID with a `status` of `verified`,
//! `unverified` or `failed`; the record checked latest wins. A fact of the table below that no file records counts
//! as unverified.

use super::{Shared, pass, warn};
use caster_contracts::adopt::CheckResult;
use caster_op::Ctx;
use std::collections::BTreeMap;

include!(concat!(env!("OUT_DIR"), "/facts.rs"));

/// The facts of architecture §20: ID, fact, method, fallback.
pub(crate) const FACTS: &[(&str, &str, &str, &str)] = &[
    (
        "V1",
        "exec-form hooks and MCP servers resolve caster on PATH on Windows",
        "live",
        "setup writes the absolute path of the binary (local mode)",
    ),
    (
        "V2",
        "skills: in plugin agents takes bare names",
        "live",
        "the contracts are inlined in the agent bodies",
    ),
    (
        "V3",
        "the onFailure values for blocking and non-blocking",
        "docs",
        "the field is omitted; handlers always exit 0",
    ),
    (
        "V4",
        "CLAUDE_ENV_FILE is available to plugin SessionStart hooks",
        "live",
        "the policy rules R-OWN-01 and R-CLAUDE-01 plus the CLAUDECODE marker",
    ),
    (
        "V5",
        "how print and SDK sessions are identified",
        "live",
        "a session not registered as orchestrator and not started interactively is not the owner",
    ),
    (
        "V6",
        "the wrapper text of relayed cross-session messages",
        "live",
        "a conservative relay-marker list; owner acts need the exact short forms",
    ),
    (
        "V7",
        "claude agents --json fields, and a name flag for claude --bg",
        "cli-readonly",
        "the jobs/*/state.json fallback; no name",
    ),
    (
        "V8",
        "the Claude credential location per OS",
        "docs",
        "quota shows unknown",
    ),
    (
        "V9",
        "effort and isolation in plugin agent frontmatter",
        "docs",
        "model only; isolation passed by the orchestrator",
    ),
    (
        "V10",
        "SubagentStart/Stop matcher semantics",
        "docs",
        "an unfiltered matcher; the handler filters",
    ),
    (
        "V11",
        "the agent_type of plugin subagents, and whether SubagentStart carries the prompt",
        "live",
        "the lane's first command, caster lane setup --id <ID>, records its ID",
    ),
    (
        "V12",
        "whether the environment of claude --bg reaches hooks, and UserPromptSubmit for the first --bg prompt",
        "live",
        "the nonce in the /caster:orchestrate <nonce> prompt",
    ),
    (
        "V13",
        "whether hooks fire for Workflow-internal agents",
        "live",
        "the workflow render preamble; workflow lanes are not hook-guarded until this is verified",
    ),
    (
        "V14",
        "whether a gate detached by gate run --detach survives the Bash tool call on Windows",
        "live",
        "the resumable foreground gate with gate wait",
    ),
    (
        "V15",
        "whether StopFailure fires for subagent usage cuts",
        "live",
        "recover infers cuts from idle lanes without reports",
    ),
    (
        "V16",
        "what Claude Code does when a hook command cannot start",
        "live",
        "PreToolUse uses the blocking value; HK001 checks the commands resolve",
    ),
    (
        "V17",
        "whether a changed plugin version alone refreshes a local-marketplace plugin",
        "live",
        "uninstall and reinstall on a tree-hash change",
    ),
];

/// One recorded verdict.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Recorded {
    pub status: String,
    pub fact: String,
    pub fallback: String,
    /// When the verdict was checked (an ISO date), empty when its record names none.
    pub checked: String,
}

/// The verdicts of the given facts files, by fact ID. The record checked latest (`checked`, an ISO date) wins, so a
/// live run's verdict supersedes a builder's; on the same date, or with none, a `failed` verdict is kept over a later
/// file's `verified` one. A file that does not parse is ignored.
pub(crate) fn recorded(files: &[(&str, &str)]) -> BTreeMap<String, Recorded> {
    let mut out: BTreeMap<String, Recorded> = BTreeMap::new();
    for (_, text) in files {
        let Ok(table) = text.parse::<toml::Table>() else {
            continue;
        };
        for (id, v) in table {
            let Some(t) = v.as_table() else {
                continue;
            };
            let field = |k: &str| t.get(k).and_then(toml::Value::as_str).unwrap_or("").trim().to_string();
            let status = field("status").to_ascii_lowercase();
            if status.is_empty() {
                continue;
            }
            let checked = field("checked");
            let entry = out.entry(id).or_default();
            let wins = entry.status.is_empty()
                || checked > entry.checked
                || (checked == entry.checked && entry.status != "failed");
            if wins {
                entry.status = status;
                entry.checked = checked;
            }
            for (slot, value) in [
                (&mut entry.fact, field("fact")),
                (&mut entry.fallback, field("fallback")),
            ] {
                if !value.is_empty() && (wins || slot.is_empty()) {
                    *slot = value;
                }
            }
        }
    }
    out
}

/// The facts that are not verified, as evidence lines: the §20 table's, then any other recorded one.
pub(crate) fn unverified(files: &[(&str, &str)]) -> Vec<String> {
    let rec = recorded(files);
    let mut out = Vec::new();
    for (id, fact, method, fallback) in FACTS {
        let status = rec.get(*id).map(|r| r.status.as_str()).unwrap_or("unverified");
        if status != "verified" {
            out.push(format!(
                "{id} ({method}, {status}): {fact}; fallback active: {fallback}"
            ));
        }
    }
    for (id, r) in &rec {
        if FACTS.iter().any(|(f, ..)| f == id) || r.status == "verified" {
            continue;
        }
        let fallback = if r.fallback.is_empty() {
            "see the facts file"
        } else {
            r.fallback.as_str()
        };
        out.push(format!("{id} ({}): {}; fallback active: {fallback}", r.status, r.fact));
    }
    out
}

/// FCT001: the Claude Code facts that are not verified yet, with their active fallbacks.
pub(crate) fn unverified_facts(_ctx: &Ctx, _: &Shared) -> CheckResult {
    facts_result(FACT_FILES)
}

/// The FCT001 result for the given facts files: a warning listing each fact that is not verified.
fn facts_result(files: &[(&str, &str)]) -> CheckResult {
    let lines = unverified(files);
    if lines.is_empty() {
        return pass("every Claude Code fact caster relies on is verified");
    }
    warn(
        format!(
            "{} Claude Code facts are not verified; their fallbacks are active",
            lines.len()
        ),
        lines,
        "cargo xtask real --owner-go  (caster maintainers; real sessions that spend quota)",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_facts_unrecorded_live_facts_are_unverified() {
        let lines = unverified(&[]);
        assert_eq!(lines.len(), FACTS.len());
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("V13 (live, unverified)") && l.contains("not hook-guarded"))
        );
    }

    #[test]
    fn doctor_facts_verified_ones_drop_out_and_failed_sticks() {
        let a = "[V3]\nstatus = \"verified\"\n[V14]\nstatus = \"failed\"\n[Extra]\nfact = \"x\"\nstatus = \"unverified\"\nfallback = \"y\"\n";
        let b = "[V14]\nstatus = \"verified\"\n";
        let lines = unverified(&[("a.toml", a), ("b.toml", b)]);
        assert!(!lines.iter().any(|l| l.starts_with("V3 ")));
        assert!(lines.iter().any(|l| l.starts_with("V14 (live, failed)")));
        assert!(lines.iter().any(|l| l == "Extra (unverified): x; fallback active: y"));
    }

    #[test]
    fn doctor_facts_the_record_checked_latest_wins() {
        // The merged file comes first and the slice files after it, so file order alone would let an older
        // builder's record override a live run's.
        let merged = "[V2]\nstatus = \"verified\"\nchecked = \"2026-12-04\"\n\
                      [V12]\nstatus = \"unverified\"\nchecked = \"2026-12-04\"\nfact = \"bg env\"\nfallback = \"token\"\n\
                      [V14]\nstatus = \"verified\"\nchecked = \"2026-12-04\"\n";
        let builder = "[V2]\nstatus = \"unverified\"\nchecked = \"2026-11-14\"\nfallback = \"inline\"\n\
                       [V12]\nstatus = \"unverified\"\nchecked = \"2026-11-14\"\nfallback = \"old\"\n\
                       [V14]\nstatus = \"failed\"\nchecked = \"2026-11-14\"\n";
        let lines = unverified(&[("claude-code-facts.toml", merged), ("A4.toml", builder)]);
        assert!(!lines.iter().any(|l| l.starts_with("V2 ")), "{lines:?}");
        assert!(
            !lines.iter().any(|l| l.starts_with("V14 ")),
            "a later verified beats an older failed: {lines:?}"
        );
        let r = recorded(&[("claude-code-facts.toml", merged), ("A4.toml", builder)]);
        assert_eq!(r["V12"].fallback, "token", "the latest record's fallback");
        assert_eq!(r["V2"].checked, "2026-12-04");
        let later_failure = "[V2]\nstatus = \"failed\"\nchecked = \"2026-12-20\"\n";
        let lines = unverified(&[("claude-code-facts.toml", merged), ("X.toml", later_failure)]);
        assert!(lines.iter().any(|l| l.starts_with("V2 (live, failed)")), "{lines:?}");
    }

    #[test]
    fn doctor_fct_passes_only_when_every_fact_is_verified() {
        use caster_contracts::adopt::CheckStatus;
        let all: String = FACTS
            .iter()
            .map(|(id, ..)| format!("[{id}]\nstatus = \"verified\"\n"))
            .collect();
        let r = facts_result(&[("all.toml", &all)]);
        assert_eq!(r.status, CheckStatus::Pass, "{r:?}");
        assert!(r.evidence.is_empty());

        let one_open = all.replacen("[V13]\nstatus = \"verified\"", "[V13]\nstatus = \"unverified\"", 1);
        let r = facts_result(&[("all.toml", &one_open)]);
        assert_eq!(r.status, CheckStatus::Warn, "{r:?}");
        assert_eq!(r.evidence.len(), 1, "{r:?}");
        assert!(r.evidence[0].starts_with("V13 (live, unverified)"), "{r:?}");
        assert!(r.fix.as_deref().is_some_and(|f| f.starts_with("cargo xtask real")));
    }

    #[test]
    fn doctor_facts_embedded_files_parse() {
        for (name, text) in FACT_FILES {
            assert!(text.parse::<toml::Table>().is_ok(), "{name} does not parse");
        }
    }
}
