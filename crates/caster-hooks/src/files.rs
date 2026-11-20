//! The ops-dir files the handlers keep and read (architecture §5, §10.4):
//!
//! - `sessions.json` ([`SessionsFile`]): every session seen at SessionStart, with the role and worktree a token
//!   registered. At most one is the orchestrator.
//! - `lanes.json` (`caster.lane.list/1`, [`LaneList`]): Agent and Workflow lanes, and the pending launches the
//!   Agent hook records, keyed by slice ID until SubagentStart or `caster lane setup --id` completes them.
//! - `up-token.json` and `engine/tokens/<nonce>.json`: one-time registration tokens, consumed by deletion.
//! - `snapshot.json`: caster-state's cache of `caster.status/1`, read for the launch checks.
//! - `hooks.log`: one line per handler error, never a payload.
//!
//! Every write takes the ops-dir lock and replaces the file atomically; a reader never takes the lock.

use crate::util;
use caster_contracts::CasterError;
use caster_contracts::config::LaneKind;
use caster_contracts::ledger::{Event, LedgerLine, Role, RoleVia, Source};
use caster_contracts::state::{HoldState, LaneInfo, LaneList, StatusSnapshot};
use caster_io::ledger::Ledger;
use caster_io::opsfs::{self, OpsLock};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SESSIONS_FILE: &str = "sessions.json";
pub const LANES_FILE: &str = "lanes.json";
pub const UP_TOKEN_FILE: &str = "up-token.json";
pub const ENGINE_TOKENS_DIR: &str = "engine/tokens";
pub const SNAPSHOT_FILE: &str = "snapshot.json";
pub const HOOKS_LOG: &str = "hooks.log";

/// `hooks.log` is renamed to `hooks.log.1` beyond this size.
const HOOKS_LOG_MAX: u64 = 1024 * 1024;
/// The most sessions `sessions.json` keeps (the oldest seen go first; the orchestrator stays).
const SESSIONS_MAX: usize = 200;
/// The most lanes `lanes.json` keeps (finished lanes go first, oldest first).
const LANES_MAX: usize = 300;
/// How much of the ledger's end the hold and cut readers look at.
pub(crate) const LEDGER_TAIL: u64 = 256 * 1024;

/// The one-time registration token of an engine step, stored as `engine/tokens/<nonce>.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct StepToken {
    pub step: String,
    pub role: Role,
    pub slice: String,
    pub worktree: String,
    pub expires: DateTime<Utc>,
}

/// One session seen in this project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct SessionEntry {
    pub session_id: String,
    /// The registered role, else `interactive`.
    pub role: Role,
    /// How the session became the orchestrator.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<RoleVia>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registered_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub first_seen: Option<DateTime<Utc>>,
    pub last_seen: Option<DateTime<Utc>>,
    /// The SessionStart source of the last start: `startup`, `resume`, `clear`, `compact` or `fork`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// `<ops>/sessions.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct SessionsFile {
    pub sessions: Vec<SessionEntry>,
}

impl SessionsFile {
    pub fn get(&self, session_id: &str) -> Option<&SessionEntry> {
        self.sessions.iter().find(|s| s.session_id == session_id)
    }

    /// The registered orchestrator.
    pub fn orchestrator(&self) -> Option<&SessionEntry> {
        self.sessions.iter().find(|s| s.role == Role::Orchestrator)
    }

    fn entry(&mut self, session_id: &str) -> &mut SessionEntry {
        if let Some(i) = self.sessions.iter().position(|s| s.session_id == session_id) {
            return &mut self.sessions[i];
        }
        self.sessions.push(SessionEntry {
            session_id: session_id.to_string(),
            ..Default::default()
        });
        let last = self.sessions.len() - 1;
        &mut self.sessions[last]
    }

    /// Records a sighting of a session.
    pub fn seen(&mut self, session_id: &str, at: DateTime<Utc>, source: Option<&str>, cwd: Option<&str>) {
        let e = self.entry(session_id);
        e.first_seen.get_or_insert(at);
        e.last_seen = Some(at);
        if let Some(s) = source.map(str::trim).filter(|s| !s.is_empty()) {
            e.source = Some(s.to_string());
        }
        if let Some(c) = cwd.map(str::trim).filter(|c| !c.is_empty()) {
            e.cwd = Some(c.to_string());
        }
        self.prune();
    }

    /// Registers a session as the orchestrator; any other orchestrator becomes interactive (one orchestrator).
    pub fn register_orchestrator(&mut self, session_id: &str, via: RoleVia, at: DateTime<Utc>) {
        for s in &mut self.sessions {
            if s.session_id != session_id && s.role == Role::Orchestrator {
                s.role = Role::Interactive;
                s.via = None;
            }
        }
        let e = self.entry(session_id);
        e.role = Role::Orchestrator;
        e.via = Some(via);
        e.registered_at = Some(at);
        e.step = None;
        e.slice = None;
        e.worktree = None;
        e.first_seen.get_or_insert(at);
        e.last_seen = Some(at);
        self.prune();
    }

    /// Registers the role and worktree of an engine step.
    pub fn register_step(&mut self, session_id: &str, token: &StepToken, at: DateTime<Utc>) {
        let e = self.entry(session_id);
        e.role = token.role;
        e.via = None;
        e.registered_at = Some(at);
        e.step = Some(token.step.clone());
        e.slice = Some(token.slice.clone());
        e.worktree = Some(token.worktree.clone());
        e.first_seen.get_or_insert(at);
        e.last_seen = Some(at);
        self.prune();
    }

    fn prune(&mut self) {
        while self.sessions.len() > SESSIONS_MAX {
            let oldest = self
                .sessions
                .iter()
                .enumerate()
                .filter(|(_, s)| s.role != Role::Orchestrator)
                .min_by_key(|(_, s)| s.last_seen)
                .map(|(i, _)| i);
            match oldest {
                Some(i) => {
                    self.sessions.remove(i);
                }
                None => break,
            }
        }
    }
}

/// `sessions.json`, or an empty file when it is missing or unreadable.
pub fn read_sessions(ops: &Path) -> SessionsFile {
    opsfs::read_json(&ops.join(SESSIONS_FILE)).unwrap_or_default()
}

/// The role a token registered for this session.
pub(crate) fn registered_role(ops: &Path, session_id: &str) -> Option<Role> {
    read_sessions(ops)
        .get(session_id)
        .and_then(|s| (s.registered_at.is_some() && s.role != Role::Interactive).then_some(s.role))
}

/// The worktree a step token registered for this session.
pub(crate) fn session_worktree(ops: &Path, session_id: &str) -> Option<PathBuf> {
    read_sessions(ops).get(session_id).and_then(|s| {
        if s.registered_at.is_some() {
            s.worktree
                .as_deref()
                .filter(|w| !w.trim().is_empty())
                .map(PathBuf::from)
        } else {
            None
        }
    })
}

/// Changes `sessions.json` under the held lock.
pub(crate) fn update_sessions(
    ops: &Path,
    _lock: &OpsLock,
    f: impl FnOnce(&mut SessionsFile),
) -> Result<(), CasterError> {
    let path = ops.join(SESSIONS_FILE);
    let mut file: SessionsFile = opsfs::read_json(&path).unwrap_or_default();
    f(&mut file);
    opsfs::write_json(&path, &file)
}

/// `lanes.json`: a `caster.lane.list/1` object, or a bare array of lanes; empty when missing or unreadable.
pub fn read_lanes(ops: &Path) -> Vec<LaneInfo> {
    let Some(v) = opsfs::read_json::<serde_json::Value>(&ops.join(LANES_FILE)) else {
        return Vec::new();
    };
    if v.is_array() {
        serde_json::from_value(v).unwrap_or_default()
    } else {
        serde_json::from_value::<LaneList>(v)
            .map(|l| l.lanes)
            .unwrap_or_default()
    }
}

/// Changes `lanes.json` under the held lock; it is written back as a `caster.lane.list/1` object.
pub(crate) fn update_lanes<T>(
    ops: &Path,
    _lock: &OpsLock,
    f: impl FnOnce(&mut Vec<LaneInfo>) -> T,
) -> Result<T, CasterError> {
    let mut lanes = read_lanes(ops);
    let out = f(&mut lanes);
    prune_lanes(&mut lanes);
    let mut list = LaneList::default();
    list.lanes = lanes;
    opsfs::write_json(&ops.join(LANES_FILE), &list)?;
    Ok(out)
}

fn prune_lanes(lanes: &mut Vec<LaneInfo>) {
    while lanes.len() > LANES_MAX {
        let finished = lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| matches!(l.state.as_str(), "reported" | "cut" | "stopped"))
            .min_by_key(|(_, l)| l.started)
            .map(|(i, _)| i);
        let i = finished.unwrap_or(0);
        lanes.remove(i);
    }
}

/// The lane a target names: an agent ID, or an unambiguous prefix of one (7 characters or more).
pub fn find_lane<'a>(lanes: &'a [LaneInfo], to: &str) -> Option<&'a LaneInfo> {
    let to = to.trim();
    if to.is_empty() {
        return None;
    }
    if let Some(l) = lanes.iter().rev().find(|l| l.agent_id.as_deref() == Some(to)) {
        return Some(l);
    }
    if to.len() < 7 {
        return None;
    }
    let matches: Vec<&LaneInfo> = lanes
        .iter()
        .filter(|l| l.agent_id.as_deref().is_some_and(|a| a.starts_with(to)))
        .collect();
    let distinct: std::collections::BTreeSet<&str> = matches.iter().filter_map(|l| l.agent_id.as_deref()).collect();
    if distinct.len() == 1 {
        matches.last().copied()
    } else {
        None
    }
}

/// The lane recorded for an agent.
pub fn lane_of_agent<'a>(lanes: &'a [LaneInfo], agent_id: &str) -> Option<&'a LaneInfo> {
    lanes.iter().rev().find(|l| l.agent_id.as_deref() == Some(agent_id))
}

/// A new lane record.
pub(crate) fn lane(id: Option<&str>, kind: LaneKind, state: &str, at: DateTime<Utc>) -> LaneInfo {
    let mut l = LaneInfo::default();
    l.id = id.map(str::to_string);
    l.kind = kind;
    l.state = state.to_string();
    l.started = Some(at);
    l
}

/// The one-time up token (architecture §8.3 `up`), read leniently: `{nonce, created, expires}`.
pub use caster_contracts::adopt::UpToken;

/// Consumes the up token when `nonce` matches it and it has not expired: the file is deleted under the held
/// lock, so the token works once. A token without an expiry lasts ten minutes from its creation.
pub(crate) fn consume_up_token(ops: &Path, _lock: &OpsLock, nonce: &str, now: DateTime<Utc>) -> bool {
    let path = ops.join(UP_TOKEN_FILE);
    let Some(token) = opsfs::read_json::<UpToken>(&path) else {
        return false;
    };
    let expires = token
        .expires
        .or_else(|| token.created.map(|c| c + Duration::minutes(10)));
    let fresh = expires.is_some_and(|e| now <= e) && token.created.is_none_or(|c| c <= now + Duration::minutes(1));
    let wanted = nonce.trim();
    let matches = !wanted.is_empty() && constant_eq(token.nonce.trim().as_bytes(), wanted.as_bytes());
    if !(fresh && matches) {
        return false;
    }
    std::fs::remove_file(&path).is_ok()
}

/// Consumes a fresh engine step token whose file name matches `nonce`, under the held ops lock.
pub(crate) fn consume_step_token(ops: &Path, _lock: &OpsLock, nonce: &str, now: DateTime<Utc>) -> Option<StepToken> {
    let wanted = nonce.trim();
    if wanted.is_empty() {
        return None;
    }
    let path = std::fs::read_dir(ops.join(ENGINE_TOKENS_DIR))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.extension().is_some_and(|e| e == "json")
                && p.file_stem()
                    .is_some_and(|stem| constant_eq(stem.to_string_lossy().as_bytes(), wanted.as_bytes()))
        })?;
    let token = opsfs::read_json::<StepToken>(&path)?;
    if now > token.expires || token.role.agent_name().is_none() {
        return None;
    }
    std::fs::remove_file(&path).ok()?;
    Some(token)
}

/// Compares two byte strings in time that depends only on their lengths.
fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `snapshot.json` (caster-state's cache, a `caster.status/1` object), when it reads.
pub fn read_snapshot(ops: &Path) -> Option<StatusSnapshot> {
    opsfs::read_json(&ops.join(SNAPSHOT_FILE))
}

/// The last [`LEDGER_TAIL`] bytes of the ledger as lines, and whether they are the whole ledger (no rotated
/// file, and the live file is no longer than the tail).
pub(crate) fn ledger_tail(ops: &Path) -> (Vec<LedgerLine>, bool) {
    let Ok(ledger) = Ledger::open(ops) else {
        return (Vec::new(), false);
    };
    let files = ledger.files();
    let live = ledger.path();
    let rotated = files.iter().any(|f| *f != live);
    let len = std::fs::metadata(&live).map(|m| m.len()).unwrap_or(0);
    let text = caster_io::fsx::tail(&live, LEDGER_TAIL).unwrap_or_default();
    let lines = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<LedgerLine>(l).ok())
        .collect();
    (lines, !rotated && len <= LEDGER_TAIL)
}

/// The hold as the ledger's tail shows it: `Some` when the tail is the whole ledger or holds a hold or go act
/// (the newest such act decides), `None` when the tail cannot tell.
pub(crate) fn hold_from_ledger(ops: &Path) -> Option<HoldState> {
    let (lines, complete) = ledger_tail(ops);
    let decisive = lines.iter().any(|l| {
        matches!(&l.event, Event::OwnerAct(a) if a.provenance.is_some()
            && matches!(a.act, caster_contracts::ledger::ActKind::Hold | caster_contracts::ledger::ActKind::Go))
    });
    (complete || decisive).then(|| caster_core::owner::hold_state(&lines))
}

/// The hold: from the ledger's tail, else from `snapshot.json`, else none.
pub(crate) fn hold(ops: &Path) -> HoldState {
    hold_from_ledger(ops)
        .or_else(|| read_snapshot(ops).map(|s| s.card.hold))
        .unwrap_or_default()
}

/// Appends one ledger line under the held lock.
pub(crate) fn append(
    ops: &Path,
    lock: &OpsLock,
    at: DateTime<Utc>,
    src: &Source,
    ev: Event,
) -> Result<(), CasterError> {
    let ledger = Ledger::open(ops)?;
    ledger.append_line_held(lock, &LedgerLine::new(at, src.clone(), ev))
}

/// Takes the ops-dir lock.
pub(crate) fn lock(ops: &Path) -> Result<OpsLock, CasterError> {
    opsfs::lock(ops)
}

/// Appends one line to `<ops>/hooks.log`: the time, the handler, the role and the reason. Best effort: a log that
/// cannot be written changes no answer. The reason is the handler's own message, never a payload.
pub(crate) fn log_error(ops: &Path, at: DateTime<Utc>, handler: &str, role: Role, reason: &str) {
    let path = ops.join(HOOKS_LOG);
    if std::fs::create_dir_all(ops).is_err() {
        return;
    }
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > HOOKS_LOG_MAX) {
        let _ = std::fs::rename(&path, ops.join(format!("{HOOKS_LOG}.1")));
    }
    let line = format!(
        "{} {handler} {} {}\n",
        at.format("%Y-%m-%dT%H:%M:%SZ"),
        role.as_str(),
        util::one_line_redacted(reason, 300)
    );
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// Logs a failed write of a handler and carries on: the hooks answer even when the ops dir is not writable.
pub(crate) fn logged<T>(
    ops: &Path,
    at: DateTime<Utc>,
    handler: &str,
    role: Role,
    r: Result<T, CasterError>,
) -> Option<T> {
    match r {
        Ok(v) => Some(v),
        Err(e) => {
            log_error(ops, at, handler, role, &format!("{:?}: {}", e.code, e.message));
            None
        }
    }
}

/// The path of a review record, `<ops>/reviews/<key>.json`.
pub(crate) fn review_path(ops: &Path, key: &str) -> PathBuf {
    ops.join("reviews").join(format!("{key}.json"))
}

/// Every recorded review packet, `<ops>/reviews/*.packet.json`.
pub(crate) fn packets(ops: &Path) -> Vec<caster_contracts::flow::ReviewPacket> {
    let Ok(rd) = std::fs::read_dir(ops.join("reviews")) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".packet.json"))
        .collect();
    paths.sort();
    paths.iter().filter_map(|p| opsfs::read_json(p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::ledger::{ActKind, OwnerAct, Provenance, TtyProvenance};

    fn t(min: i64) -> DateTime<Utc> {
        caster_op::fakes::epoch() + Duration::minutes(min)
    }

    #[test]
    fn one_orchestrator_at_a_time() {
        let mut f = SessionsFile::default();
        f.seen("s1", t(0), Some("startup"), None);
        f.register_orchestrator("s1", RoleVia::UpToken, t(1));
        f.register_orchestrator("s2", RoleVia::UserPrompt, t(2));
        assert_eq!(f.get("s1").unwrap().role, Role::Interactive);
        assert_eq!(f.orchestrator().unwrap().session_id, "s2");
        assert_eq!(f.get("s2").unwrap().via, Some(RoleVia::UserPrompt));
    }

    #[test]
    fn up_token_is_consumed_once_and_expires() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let write = |expires: DateTime<Utc>| {
            let mut tok = UpToken::default();
            tok.nonce = "n0nce".into();
            tok.created = Some(t(0));
            tok.expires = Some(expires);
            opsfs::write_json(&ops.join(UP_TOKEN_FILE), &tok).unwrap();
        };
        write(t(10));
        let l = lock(ops).unwrap();
        assert!(!consume_up_token(ops, &l, "wrong", t(1)));
        assert!(consume_up_token(ops, &l, "n0nce", t(1)));
        assert!(!consume_up_token(ops, &l, "n0nce", t(1)), "a token works once");
        write(t(10));
        assert!(
            !consume_up_token(ops, &l, "n0nce", t(11)),
            "an expired token works never"
        );
    }

    #[test]
    fn lane_targets_match_agent_ids_and_unambiguous_prefixes() {
        let mut a = lane(Some("G1-S1"), LaneKind::Agent, "running", t(0));
        a.agent_id = Some("a3f9c2e1b07d44a51".into());
        let mut b = lane(Some("G1-S2"), LaneKind::Workflow, "running", t(0));
        b.agent_id = Some("a3f9c2e1ffff".into());
        let lanes = vec![a, b];
        assert_eq!(
            find_lane(&lanes, "a3f9c2e1b07d44a51").unwrap().id.as_deref(),
            Some("G1-S1")
        );
        assert_eq!(find_lane(&lanes, "a3f9c2e1b07").unwrap().id.as_deref(), Some("G1-S1"));
        assert!(find_lane(&lanes, "a3f9c2e1").is_none(), "ambiguous prefix");
        assert!(find_lane(&lanes, "a3f9").is_none(), "too short");
        assert!(find_lane(&lanes, "").is_none());
    }

    #[test]
    fn hold_comes_from_the_ledger_tail() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        assert_eq!(
            hold_from_ledger(ops),
            Some(HoldState::default()),
            "an empty ledger is complete"
        );
        let ledger = Ledger::open(ops).unwrap();
        let mut a = OwnerAct::default();
        a.act = ActKind::Hold;
        a.reason = Some("ci red".into());
        a.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        ledger.append_at(t(3), Event::OwnerAct(a), Source::default()).unwrap();
        let h = hold(ops);
        assert!(h.active);
        assert_eq!(h.since, Some(t(3)));
        assert_eq!(h.reason.as_deref(), Some("ci red"));
    }
}
