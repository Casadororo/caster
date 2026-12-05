//! The record of an acceptance run (docs/design/acceptance.md §1, §4): `build/acceptance/<stamp>/` of the
//! worktree that runs it. `run.toml` is the run: its nonce, its project and origin, the hashes of its copied
//! binaries (each build's, once `--rebin` copied another), every invocation with its caps and stop reason, every
//! stage with its checks, every owner act with its card, and the canaries. `progress.log` is what the agent reads
//! while the run goes on; `report.toml` is written from both and from the project's ledger. Beside them: `bin/`
//! (the copied binaries), `plugin/` (the materialised plugin), `config.toml` (the run's user config), `ops/` (its
//! ops root), `origin.git` (the project's bare origin), `agents.json` (a scripted run's script), `heartbeat` and
//! `watchdog.log`.

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const RUN_FILE: &str = "run.toml";
pub const PROGRESS_FILE: &str = "progress.log";
pub const REPORT_FILE: &str = "report.toml";
/// `<invocation> <rfc3339>` while an invocation runs, `<invocation> done` once it ended: the watchdog's input.
pub const HEARTBEAT_FILE: &str = "heartbeat";
/// Written by `acceptance stop`: a running invocation ends at its next poll.
pub const STOP_FILE: &str = "stop-requested";
pub const WATCHDOG_LOG: &str = "watchdog.log";
/// The run's nonce, in the project's git dir: only the project this run made holds it (acceptance §2.3).
pub const NONCE_FILE: &str = "caster-acceptance";
/// The binaries a run copies into `bin/` and runs from (acceptance §1).
pub const BINS: &[&str] = &["xtask", "caster", "caster-engine"];

/// Why an invocation ended (acceptance §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StopReason {
    Done,
    Failed,
    Deadline,
    Budget,
    UsageLimit,
    NeedsHuman,
}

impl StopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Deadline => "deadline",
            Self::Budget => "budget",
            Self::UsageLimit => "usage-limit",
            Self::NeedsHuman => "needs-human",
        }
    }
}

/// One invocation of `run`, with its own caps (acceptance §3).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Invocation {
    pub n: u32,
    pub started: Option<DateTime<Utc>>,
    pub ended: Option<DateTime<Utc>>,
    pub hours: f64,
    pub max_steps: u32,
    pub budget_usd: f64,
    /// The agent runs and the cost the step records held when the invocation began: its caps count from there.
    pub base_runs: u32,
    pub base_usd: f64,
    /// The agent runs and the cost of this invocation.
    pub runs: u32,
    pub usd: f64,
    pub stop: Option<StopReason>,
    pub why: String,
    pub watchdog_pid: Option<u32>,
}

/// One check of a stage, with its evidence (ledger timestamps, step IDs, refusal codes, sha8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub evidence: String,
}

/// A stage's latest result: `passed`, `failed`, `stopped` (an invocation ended inside it) or `skipped`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StageRecord {
    pub id: String,
    pub status: String,
    pub invocation: u32,
    pub at: Option<DateTime<Utc>>,
    pub why: String,
    pub check: Vec<Check>,
}

/// An owner act the harness made, with the card it answered (`stage` when the stage itself made it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActRecord {
    pub at: Option<DateTime<Utc>>,
    pub invocation: u32,
    pub card: String,
    pub op: String,
    /// The input, compact and clipped; it passes the secret redactor in the report.
    pub args: String,
    pub ok: bool,
    /// The error code of a refused act.
    pub code: String,
}

/// One canary (acceptance §2.5).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CanaryRecord {
    pub at: Option<DateTime<Utc>>,
    pub invocation: u32,
    /// `start` or `end`.
    pub when: String,
    pub ok: bool,
    /// The copied `caster`'s answer to `hold`.
    pub binary: String,
    /// The capabilities computed from the harness's environment, terminals assumed.
    pub caps: String,
}

/// A fact in `xtask real`'s shape: `verified`, `failed`, `observed` or `not-probed`, with its evidence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fact {
    pub status: String,
    pub evidence: String,
}

/// A build the run's `bin/` held (acceptance §1): the one the run was made with, then each `--rebin`'s.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BinariesRecord {
    /// 1 for the build the run was made with.
    pub n: u32,
    /// When `bin/` took it: the run's first invocation for the first build, the `--rebin` for the others.
    pub at: Option<DateTime<Utc>>,
    /// The first invocation that ran on it.
    pub from_invocation: u32,
    /// HEAD of the worktree it was built from, and whether that had changes.
    pub commit: String,
    pub dirty: bool,
    /// SHA-256 of each copied binary.
    pub bins: BTreeMap<String, String>,
}

/// `run.toml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub stamp: String,
    pub nonce: String,
    /// The worktree's HEAD when the run was made, and whether it had changes.
    pub commit: String,
    pub dirty: bool,
    /// The worktree whose `build/` holds this record.
    pub root: String,
    /// The project: `<temp>/caster-acceptance/<stamp>/project`, made by the first invocation.
    pub project: String,
    /// The project's only remote, a bare repository in the record dir.
    pub origin: String,
    pub scripted: bool,
    /// Caster's economy does not hold the run's steps on the account's usage window (`[quota] claude = false` in
    /// its user config): a scripted run, or a real one asked with `--no-quota-hold`.
    pub quota_off: bool,
    /// The stages the run was made with: the default of a `--resume` without `--stages`.
    pub stages: Vec<String>,
    /// The first invocation made the project's dir; it did not exist before.
    pub project_created: bool,
    /// The harness held the project when an invocation stopped short: the next invocation lets it go.
    pub held_by_harness: bool,
    /// `CLAUDE_CODE_ENTRYPOINT` of the harness's environment, the one environment value the report holds.
    pub entrypoint: String,
    /// SHA-256 of each copied binary: the build `bin/` holds now, which every invocation checks.
    pub bins: BTreeMap<String, String>,
    /// Every build `bin/` held, oldest first; empty until the first `--rebin`, which records the run's first build
    /// beside its own.
    pub binaries: Vec<BinariesRecord>,
    pub facts: BTreeMap<String, Fact>,
    pub invocation: Vec<Invocation>,
    pub stage: Vec<StageRecord>,
    pub act: Vec<ActRecord>,
    pub canary: Vec<CanaryRecord>,
}

impl Record {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(RUN_FILE);
        let text = std::fs::read_to_string(&path).with_context(|| format!("no run at {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("{} is not a run record", path.display()))
    }

    /// Writes `run.toml` through a temp file, so a reader never sees half of it. A replace that fails (a reader
    /// holding the file open on Windows) is tried again for a second.
    pub fn save(&self, dir: &Path) -> Result<()> {
        let text = toml::to_string(self).context("cannot render run.toml")?;
        let tmp = dir.join(format!("{RUN_FILE}.tmp"));
        std::fs::write(&tmp, text).with_context(|| format!("cannot write {}", tmp.display()))?;
        let mut tries = 0;
        loop {
            match std::fs::rename(&tmp, dir.join(RUN_FILE)) {
                Ok(()) => return Ok(()),
                Err(_) if tries < 10 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(e) => return Err(e).with_context(|| format!("cannot replace {RUN_FILE}")),
            }
        }
    }

    /// The latest result of a stage.
    pub fn stage(&self, id: &str) -> Option<&StageRecord> {
        self.stage.iter().find(|s| s.id == id)
    }

    /// Records a stage's result, replacing an earlier one.
    pub fn set_stage(&mut self, rec: StageRecord) {
        self.stage.retain(|s| s.id != rec.id);
        self.stage.push(rec);
    }

    pub fn project_dir(&self) -> PathBuf {
        PathBuf::from(&self.project)
    }

    /// The `n` of the build invocation `inv` ran on, once a `--rebin` recorded the builds.
    pub fn build_of(&self, inv: u32) -> Option<u32> {
        self.binaries
            .iter()
            .rev()
            .find(|b| b.from_invocation <= inv)
            .map(|b| b.n)
    }
}

/// The record dir of `stamp` in the worktree `root`.
pub fn record_dir(root: &Path, stamp: &str) -> PathBuf {
    root.join("build").join("acceptance").join(stamp)
}

/// A stamp is `YYYYMMDDTHHMMSSZ` (or that with a `-<n>` suffix): never a path.
pub fn valid_stamp(stamp: &str) -> Result<()> {
    let ok = !stamp.is_empty()
        && stamp.len() <= 40
        && stamp.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && stamp.starts_with(|c: char| c.is_ascii_digit());
    if !ok {
        bail!("{stamp:?} is not a run stamp (YYYYMMDDTHHMMSSZ)");
    }
    Ok(())
}

/// The copied binary `name` in the record dir.
pub fn bin(dir: &Path, name: &str) -> PathBuf {
    dir.join("bin").join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// Text through caster's secret redactor, which every `caster::context_in` installs (the harness builds one
/// before it records anything an agent may have written: question titles, refusal messages, evidence).
pub fn redact(text: &str) -> String {
    caster_op::redact_error(caster_contracts::CasterError::new(
        caster_contracts::ErrorCode::Internal,
        text,
    ))
    .message
}

/// Installs caster's secret redactor: a context on `dir` with the run's user config.
pub fn install_redactor(dir: &Path) {
    let _ = caster::context_in(
        dir,
        caster_op::EnvFacts::from_vars(
            [("CASTER_CONFIG".to_string(), fwd(&dir.join("config.toml")))].into(),
            false,
            false,
        ),
    );
}

/// Appends a line to `progress.log` and prints it, through the secret redactor.
pub fn progress(dir: &Path, line: &str) {
    let line = redact(line);
    let text = format!("{} {line}\n", Utc::now().format("%Y-%m-%dT%H:%M:%SZ"));
    println!("acceptance: {line}");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(PROGRESS_FILE))
    {
        let _ = f.write_all(text.as_bytes());
    }
}

/// What `heartbeat` holds: invocation `n` beat at a time, or ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heartbeat {
    Beat(u32, DateTime<Utc>),
    Done(u32),
}

pub fn write_heartbeat(dir: &Path, beat: &Heartbeat) {
    let text = match beat {
        Heartbeat::Beat(n, at) => format!("{n} {}\n", at.to_rfc3339()),
        Heartbeat::Done(n) => format!("{n} done\n"),
    };
    let tmp = dir.join(format!("{HEARTBEAT_FILE}.tmp"));
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join(HEARTBEAT_FILE));
    }
}

pub fn read_heartbeat(dir: &Path) -> Option<Heartbeat> {
    let text = std::fs::read_to_string(dir.join(HEARTBEAT_FILE)).ok()?;
    let (n, rest) = text.trim().split_once(' ')?;
    let n: u32 = n.parse().ok()?;
    if rest == "done" {
        return Some(Heartbeat::Done(n));
    }
    DateTime::parse_from_rfc3339(rest)
        .ok()
        .map(|t| Heartbeat::Beat(n, t.with_timezone(&Utc)))
}

/// SHA-256 of a file, in hex.
pub fn file_sha256(path: &Path) -> Result<String> {
    use sha2::Digest;
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    Ok(hex::encode(sha2::Sha256::digest(&bytes)))
}

/// A path with forward slashes.
pub fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acceptance_record_round_trips_through_run_toml() {
        let dir = tempfile::tempdir().unwrap();
        let mut rec = Record {
            stamp: "20261205T101500Z".into(),
            nonce: "ab12".into(),
            stages: vec!["smoke".into()],
            ..Record::default()
        };
        rec.invocation.push(Invocation {
            n: 1,
            stop: Some(StopReason::UsageLimit),
            ..Invocation::default()
        });
        rec.set_stage(StageRecord {
            id: "smoke".into(),
            status: "failed".into(),
            ..StageRecord::default()
        });
        rec.set_stage(StageRecord {
            id: "smoke".into(),
            status: "passed".into(),
            check: vec![Check {
                name: "held".into(),
                ok: true,
                evidence: "state held".into(),
            }],
            ..StageRecord::default()
        });
        rec.save(dir.path()).unwrap();
        let back = Record::load(dir.path()).unwrap();
        assert_eq!(back, rec);
        assert_eq!(back.stage.len(), 1, "a stage keeps its latest result only");
        let text = std::fs::read_to_string(dir.path().join(RUN_FILE)).unwrap();
        assert!(text.contains("stop = \"usage-limit\""), "{text}");
    }

    #[test]
    fn acceptance_stamps_are_never_paths() {
        assert!(valid_stamp("20261205T101500Z").is_ok());
        assert!(valid_stamp("20261205T101500Z-2").is_ok());
        for bad in ["", "../x", "a/b", "x", "2026\\x", "20261205T101500Z/.."] {
            assert!(valid_stamp(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn acceptance_heartbeat_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_heartbeat(dir.path()), None);
        let at = DateTime::parse_from_rfc3339("2026-12-05T10:15:00Z")
            .unwrap()
            .with_timezone(&Utc);
        write_heartbeat(dir.path(), &Heartbeat::Beat(2, at));
        assert_eq!(read_heartbeat(dir.path()), Some(Heartbeat::Beat(2, at)));
        write_heartbeat(dir.path(), &Heartbeat::Done(2));
        assert_eq!(read_heartbeat(dir.path()), Some(Heartbeat::Done(2)));
    }
}
