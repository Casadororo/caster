//! The ops-dir files the handlers keep and read (architecture §5, §10.4):
//!
//! - `sessions.json` ([`SessionsFile`]): every session seen at SessionStart, with the role and worktree a token
//!   registered. At most one is the orchestrator.
//! - `lanes.json` (`caster.lane.list/1`, [`LaneList`]): Agent and Workflow lanes, and the pending launches the
//!   Agent hook records, keyed by slice ID until SubagentStart or `caster lane setup --id` completes them.
//! - `engine/tokens/<nonce>.json`: one-time registration tokens, consumed by deletion.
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
/// The engine's step tokens, under the ops dir: a credential path to every agent (engine §5, R-PATH-01).
pub const ENGINE_TOKENS_DIR: &str = "engine/tokens";
pub const SNAPSHOT_FILE: &str = "snapshot.json";
pub const HOOKS_LOG: &str = "hooks.log";

/// `hooks.log` is renamed to `hooks.log.1` beyond this size.
const HOOKS_LOG_MAX: u64 = 1024 * 1024;
/// The most sessions `sessions.json` keeps (the oldest seen go first; the orchestrator and fresh registrations
/// stay).
const SESSIONS_MAX: usize = 200;
/// How long a session an engine step token registered is never pruned: longer than any default role timeout
/// (the lane's 120 minutes), so a running step keeps its role however many sessions start meanwhile.
const REGISTERED_KEEP_HOURS: i64 = 24;
/// How long an engine step token is valid after its creation (engine §5).
const STEP_TOKEN_MINUTES: i64 = 10;
/// The clock skew a token's `created` and `expires` may show against this machine.
const TOKEN_SKEW_SECONDS: i64 = 60;
/// The most lanes `lanes.json` keeps (finished lanes go first, oldest first).
const LANES_MAX: usize = 300;
/// How much of the ledger's end the hold and cut readers look at.
pub(crate) const LEDGER_TAIL: u64 = 256 * 1024;

/// The one-time registration token of one run of an engine step, stored as `engine/tokens/<nonce>.json`
/// (engine §5). It is valid for the step named `step` (the session's `CASTER_ENGINE_STEP`), for an agent role
/// only, from `created` until `expires`, at most 10 minutes ahead. Every run carries a fresh one, bound to its
/// session: a start's names the session ID the engine picked (`session_id`) and registers that session only. A
/// resume's names the session it resumes (`resume_of`), which a step token must have registered for the same
/// step, role and slice; it registers only at a SessionStart whose `source` is `resume`, and only that session
/// or, when the CLI forks a new ID, a session no registration holds yet. A token that names neither, or both,
/// registers nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct StepToken {
    pub step: String,
    pub role: Role,
    pub slice: String,
    pub worktree: String,
    /// A start's token: the only session it registers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// A resume's token: the session the run resumes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<DateTime<Utc>>,
    pub expires: DateTime<Utc>,
}

impl StepToken {
    fn new(step: &str, role: Role, slice: &str, worktree: &str, now: DateTime<Utc>) -> Self {
        Self {
            step: step.to_string(),
            role,
            slice: slice.to_string(),
            worktree: worktree.to_string(),
            session_id: None,
            resume_of: None,
            created: Some(now),
            expires: now + Duration::minutes(STEP_TOKEN_MINUTES),
        }
    }

    /// The token of a step's start in the session `session_id`, created `now` and valid for its full lifetime
    /// (10 minutes).
    pub fn for_start(
        step: &str,
        role: Role,
        slice: &str,
        worktree: &str,
        session_id: &str,
        now: DateTime<Utc>,
    ) -> Self {
        let mut t = Self::new(step, role, slice, worktree, now);
        t.session_id = Some(session_id.to_string());
        t
    }

    /// The token of a resume of the session `resume_of`, created `now` and valid for its full lifetime.
    pub fn for_resume(
        step: &str,
        role: Role,
        slice: &str,
        worktree: &str,
        resume_of: &str,
        now: DateTime<Utc>,
    ) -> Self {
        let mut t = Self::new(step, role, slice, worktree, now);
        t.resume_of = Some(resume_of.to_string());
        t
    }

    /// Whether the token may register `session`, which a SessionStart of `source` reports (engine §5): a start's
    /// only the session it names. A resume's only at a `resume` start, when `sessions` holds `resume_of` as
    /// registered by a step token for this token's step, role and slice, and `session` is `resume_of` itself or
    /// a session no registration holds (the ID a forking CLI picks). A token naming neither or both, none.
    fn binds(&self, session: &str, source: Option<&str>, sessions: &SessionsFile) -> bool {
        let session = session.trim();
        if session.is_empty() {
            return false;
        }
        let named = |s: &Option<String>| {
            s.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        match (named(&self.session_id), named(&self.resume_of)) {
            (Some(id), None) => constant_eq(id.as_bytes(), session.as_bytes()),
            (None, Some(of)) => {
                source.map(str::trim) == Some("resume")
                    && sessions.get(&of).is_some_and(|e| e.registered_for(self))
                    && (session == of || self.new_fork(sessions.get(session)))
            }
            _ => false,
        }
    }

    /// Whether `entry`, a session other than `resume_of`, is a fork of the resumed session: held by no registration
    /// and first seen no earlier than the token's creation (less the skew). An older session, such as the owner's
    /// plain interactive one, is never taken over by a resume token.
    fn new_fork(&self, entry: Option<&SessionEntry>) -> bool {
        let Some(created) = self.created else { return false };
        let since = created - Duration::seconds(TOKEN_SKEW_SECONDS);
        entry.is_none_or(|e| !e.registered() && e.first_seen.is_none_or(|f| f >= since))
    }

    /// Whether the token can register a session at `now`: an agent role, a step, created no later than the skew
    /// allows, not expired, and expiring no further ahead than its lifetime and the skew.
    fn fresh(&self, now: DateTime<Utc>) -> bool {
        let skew = Duration::seconds(TOKEN_SKEW_SECONDS);
        self.role.agent_name().is_some()
            && !self.step.trim().is_empty()
            && self.created.is_none_or(|c| c <= now + skew)
            && now <= self.expires
            && self.expires <= now + Duration::minutes(STEP_TOKEN_MINUTES) + skew
    }
}

/// One session seen in this project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct SessionEntry {
    pub session_id: String,
    /// The registered role, else `interactive`.
    pub role: Role,
    /// How the session got its registered role.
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
    /// The specialist of the registered charter `S` slice (specialists §9.3): set when a step token registered a lane
    /// or fixer for a charter slice of the trusted config that an owner act opened for that specialist (its
    /// `charter.opened` record and the act it names, [`charter_opened`]), checked once at the registration (the ledger
    /// is append-only). Every registration clears it first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charter: Option<String>,
}

impl SessionEntry {
    /// Whether a registration holds the session, including a legacy up-token or owner-prompt registration,
    /// current or demoted.
    fn registered(&self) -> bool {
        self.registered_at.is_some() || self.via.is_some() || self.role != Role::Interactive
    }

    /// Whether a step token registered the session for `token`'s step, role and slice.
    fn registered_for(&self, token: &StepToken) -> bool {
        let same = |a: &Option<String>, b: &str| a.as_deref().map(str::trim) == Some(b.trim());
        self.registered_at.is_some()
            && self.via == Some(RoleVia::StepToken)
            && self.role == token.role
            && same(&self.step, &token.step)
            && same(&self.slice, &token.slice)
            && self.worktree.as_deref().unwrap_or_default().trim() == token.worktree.trim()
    }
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
        self.prune(at);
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
        self.prune(at);
    }

    /// Registers the role and worktree of an engine step, and returns whether it did. It never overwrites a legacy
    /// registration or one for another step, role or slice: it refuses and registers nothing (engine §5), whether
    /// the token is a start's or a resume's.
    #[must_use]
    pub fn register_step(&mut self, session_id: &str, token: &StepToken, at: DateTime<Utc>) -> bool {
        if self
            .get(session_id)
            .is_some_and(|e| e.registered() && !e.registered_for(token))
        {
            return false;
        }
        let e = self.entry(session_id);
        e.role = token.role;
        e.via = Some(RoleVia::StepToken);
        e.registered_at = Some(at);
        e.step = Some(token.step.clone());
        e.slice = Some(token.slice.clone());
        e.worktree = Some(token.worktree.clone());
        e.charter = None;
        e.first_seen.get_or_insert(at);
        e.last_seen = Some(at);
        self.prune(at);
        true
    }

    /// Marks the step registration of `session_id` as the charter step of `specialist`, once the registration's
    /// caller has found that an owner act opened the slice ([`charter_opened`]: its `charter.opened` record and the
    /// act it names). A session no step token registered is left as it is.
    pub fn mark_charter(&mut self, session_id: &str, specialist: &str) {
        if let Some(e) = self
            .sessions
            .iter_mut()
            .find(|s| s.session_id == session_id && s.via == Some(RoleVia::StepToken) && s.registered_at.is_some())
        {
            e.charter = Some(specialist.to_string());
        }
    }

    /// Drops the oldest seen sessions beyond [`SESSIONS_MAX`]. It never drops the orchestrator, nor a session a token
    /// registered less than [`REGISTERED_KEEP_HOURS`] ago: a step's role must outlive the step.
    fn prune(&mut self, now: DateTime<Utc>) {
        let keep = Duration::hours(REGISTERED_KEEP_HOURS);
        let kept = |s: &SessionEntry| {
            s.role == Role::Orchestrator
                || (s.role != Role::Interactive && s.registered_at.is_some_and(|at| now - at < keep))
        };
        while self.sessions.len() > SESSIONS_MAX {
            let oldest = self
                .sessions
                .iter()
                .enumerate()
                .filter(|(_, s)| !kept(s))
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

/// The registration a step token made for this session, for the engine step `step` (the session's
/// `CASTER_ENGINE_STEP`): registered, by a step token, for an agent role and that step. `None` for a session
/// registered otherwise, or for another step.
fn step_entry(ops: &Path, session_id: &str, step: &str) -> Option<SessionEntry> {
    read_sessions(ops).get(session_id).cloned().filter(|s| {
        s.registered_at.is_some()
            && s.via == Some(RoleVia::StepToken)
            && s.role.agent_name().is_some()
            && s.step.as_deref().map(str::trim) == Some(step.trim())
    })
}

/// The role a step token registered for this session, for the engine step `step` ([`step_entry`]).
pub(crate) fn step_role(ops: &Path, session_id: &str, step: &str) -> Option<Role> {
    step_entry(ops, session_id, step).map(|s| s.role)
}

/// The slice a step token registered a session for, with the role and the charter mark of that registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepSlice {
    pub role: Role,
    /// As registered (the step token's), never empty.
    pub slice: String,
    /// [`SessionEntry::charter`].
    pub charter: Option<String>,
}

/// The slice a step token registered for this session, for the engine step `step`, on exactly [`step_role`]'s
/// conditions ([`step_entry`]); `None` when the registration names no slice.
pub(crate) fn step_slice(ops: &Path, session_id: &str, step: &str) -> Option<StepSlice> {
    let e = step_entry(ops, session_id, step)?;
    let slice = e.slice.filter(|s| !s.trim().is_empty())?;
    Some(StepSlice {
        role: e.role,
        slice,
        charter: e.charter,
    })
}

/// Whether an owner act opened the charter slice `id` for the specialist `specialist` (specialists §9.3, R-SPEC-02),
/// decided as the merge's `CHARTER_SCOPE` and `fix_scope` decide it ([`caster_core::owner::charter_opened`]): the
/// slice's `charter.opened` record for exactly that slice and specialist, and the owner act it names (a `charter` or
/// `hire` act with a provenance, at the record's time). A record alone, which a forged ledger line could be, opens
/// nothing. It reads every ledger file and parses the lines that name a `charter.opened` record of `id`, and the
/// owner acts only when such a record names that slice and specialist; a file that cannot be read counts as holding
/// none, so a lost line can only take the exemption away. Read once per step registration, never per tool call.
pub(crate) fn charter_opened(ops: &Path, id: &str, specialist: &str) -> bool {
    const RECORD: &str = "charter.opened";
    const ACT: &str = "owner.act";
    let (id, specialist) = (id.trim(), specialist.trim());
    if id.is_empty() || specialist.is_empty() {
        return false;
    }
    let Ok(ledger) = Ledger::open(ops) else {
        return false;
    };
    let mut lines: Vec<LedgerLine> = Vec::new();
    let mut acts: Vec<String> = Vec::new();
    for file in ledger.files() {
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        for l in String::from_utf8_lossy(&bytes).lines() {
            if l.contains(RECORD) && l.contains(id) {
                lines.extend(serde_json::from_str::<LedgerLine>(l).ok());
            } else if l.contains(ACT) {
                acts.push(l.to_string());
            }
        }
    }
    let recorded = lines
        .iter()
        .any(|l| matches!(&l.event, Event::CharterOpened(c) if c.id.trim() == id && c.specialist.trim() == specialist));
    if !recorded {
        return false;
    }
    lines.extend(acts.iter().filter_map(|l| serde_json::from_str::<LedgerLine>(l).ok()));
    caster_core::owner::charter_opened(&lines, id, specialist)
}

/// Whether a step token registered a session for the engine step `step` at `since` or later: the engine's sign
/// that a run's SessionStart consumed its token (engine §5).
pub fn step_registered(ops: &Path, step: &str, since: DateTime<Utc>) -> bool {
    read_sessions(ops).sessions.iter().any(|s| {
        s.via == Some(RoleVia::StepToken)
            && s.step.as_deref().map(str::trim) == Some(step.trim())
            && s.registered_at.is_some_and(|at| at >= since)
    })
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

/// Consumes the engine step token whose file name is `nonce`, under the held ops lock. It registers only when it
/// is fresh ([`StepToken::fresh`]), names `step`, the session's `CASTER_ENGINE_STEP`, and binds `session`, the
/// hook input's session, at a SessionStart of `source` ([`StepToken::binds`], against `sessions.json`). The
/// named token is deleted whatever its verdict, so it works once; every other token that is expired or invalid
/// is deleted too.
pub(crate) fn consume_step_token(
    ops: &Path,
    _lock: &OpsLock,
    nonce: &str,
    step: Option<&str>,
    session: &str,
    source: Option<&str>,
    now: DateTime<Utc>,
) -> Option<StepToken> {
    let wanted = nonce.trim();
    let step = step.map(str::trim).unwrap_or_default();
    let entries = std::fs::read_dir(ops.join(ENGINE_TOKENS_DIR)).ok()?;
    let sessions = read_sessions(ops);
    let mut consumed = None;
    for path in entries.flatten().map(|e| e.path()) {
        if !path.extension().is_some_and(|e| e == "json") {
            continue;
        }
        let token = opsfs::read_json::<StepToken>(&path).filter(|t| t.fresh(now));
        let named = !wanted.is_empty()
            && path
                .file_stem()
                .is_some_and(|stem| constant_eq(stem.to_string_lossy().as_bytes(), wanted.as_bytes()));
        if named {
            if std::fs::remove_file(&path).is_ok() && consumed.is_none() {
                consumed = token.filter(|t| t.step.trim() == step && t.binds(session, source, &sessions));
            }
        } else if token.is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
    consumed
}

/// The minimum length of a step token's nonce: 32 hex digits, 128 bits from the caller's CSPRNG.
const STEP_NONCE_MIN: usize = 32;

/// Writes the one-time token of an engine step (engine §5) as `engine/tokens/<nonce>.json`, under the ops lock,
/// before the engine spawns the step's session with `CASTER_STEP_TOKEN=<nonce>`; returns the file. The nonce is
/// the caller's (at least 32 ASCII letters or digits, so it is one plain file name); a token that already holds
/// that name is refused rather than replaced. [`consume_step_token`] deletes it at the session's start.
pub fn write_step_token(ops: &Path, nonce: &str, token: &StepToken) -> Result<PathBuf, CasterError> {
    if nonce.len() < STEP_NONCE_MIN || !nonce.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(CasterError::new(
            caster_contracts::ErrorCode::Usage,
            "a step token's nonce is 32 or more ASCII letters or digits",
        ));
    }
    let dir = ops.join(ENGINE_TOKENS_DIR);
    let path = dir.join(format!("{nonce}.json"));
    let _lock = opsfs::lock(ops)?;
    if path.exists() {
        return Err(CasterError::new(
            caster_contracts::ErrorCode::Internal,
            "a step token with this nonce exists already",
        ));
    }
    opsfs::write_json(&path, token)?;
    Ok(path)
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

/// The hold as the ledger's tail shows it: `Some` when the tail is the whole ledger or holds an act that moves the
/// hold (a hold, or a go that names no request: [`caster_core::owner::moves_the_hold`]; the newest such act decides),
/// `None` when the tail cannot tell. A go that names a request lets its quote on and decides nothing here.
pub(crate) fn hold_from_ledger(ops: &Path) -> Option<HoldState> {
    let (lines, complete) = ledger_tail(ops);
    let decisive = lines.iter().any(
        |l| matches!(&l.event, Event::OwnerAct(a) if a.provenance.is_some() && caster_core::owner::moves_the_hold(a)),
    );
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
    fn prune_keeps_the_orchestrator_and_fresh_registrations() {
        let mut f = SessionsFile::default();
        f.register_orchestrator("orch", RoleVia::UpToken, t(0));
        let tok = step_token("build", Role::Lane, 0, 10);
        assert!(f.register_step("lane-old", &tok, t(0) - Duration::hours(REGISTERED_KEEP_HOURS + 1)));
        assert!(f.register_step("lane-step", &tok, t(1)));
        for i in 0..250 {
            f.seen(&format!("s{i}"), t(2 + i), Some("startup"), None);
        }
        assert_eq!(f.sessions.len(), SESSIONS_MAX);
        assert_eq!(f.get("orch").unwrap().role, Role::Orchestrator);
        let step = f
            .get("lane-step")
            .expect("a running step's registration is never pruned");
        assert_eq!((step.role, step.via), (Role::Lane, Some(RoleVia::StepToken)));
        assert!(
            f.get("lane-old").is_none(),
            "a registration older than a day goes like any session"
        );
        assert!(f.get("s0").is_none() && f.get("s249").is_some());
    }

    fn step_token(step: &str, role: Role, created: i64, expires: i64) -> StepToken {
        StepToken {
            step: step.into(),
            role,
            slice: "G1-S1".into(),
            worktree: "wt".into(),
            session_id: Some(SESSION.into()),
            resume_of: None,
            created: Some(t(created)),
            expires: t(expires),
        }
    }

    /// The session the tokens of these tests start.
    const SESSION: &str = "s-picked";

    #[test]
    fn step_token_is_bound_to_its_step_role_and_lifetime() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let l = lock(ops).unwrap();
        let path = |nonce: &str| ops.join(ENGINE_TOKENS_DIR).join(format!("{nonce}.json"));
        let write = |nonce: &str, tok: &StepToken| opsfs::write_json(&path(nonce), tok).unwrap();
        let consume =
            |nonce: &str, step: Option<&str>, now: i64| consume_step_token(ops, &l, nonce, step, SESSION, None, t(now));

        // Forged nonces register nothing and leave a valid token in place.
        write("n0nce-good", &step_token("build", Role::Lane, 0, 10));
        for forged in ["n0nce-gooe", "n0nce-goo", "../up-token", "n0nce-good.json", " ", ""] {
            assert!(consume(forged, Some("build"), 1).is_none(), "{forged:?}");
        }
        assert!(path("n0nce-good").exists());
        // The wrong step (or none) registers nothing, and spends the token.
        assert!(consume("n0nce-good", Some("review"), 1).is_none());
        assert!(!path("n0nce-good").exists());
        assert!(
            consume("n0nce-good", Some("build"), 1).is_none(),
            "a spent token works never"
        );
        write("n0nce-nostep", &step_token("build", Role::Lane, 0, 10));
        assert!(consume("n0nce-nostep", None, 1).is_none());
        // A token naming the orchestrator or an interactive session never registers.
        for (nonce, role) in [("n0nce-orch", Role::Orchestrator), ("n0nce-int", Role::Interactive)] {
            write(nonce, &step_token("build", role, 0, 10));
            assert!(consume(nonce, Some("build"), 1).is_none(), "{role:?}");
            assert!(!path(nonce).exists(), "an invalid token is deleted");
        }
        // An expiry beyond ten minutes and the skew, or a creation in the future: refused.
        write("n0nce-far", &step_token("build", Role::Lane, 0, 60));
        assert!(consume("n0nce-far", Some("build"), 1).is_none(), "far-future expiry");
        write("n0nce-ahead", &step_token("build", Role::Lane, 5, 10));
        assert!(
            consume("n0nce-ahead", Some("build"), 1).is_none(),
            "created in the future"
        );

        // A valid token registers once; the sweep deletes the expired and invalid tokens and keeps valid ones.
        write("n0nce-expired", &step_token("build", Role::Lane, 0, 10));
        write("n0nce-other", &step_token("review", Role::Reviewer, 9, 19));
        std::fs::write(path("n0nce-junk"), "{not json").unwrap();
        write("n0nce-ok", &step_token("build", Role::Lane, 9, 19));
        let tok = consume("n0nce-ok", Some("build"), 11).expect("a fresh token for its step registers");
        assert_eq!(
            (tok.role, tok.step.as_str(), tok.slice.as_str()),
            (Role::Lane, "build", "G1-S1")
        );
        assert!(consume("n0nce-ok", Some("build"), 11).is_none(), "a token works once");
        assert!(!path("n0nce-expired").exists() && !path("n0nce-junk").exists());
        assert!(path("n0nce-other").exists());
    }

    #[test]
    fn step_token_writer_makes_what_the_hook_consumes_once() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let nonce = "0123456789abcdef0123456789ABCDEF";
        let step = "20260101-0001-build-G1-S1";
        let tok = StepToken::for_start(step, Role::Lane, "G1-S1", "C:/w/G1-S1", SESSION, t(0));
        assert_eq!((tok.created, tok.expires), (Some(t(0)), t(10)));
        assert_eq!(
            (tok.session_id.as_deref(), tok.resume_of.as_deref()),
            (Some(SESSION), None)
        );
        let path = write_step_token(ops, nonce, &tok).unwrap();
        assert_eq!(path, ops.join(ENGINE_TOKENS_DIR).join(format!("{nonce}.json")));
        assert_eq!(
            write_step_token(ops, nonce, &tok).unwrap_err().code,
            caster_contracts::ErrorCode::Internal,
            "an existing token is never replaced"
        );
        for bad in [
            "short",
            "../../up-token-0123456789abcdef0123456789",
            "0123456789abcdef0123456789abcdef.x",
        ] {
            assert_eq!(
                write_step_token(ops, bad, &tok).unwrap_err().code,
                caster_contracts::ErrorCode::Usage,
                "{bad}"
            );
        }
        let l = lock(ops).unwrap();
        let got = consume_step_token(ops, &l, nonce, Some(step), SESSION, Some("startup"), t(1)).unwrap();
        assert_eq!(got, tok);
        assert!(!path.exists());
        assert!(consume_step_token(ops, &l, nonce, Some(step), SESSION, Some("startup"), t(1)).is_none());
    }

    #[test]
    fn step_token_registers_only_its_session() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let step = "20260101-0001-build-G1-S1";
        let nonce = |n: u32| format!("{n:032}");
        let write = |n: u32, tok: &StepToken| {
            write_step_token(ops, &nonce(n), tok).unwrap();
        };
        let start = StepToken::for_start(step, Role::Lane, "G1-S1", "wt", SESSION, t(0));
        let resume = StepToken::for_resume(step, Role::Lane, "G1-S1", "wt", SESSION, t(0));
        write(1, &start);
        write(2, &start);
        write(3, &resume);
        write(4, &resume);
        let mut bare = start.clone();
        bare.session_id = None;
        write(5, &bare);
        let mut both = start.clone();
        both.resume_of = Some(SESSION.into());
        write(6, &both);
        let l = lock(ops).unwrap();
        let consume = |n: u32, session: &str, source: &str| {
            consume_step_token(ops, &l, &nonce(n), Some(step), session, Some(source), t(1))
        };

        // A start's token registers the session it names, and no other; another session spends it.
        assert!(consume(1, "s-other", "startup").is_none());
        assert!(!ops.join(ENGINE_TOKENS_DIR).join(format!("{}.json", nonce(1))).exists());
        assert_eq!(consume(2, SESSION, "startup"), Some(start.clone()));
        update_sessions(ops, &l, |f| assert!(f.register_step(SESSION, &start, t(1)))).unwrap();
        // A resume's token registers, at a resume, the session it resumes or a new one (a forking CLI's).
        assert_eq!(resume.resume_of.as_deref(), Some(SESSION));
        assert_eq!(consume(3, "s-forked-at-resume", "resume"), Some(resume));
        assert!(consume(4, "", "resume").is_none(), "no session, no registration");
        // A token that names no session, or both kinds, registers nothing.
        assert!(consume(5, SESSION, "startup").is_none());
        assert!(consume(6, SESSION, "resume").is_none());
    }

    /// Engine §5: a resume token is no bearer token. It registers at a `resume` start only, only when the session
    /// it resumes is a step token's registration for the same step, role and slice, and only that session or one
    /// no registration holds.
    #[test]
    fn a_resume_token_needs_a_resume_start_and_the_step_registration_it_resumes() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let step = "20260101-0001-build-G1-S1";
        let start = StepToken::for_start(step, Role::Lane, "G1-S1", "wt", SESSION, t(0));
        update_sessions(ops, &lock(ops).unwrap(), |f| {
            assert!(f.register_step(SESSION, &start, t(0)));
            f.register_orchestrator("orch", RoleVia::UpToken, t(0));
            f.seen("plain", t(-30), Some("startup"), None);
            f.seen("fork", t(1), Some("resume"), None);
        })
        .unwrap();
        let mut n = 0u32;
        let mut attempt = |tok: &StepToken, session: &str, source: Option<&str>| {
            n += 1;
            let nonce = format!("{n:032}");
            write_step_token(ops, &nonce, tok).unwrap();
            let l = lock(ops).unwrap();
            consume_step_token(ops, &l, &nonce, Some(&tok.step), session, source, t(1))
        };
        let resume =
            |step: &str, role: Role, slice: &str, of: &str| StepToken::for_resume(step, role, slice, "wt", of, t(0));

        // The resume of the step's own session, at a resume start: it registers that session again.
        let ok = resume(step, Role::Lane, "G1-S1", SESSION);
        assert_eq!(attempt(&ok, SESSION, Some("resume")), Some(ok.clone()));
        // Any other source registers nothing.
        for source in [Some("startup"), Some("clear"), Some("compact"), None] {
            assert!(attempt(&ok, SESSION, source).is_none(), "{source:?}");
        }
        // A forged resume for another step, role or slice than the registration holds registers nothing.
        for forged in [
            resume("20260101-0002-build-G1-S1", Role::Lane, "G1-S1", SESSION),
            resume(step, Role::Reviewer, "G1-S1", SESSION),
            resume(step, Role::Lane, "G9-S9", SESSION),
        ] {
            assert!(attempt(&forged, SESSION, Some("resume")).is_none(), "{forged:?}");
            assert!(attempt(&forged, "s-new", Some("resume")).is_none(), "{forged:?}");
        }
        // A resume of a session no step token registered (the orchestrator, a plain or unknown session).
        for of in ["orch", "plain", "s-unknown"] {
            let tok = resume(step, Role::Lane, "G1-S1", of);
            assert!(attempt(&tok, of, Some("resume")).is_none(), "{of}");
            assert!(attempt(&tok, "s-new", Some("resume")).is_none(), "{of}");
        }
        // A valid resume never reaches a session another registration holds: the orchestrator stays.
        assert!(attempt(&ok, "orch", Some("resume")).is_none());
        assert_eq!(read_sessions(ops).get("orch").unwrap().role, Role::Orchestrator);
        // A session seen before the token, such as the owner's plain interactive one, is never taken over.
        assert!(attempt(&ok, "plain", Some("resume")).is_none());
        assert_eq!(read_sessions(ops).get("plain").unwrap().role, Role::Interactive);
        // A session first seen after the token was made, held by no registration, is a forking CLI's new ID.
        assert_eq!(attempt(&ok, "fork", Some("resume")), Some(ok.clone()));
        // A resume token for another worktree registers nothing.
        let elsewhere = StepToken::for_resume(step, Role::Lane, "G1-S1", "wt-other", SESSION, t(0));
        assert!(attempt(&elsewhere, SESSION, Some("resume")).is_none());
    }

    /// Engine §5: a step registration never overwrites a registration made another way or for another step.
    #[test]
    fn register_step_never_overwrites_another_registration() {
        let step = "20260101-0001-build-G1-S1";
        let lane = StepToken::for_start(step, Role::Lane, "G1-S1", "wt", "s", t(0));
        let mut f = SessionsFile::default();
        f.register_orchestrator("orch", RoleVia::UpToken, t(0));
        f.register_orchestrator("owner-typed", RoleVia::UserPrompt, t(0));
        f.register_orchestrator("orch", RoleVia::UpToken, t(0));
        assert!(f.register_step("step-s", &lane, t(0)));
        f.seen("plain", t(0), Some("startup"), None);
        let before = f.clone();

        // The orchestrator, a demoted owner-typed orchestrator, and another step's registration stay as they were.
        let other = StepToken::for_start("20260101-0002-review-G1-S1", Role::Reviewer, "G1-S1", "wt", "s", t(0));
        assert!(!f.register_step("orch", &lane, t(1)));
        assert!(!f.register_step("owner-typed", &lane, t(1)));
        assert!(!f.register_step("step-s", &other, t(1)));
        let mut resume = StepToken::for_resume(step, Role::Reviewer, "G1-S1", "wt", "step-s", t(0));
        assert!(!f.register_step("step-s", &resume, t(1)), "another role");
        resume.role = Role::Lane;
        resume.slice = "G9-S9".into();
        assert!(!f.register_step("step-s", &resume, t(1)), "another slice");
        assert_eq!(f, before);

        // The same step's registration again, a session only seen and a new one: registered.
        assert!(f.register_step("step-s", &lane, t(2)));
        assert_eq!(f.get("step-s").unwrap().registered_at, Some(t(2)));
        assert!(f.register_step("plain", &lane, t(2)));
        assert!(f.register_step("s-new", &lane, t(2)));
        assert_eq!(f.get("orch").unwrap().role, Role::Orchestrator);
    }

    /// Specialists §9.3: the slice of a session, for the charter exemption, comes only from a step token's
    /// registration for the session's own step, as its role does; a registration is never marked a charter step by
    /// another way, and every registration clears the mark.
    #[test]
    fn step_slice_requires_step_token_registration() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let step = "20260101-0001-build-DOC0-S1";
        let tok = StepToken::for_start(step, Role::Lane, "DOC0-S1", "wt", "s", t(0));
        update_sessions(ops, &lock(ops).unwrap(), |f| {
            assert!(f.register_step("s", &tok, t(1)));
            f.mark_charter("s", "alpha");
            f.register_orchestrator("orch", RoleVia::UpToken, t(1));
            f.mark_charter("orch", "alpha");
            f.seen("plain", t(1), Some("startup"), None);
            f.mark_charter("plain", "alpha");
        })
        .unwrap();
        let got = step_slice(ops, "s", step).expect("the step's own registration");
        assert_eq!(
            got,
            StepSlice {
                role: Role::Lane,
                slice: "DOC0-S1".into(),
                charter: Some("alpha".into()),
            }
        );
        assert_eq!(step_role(ops, "s", step), Some(Role::Lane));
        // Another step, an unknown session, a session registered otherwise or only seen: no slice.
        assert_eq!(step_slice(ops, "s", "20260101-0002-build-DOC0-S1"), None);
        assert_eq!(step_slice(ops, "s", ""), None);
        assert_eq!(step_slice(ops, "s-unknown", step), None);
        for other in ["orch", "plain"] {
            assert_eq!(step_slice(ops, other, step), None, "{other}");
            assert_eq!(read_sessions(ops).get(other).unwrap().charter, None, "{other}");
        }
        // A registration with no timestamp, made another way, or for a role with no agent: none.
        for broken in [
            |e: &mut SessionEntry| e.registered_at = None,
            |e: &mut SessionEntry| e.via = Some(RoleVia::UpToken),
            |e: &mut SessionEntry| e.role = Role::Orchestrator,
            |e: &mut SessionEntry| e.slice = Some(" ".into()),
        ] {
            let mut f = read_sessions(ops);
            broken(f.sessions.iter_mut().find(|e| e.session_id == "s").unwrap());
            let dir = tempfile::tempdir().unwrap();
            opsfs::write_json(&dir.path().join(SESSIONS_FILE), &f).unwrap();
            assert_eq!(step_slice(dir.path(), "s", step), None);
        }
        // The same step registered again (a resume) clears the mark until its registration finds the record.
        update_sessions(ops, &lock(ops).unwrap(), |f| assert!(f.register_step("s", &tok, t(2)))).unwrap();
        assert_eq!(step_slice(ops, "s", step).unwrap().charter, None);
    }

    /// Specialists §9.3 (SP5.c): the registration's lookup is the merge's, the slice's `charter.opened` record for
    /// exactly that slice and specialist and the owner act it names, read across rotated files; a record whose act
    /// is missing, lacks a provenance or a hire's commit, or is another specialist's opens nothing.
    #[test]
    fn hook_charter_opened_reads_the_record_and_its_act_across_files() {
        use caster_contracts::ledger::CharterOpened;
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        assert!(!charter_opened(ops, "DOC0-S1", "alpha"), "no ledger");
        let record = |id: &str, specialist: &str, act: i64| {
            let mut c = CharterOpened::default();
            c.id = id.into();
            c.specialist = specialist.into();
            c.act = serde_json::to_value(t(act)).unwrap().as_str().unwrap().to_string();
            Event::CharterOpened(c)
        };
        let charter = |specialist: &str, provenance: bool| {
            let mut a = OwnerAct::default();
            a.act = ActKind::Charter;
            a.specialist = Some(specialist.into());
            a.provenance = provenance.then(|| Provenance::Tty(TtyProvenance::default()));
            Event::OwnerAct(a)
        };
        // An act and its record, rotated away by the next append; then a line that names the kinds and a slice in
        // its text, and more records, in the live file.
        let ledger = Ledger::open(ops).unwrap();
        ledger
            .append_at(t(0), charter("alpha", true), Source::default())
            .unwrap();
        ledger
            .append_at(t(0), record("DOC0-S1", "alpha", 0), Source::default())
            .unwrap();
        let mut act = OwnerAct::default();
        act.act = ActKind::Hold;
        act.reason = Some("DOC0-S2 charter.opened owner.act".into());
        let rotating = Ledger::open(ops).unwrap().with_rotation_at(1);
        rotating
            .append_at(t(1), Event::OwnerAct(act), Source::default())
            .unwrap();
        ledger
            .append_at(t(2), charter("beta", true), Source::default())
            .unwrap();
        ledger
            .append_at(t(2), record("ART0-S1", "beta", 2), Source::default())
            .unwrap();
        // Records with no act of their own behind them: none at that time, another specialist's, one without a
        // provenance.
        ledger
            .append_at(t(3), record("DOC0-S2", "alpha", 9), Source::default())
            .unwrap();
        ledger
            .append_at(t(3), record("DOC0-S3", "alpha", 2), Source::default())
            .unwrap();
        ledger
            .append_at(t(4), charter("alpha", false), Source::default())
            .unwrap();
        ledger
            .append_at(t(4), record("DOC0-S4", "alpha", 4), Source::default())
            .unwrap();
        // A hire act (specialists §6.1): it opens the Head's slices whoever is hired, never another specialist's;
        // one that names no commit opens nothing.
        let hire = |specialist: &str, sha: bool| {
            let mut a = OwnerAct::default();
            a.act = ActKind::Hire;
            a.specialist = Some(specialist.into());
            a.sha = sha.then(|| "0123456789abcdef0123456789abcdef01234567".into());
            a.provenance = Some(Provenance::Tty(TtyProvenance::default()));
            Event::OwnerAct(a)
        };
        ledger.append_at(t(5), hire("beta", true), Source::default()).unwrap();
        ledger
            .append_at(t(5), record("CORE0-S1", "head", 5), Source::default())
            .unwrap();
        ledger
            .append_at(t(5), record("DOC0-S6", "alpha", 5), Source::default())
            .unwrap();
        ledger.append_at(t(6), hire("alpha", false), Source::default()).unwrap();
        ledger
            .append_at(t(6), record("DOC0-S7", "alpha", 6), Source::default())
            .unwrap();
        assert!(ledger.files().len() >= 2, "{:?}", ledger.files());
        assert!(charter_opened(ops, "DOC0-S1", "alpha"), "found in the rotated file");
        assert!(charter_opened(ops, "ART0-S1", "beta"));
        assert!(charter_opened(ops, "CORE0-S1", "head"), "the Head's slice of a hire");
        for (id, specialist) in [
            ("DOC0-S1", "beta"),
            ("ART0-S1", "alpha"),
            ("DOC0-S2", "alpha"),
            ("DOC0-S3", "alpha"),
            ("DOC0-S4", "alpha"),
            ("DOC0-S5", "alpha"),
            ("DOC0-S6", "alpha"),
            ("DOC0-S7", "alpha"),
            ("DOC0-S", "alpha"),
            ("DOC0-S1", ""),
            ("", "alpha"),
        ] {
            assert!(!charter_opened(ops, id, specialist), "{id:?} {specialist:?}");
        }
    }

    #[test]
    fn step_registered_tells_a_registration_at_or_after_a_time() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let step = "20260101-0001-build-G1-S1";
        assert!(!step_registered(ops, step, t(0)), "no sessions file");
        let tok = StepToken::for_start(step, Role::Lane, "G1-S1", "wt", "s", t(0));
        update_sessions(ops, &lock(ops).unwrap(), |f| assert!(f.register_step("s", &tok, t(5)))).unwrap();
        assert!(step_registered(ops, step, t(5)));
        assert!(
            !step_registered(ops, step, t(6)),
            "an earlier registration (the start's, at a resume)"
        );
        assert!(!step_registered(ops, "20260101-0002-build-G1-S1", t(0)), "another step");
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

    /// Specialists §5.1: a go that names a request lets its quote on and moves no hold, so a tail that holds only
    /// such a go cannot tell the hold (which a rotated file may hold), rather than reading it lifted.
    #[test]
    fn a_go_naming_a_request_decides_no_hold_in_the_tail() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let owner = |kind: ActKind, request: Option<&str>| {
            let mut a = OwnerAct::default();
            a.act = kind;
            a.request = request.map(str::to_string);
            a.provenance = Some(Provenance::Tty(TtyProvenance::default()));
            Event::OwnerAct(a)
        };
        // The hold, rotated away by the next append; then a go that names a request, in the live file.
        let ledger = Ledger::open(ops).unwrap();
        ledger
            .append_at(t(0), owner(ActKind::Hold, None), Source::default())
            .unwrap();
        let rotating = Ledger::open(ops).unwrap().with_rotation_at(1);
        rotating
            .append_at(t(1), owner(ActKind::Go, Some("R3")), Source::default())
            .unwrap();
        assert!(ledger.files().len() >= 2, "{:?}", ledger.files());
        assert_eq!(hold_from_ledger(ops), None, "the tail cannot tell");
        ledger
            .append_at(t(2), owner(ActKind::Go, None), Source::default())
            .unwrap();
        assert_eq!(
            hold_from_ledger(ops),
            Some(HoldState::default()),
            "a go of all work decides"
        );
    }
}
