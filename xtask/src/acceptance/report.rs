//! `report.toml` (docs/design/acceptance.md §4): the run (commit, binary hashes, stop reason, steps, turns, cost,
//! time), each build `bin/` held once a `--rebin` copied another, each stage with its status, its build and its
//! checks' evidence, every owner act with its card, the ledger's owner acts, the facts in `xtask real`'s shape,
//! and the canaries. It is written from `run.toml`, the step records and the project's ledger, so `acceptance
//! report <stamp>` writes it again at any time.
//!
//! The text passes caster's secret redactor (the one `caster::context_in` installs for op errors). No environment
//! value is in it but `CLAUDE_CODE_ENTRYPOINT`, and no prompt or transcript: a step's stream is read for its
//! `num_turns` only.

use super::owner::{OWNER_USER, Owner};
use super::record::{self, ActRecord, BinariesRecord, CanaryRecord, Check, Fact, Invocation, REPORT_FILE, Record};
use super::{STAGES, STEP_LIMIT, usage};
use anyhow::{Context, Result};
use caster_contracts::engine::{EngineStatus, StepRecord};
use caster_contracts::ledger::{Event, LedgerLine, Provenance};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What the report says the run did not check.
pub const NOT_CHECKED: &[&str] = &[
    "the desktop app's screens: its acts call the same ops with the app's provenance, which caster-app's tests cover",
];

#[derive(Debug, Clone, Default, Serialize)]
struct RunPart {
    stamp: String,
    commit: String,
    dirty: bool,
    scripted: bool,
    /// Caster's economy did not hold the run's steps on the account's usage window (`--no-quota-hold`, or scripted).
    quota_off: bool,
    /// The stop reason of the latest invocation: `done`, `failed`, `deadline`, `budget`, `usage-limit` or
    /// `needs-human`.
    stop: String,
    why: String,
    /// Agent runs over the whole run (resumes and retries count).
    steps: u32,
    turns: u64,
    cost_usd: f64,
    minutes: f64,
    invocations: u32,
    entrypoint: String,
    project: String,
    bins: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct StagePart {
    id: String,
    name: String,
    status: String,
    why: String,
    waits_for: Vec<String>,
    invocation: u32,
    /// The `n` of the build its invocation ran on, once a `--rebin` recorded the builds.
    #[serde(skip_serializing_if = "Option::is_none")]
    build: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<String>,
    check: Vec<Check>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct LedgerAct {
    ts: String,
    act: String,
    user: String,
    reason: String,
}

#[derive(Debug, Clone, Default, Serialize)]
struct LedgerPart {
    /// Whether the ledger could be read.
    read: bool,
    /// The owner acts in the ledger, and those recorded under the harness's user.
    owner_acts: u32,
    by_harness: u32,
    events: BTreeMap<String, u32>,
    act: Vec<LedgerAct>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct FactPart {
    method: String,
    status: String,
    checked: String,
    evidence: String,
}

#[derive(Debug, Clone, Default, Serialize)]
struct Report {
    run: RunPart,
    /// Every build `bin/` held, with the first invocation that ran on it; empty when the run never took another.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    binaries: Vec<BinariesRecord>,
    invocation: Vec<Invocation>,
    stage: Vec<StagePart>,
    act: Vec<ActRecord>,
    canary: Vec<CanaryRecord>,
    facts: BTreeMap<String, FactPart>,
    ledger: LedgerPart,
    not_checked: Vec<String>,
}

/// The `num_turns` of every `result` line of a step's stream.
pub fn stream_turns(text: &str) -> u64 {
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["type"] == json!("result"))
        .filter_map(|v| v["num_turns"].as_u64())
        .sum()
}

/// The owner acts of the ledger: every one, and the harness's (`{tty: {user: "caster-acceptance"}}`).
pub fn ledger_acts(lines: &[LedgerLine]) -> (Vec<(String, String, String, String)>, u32) {
    let mut acts = Vec::new();
    let mut by_harness = 0;
    for l in lines {
        if let Event::OwnerAct(a) = &l.event {
            let user = match &a.provenance {
                Some(Provenance::Tty(t)) => t.user.clone(),
                Some(_) => "other".to_string(),
                None => "none".to_string(),
            };
            if user == OWNER_USER {
                by_harness += 1;
            }
            let kind = serde_json::to_value(a.act)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            acts.push((l.ts.to_rfc3339(), kind, user, a.reason.clone().unwrap_or_default()));
        }
    }
    (acts, by_harness)
}

/// The step records and the ledger of the run's project, when they can be read: only from the project this run
/// made (its nonce and its origin).
fn project_reads(owner: &Owner) -> Option<(Vec<StepRecord>, Vec<LedgerLine>, PathBuf)> {
    if !owner.project.join("caster.toml").is_file() {
        return None;
    }
    let ctx = owner.ctx().ok()?;
    owner.verify(Some(&ctx)).ok()?;
    let ops = ctx.project().ok()?.ops_dir.clone();
    let steps = caster::registry()
        .run_json(&ctx, "engine.status", json!({"limit": STEP_LIMIT}))
        .ok()
        .and_then(|r| serde_json::from_value::<EngineStatus>(r.json).ok())
        .map(|s| s.steps)
        .unwrap_or_default();
    let lines = caster_io::ledger::Ledger::open(&ops)
        .and_then(|l| l.read(&caster_io::ledger::Filter::default()))
        .unwrap_or_default();
    Some((steps, lines, ops))
}

/// `text` with each directory of `dirs` written as its placeholder (`~` for a home, `<temp>` for the temp dir), in
/// the spellings a report holds it: as given, with forward slashes, and TOML-escaped. These are environment
/// values; the report keeps none but the entrypoint.
pub fn strip_dirs(text: &str, dirs: &[(String, &str)]) -> String {
    let mut variants: Vec<(String, &str)> = dirs
        .iter()
        .map(|(d, to)| (d.trim_end_matches(['/', '\\']).to_string(), *to))
        .filter(|(d, _)| d.len() > 1)
        .flat_map(|(d, to)| [(d.replace('\\', "/"), to), (d.replace('\\', "\\\\"), to), (d, to)])
        .collect();
    // Longest first: a temp dir inside a home goes before the home.
    variants.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
    variants.dedup();
    let mut out = text.to_string();
    for (v, to) in &variants {
        let mut kept = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(v.as_str()) {
            let after = &rest[i + v.len()..];
            // Only the whole directory: `/home/someone2` is another home.
            let whole = after.is_empty() || after.starts_with(['/', '\\', '"', '\'', '\n']);
            kept.push_str(&rest[..i]);
            kept.push_str(if whole { to } else { v.as_str() });
            rest = after;
        }
        kept.push_str(rest);
        out = kept;
    }
    out
}

/// Renders the report of `rec`.
pub fn render(rec: &Record, owner: Option<&Owner>) -> Result<String> {
    let reads = owner.and_then(project_reads);
    let mut r = Report {
        not_checked: NOT_CHECKED.iter().map(|s| (*s).to_string()).collect(),
        ..Report::default()
    };
    let last = rec.invocation.last();
    r.run = RunPart {
        stamp: rec.stamp.clone(),
        commit: rec.commit.clone(),
        dirty: rec.dirty,
        scripted: rec.scripted,
        quota_off: rec.quota_off,
        stop: last.and_then(|i| i.stop).map_or("running", |s| s.as_str()).to_string(),
        why: last.map(|i| i.why.clone()).unwrap_or_default(),
        invocations: u32::try_from(rec.invocation.len()).unwrap_or(u32::MAX),
        entrypoint: rec.entrypoint.clone(),
        project: rec.project.clone(),
        bins: rec.bins.clone(),
        minutes: rec
            .invocation
            .iter()
            .filter_map(|i| Some((i.ended? - i.started?).num_seconds()))
            .sum::<i64>() as f64
            / 60.0,
        ..RunPart::default()
    };
    if let Some((steps, lines, ops)) = &reads {
        let (runs, usd) = usage(steps);
        r.run.steps = runs;
        r.run.cost_usd = usd;
        r.run.turns = steps
            .iter()
            .filter(|s| s.agent.is_some())
            .filter_map(|s| {
                let stream = ops.join("engine").join("steps").join(format!("{}.jsonl", s.step));
                std::fs::read_to_string(stream).ok()
            })
            .map(|t| stream_turns(&t))
            .sum();
        let (acts, by_harness) = ledger_acts(lines);
        r.ledger.read = true;
        r.ledger.owner_acts = u32::try_from(acts.len()).unwrap_or(u32::MAX);
        r.ledger.by_harness = by_harness;
        for l in lines {
            *r.ledger.events.entry(l.event.kind().to_string()).or_default() += 1;
        }
        r.ledger.act = acts
            .into_iter()
            .map(|(ts, act, user, reason)| LedgerAct { ts, act, user, reason })
            .collect();
    }
    r.binaries = rec.binaries.clone();
    r.invocation = rec.invocation.clone();
    let mut ids: Vec<String> = rec.stages.clone();
    for s in &rec.stage {
        if !ids.contains(&s.id) {
            ids.push(s.id.clone());
        }
    }
    for id in ids {
        let info = STAGES.iter().find(|s| s.id == id);
        let done = rec.stage(&id);
        r.stage.push(StagePart {
            name: info.map_or_else(String::new, |i| i.name.to_string()),
            waits_for: info.map_or_else(Vec::new, |i| i.waits_for.iter().map(|w| (*w).to_string()).collect()),
            status: done.map_or_else(|| "not-run".to_string(), |s| s.status.clone()),
            why: done.map(|s| s.why.clone()).unwrap_or_default(),
            invocation: done.map_or(0, |s| s.invocation),
            build: done.and_then(|s| rec.build_of(s.invocation)),
            at: done.and_then(|s| s.at).map(|t| t.to_rfc3339()),
            check: done.map(|s| s.check.clone()).unwrap_or_default(),
            id,
        });
    }
    r.act = rec.act.clone();
    r.canary = rec.canary.clone();
    let checked = rec
        .invocation
        .last()
        .and_then(|i| i.started)
        .map(|t| t.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    r.facts = rec
        .facts
        .iter()
        .map(|(id, Fact { status, evidence })| {
            (
                id.clone(),
                FactPart {
                    method: "live".into(),
                    status: status.clone(),
                    checked: checked.clone(),
                    evidence: evidence.clone(),
                },
            )
        })
        .collect();
    let dirs: Vec<(String, &str)> = [
        ("HOME", "~"),
        ("USERPROFILE", "~"),
        ("TEMP", "<temp>"),
        ("TMP", "<temp>"),
        ("TMPDIR", "<temp>"),
    ]
    .iter()
    .filter_map(|(k, to)| std::env::var(k).ok().map(|v| (v, *to)))
    .collect();
    let text = strip_dirs(&toml::to_string(&r).context("cannot render the report")?, &dirs);
    Ok(format!(
        "# xtask acceptance: the report of run {} (docs/design/acceptance.md §4); local only, not a CI pass.\n{}",
        rec.stamp,
        record::redact(&text)
    ))
}

/// Writes `report.toml` in the record dir.
pub fn write(dir: &Path, rec: &Record, owner: Option<&Owner>) -> Result<PathBuf> {
    // The redactor is installed by the first context: build one even when the project cannot be read.
    record::install_redactor(dir);
    let text = render(rec, owner)?;
    let path = dir.join(REPORT_FILE);
    std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acceptance::record::{StageRecord, StopReason};

    #[test]
    fn acceptance_report_writes_homes_and_temp_as_placeholders() {
        let dirs = vec![
            (r"C:\Users\someone".to_string(), "~"),
            ("/home/someone/".to_string(), "~"),
            (r"C:\Users\someone\AppData\Local\Temp".to_string(), "<temp>"),
        ];
        let text = concat!(
            "a = \"C:/Users/someone/x\"\n",
            r#"b = "C:\\Users\\someone\\y""#,
            "\n",
            r"c = 'C:\Users\someone\z'",
            "\n",
            "d = \"/home/someone/w\"\ne = \"/home/someone2\"\nf = 'C:/Users/someone'\n",
            "g = \"C:/Users/someone/AppData/Local/Temp/caster-acceptance/x\"\n",
        );
        let out = strip_dirs(text, &dirs);
        let want = concat!(
            "a = \"~/x\"\n",
            r#"b = "~\\y""#,
            "\n",
            r"c = '~\z'",
            "\n",
            "d = \"~/w\"\ne = \"/home/someone2\"\nf = '~'\n",
            "g = \"<temp>/caster-acceptance/x\"\n",
        );
        assert_eq!(out, want);
    }

    #[test]
    fn acceptance_stream_turns_reads_result_lines_only() {
        let text = "{\"type\":\"assistant\",\"num_turns\":99}\n{\"type\":\"result\",\"num_turns\":7}\nnot json\n\
                    {\"type\":\"result\",\"num_turns\":3}\n";
        assert_eq!(stream_turns(text), 10);
    }

    #[test]
    fn acceptance_report_redacts_and_holds_no_environment() {
        let dir = tempfile::tempdir().unwrap();
        // Built at run time so the repository never holds a token-shaped literal (AGENTS.md).
        let secret = format!("{}_{}", "ghp", "abcdefghijklmnopqrstuvwxyz0123456789AB");
        let mut rec = Record {
            stamp: "20261205T101500Z".into(),
            stages: vec!["smoke".into(), "1".into()],
            entrypoint: "cli".into(),
            ..Record::default()
        };
        rec.invocation.push(Invocation {
            n: 1,
            stop: Some(StopReason::NeedsHuman),
            why: format!("a card the table does not know: question Q1 ({secret})"),
            ..Invocation::default()
        });
        rec.set_stage(StageRecord {
            id: "smoke".into(),
            status: "passed".into(),
            check: vec![Check {
                name: "held".into(),
                ok: true,
                evidence: "engine held".into(),
            }],
            ..StageRecord::default()
        });
        rec.facts.insert(
            "F-AT".into(),
            Fact {
                status: "verified".into(),
                evidence: "agent_type seen".into(),
            },
        );
        let path = write(dir.path(), &rec, None).unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        assert!(!text.contains(&secret), "{text}");
        assert!(text.contains("redacted"), "{text}");
        let parsed: toml::Table = toml::from_str(&text).expect("the report is TOML");
        assert_eq!(parsed["run"]["stop"].as_str(), Some("needs-human"));
        assert_eq!(parsed["run"]["entrypoint"].as_str(), Some("cli"));
        let stages = parsed["stage"].as_array().unwrap();
        assert_eq!(stages.len(), 2);
        assert_eq!(stages[0]["status"].as_str(), Some("passed"));
        assert_eq!(stages[1]["status"].as_str(), Some("not-run"));
        assert_eq!(parsed["facts"]["F-AT"]["method"].as_str(), Some("live"));
        assert!(
            parsed["not_checked"].as_array().unwrap()[0]
                .as_str()
                .unwrap()
                .contains("app")
        );
    }
}
