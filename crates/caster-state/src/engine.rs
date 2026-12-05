//! The engine's files under `@ops/engine/` (docs/design/engine.md §2, §3), as the CLI, the status card and the
//! engine itself read them: the lock and its live-pid rule, `state.json`, the step records, the stop request, the
//! one-time start token, and the job directories with their one-time tokens (§3.4), and from them whether a proof
//! job runs, which approval acts from a prompt or the app wait for (docs/design/specialists.md §7.9). The engine
//! process (crate `caster-engine`) writes the lock, the state, the steps and the jobs; `engine start` writes the
//! start token and `engine stop` the request.

use caster_contracts::config::ProjectConfig;
use caster_contracts::engine::{
    EngineLock, EnginePlan, EngineState, EngineStatus, EngineStepItem, EngineSummary, EngineWord, PausedSpecialist,
    StepRecord, StepState, WaitingStep,
};
use caster_contracts::ledger::{ActKind, Provenance};
use caster_contracts::state::HeldSpecialist;
use caster_contracts::{CasterError, ErrorCode};
use caster_io::opsfs;
use caster_op::{EnvFacts, ProjectHandle};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The specialist whose step a step of a slice is, from the trusted config (docs/design/specialists.md §3.5, §9.2):
/// [`caster_core::config::specialist_of`]. The engine resolves it when a step starts and records it on the step's
/// agent; a step keeps the specialist it started as.
pub use caster_core::config::specialist_of;

/// The specialists' display names, which the engine replaces with their IDs in every text it sends a step
/// (docs/design/specialists.md §5.1, R-SPEC-04): [`caster_core::config::DisplayNames`].
pub use caster_core::config::DisplayNames;

/// Whether a step of a slice is a control, whose contract gets no specialist block, and whether an ID is a
/// specialist's, before it names a file (docs/design/specialists.md §9.2): [`caster_core::config::is_control_slice`],
/// [`caster_core::config::is_specialist_id`]. Whether an ID is a charter slice's, which only an owner act opens and
/// a plan step may not make (§9.3): [`caster_core::config::is_charter_slice`].
pub use caster_core::config::{is_charter_slice, is_control_slice, is_specialist_id};

/// Intake's routing (docs/design/specialists.md §4): whether a slice's touched paths overlap, or lie inside, a
/// specialist's owned and class paths ([`caster_core::config::paths_overlap`], [`caster_core::config::path_inside`]).
pub use caster_core::config::{path_inside, paths_overlap};

/// The owner's requests intake takes in (§5.1), read from the ledger lines of [`REQUEST_KINDS`]:
/// [`caster_core::owner::open_requests`], [`caster_core::owner::requests_open`] (those past `[owner]
/// request_grace_s`), [`caster_core::owner::request_act`], [`caster_core::owner::request_cancelled`] (a cancel names
/// the request, before intake or after it), and the Head's ID.
pub use caster_core::owner::{
    HEAD, REQUEST_KINDS, open_requests, request_act, request_cancelled, request_number, requests_open,
};

/// A request's quote (§5.1), read from the ledger lines of [`QUOTE_KINDS`]: [`caster_core::owner::plan_quote`]; a
/// held one's slices wait for the owner's go before the engine adds them.
pub use caster_core::owner::{QUOTE_KINDS, Quote, plan_quote};

/// The specialists the owner holds one by one (R-SPEC-05), from the owner's `hold` and `go` acts that name one:
/// [`caster_core::owner::held_specialists`].
pub use caster_core::owner::held_specialists;

/// The specialists that start nothing now (docs/design/specialists.md §3.1, §9.2, §9.4, R-SPEC-05), by ID, each with
/// the line that says why and how it ends: retired in the trusted config (`paused = true`), held by the owner
/// (`caster hold <name>`, `held`), or paused by the engine (`state.json`'s `paused_specialists`, a contract nonce not
/// echoed: [`pause_line`]); one with several gets each line, joined by `; `. Only the specialists the config declares
/// count. `next`'s launches and the engine's plan, its resumes and its recovery all read this one function, so the
/// three never drift apart; the Head and every other specialist go on.
pub fn stopped_specialists(
    cfg: &ProjectConfig,
    held: &[HeldSpecialist],
    paused: &[PausedSpecialist],
) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, s) in &cfg.specialists {
        if s.paused {
            out.entry(id.clone()).or_default().push(format!(
                "specialist `{id}` is retired (`paused = true` in caster.toml): it starts nothing"
            ));
        }
    }
    for h in held.iter().filter(|h| cfg.specialists.contains_key(&h.specialist)) {
        let why = h
            .reason
            .as_deref()
            .map(|r| format!(" ({})", caster_io::text::one_line(r, 120)))
            .unwrap_or_default();
        out.entry(h.specialist.clone()).or_default().push(format!(
            "the owner holds specialist `{}`{why}: `caster go {}` lets its steps start again",
            h.specialist, h.specialist
        ));
    }
    for p in paused.iter().filter(|p| cfg.specialists.contains_key(&p.specialist)) {
        out.entry(p.specialist.clone()).or_default().push(pause_line(p));
    }
    out.into_iter().map(|(id, lines)| (id, lines.join("; "))).collect()
}

/// The reason line of a specialist the engine paused (specialists §9.2): why, and how the owner lifts it.
pub fn pause_line(p: &PausedSpecialist) -> String {
    let how = match p.question {
        Some(n) => format!("answer Q{n} to let its steps start again"),
        None => "the engine could not ask the owner yet and asks again at its next tick".to_string(),
    };
    format!(
        "specialist `{}` is paused: its step {} did not echo its contract nonce; {how}",
        p.specialist, p.step
    )
}

/// The engine's directory in the ops dir, its step records' directory, their order and their reader: in caster-io,
/// which the merge reads them through too (the proof receipts that count, `caster_io::receipts`).
pub use caster_io::opsfs::{ENGINE_DIR, STEPS_DIR, read_steps, read_steps_checked, step_order, steps_dir};
/// The lock file in the engine's directory.
pub const LOCK_FILE: &str = "engine.lock";
/// The stop request `engine stop` writes and the engine consumes.
pub const STOP_FILE: &str = "stop.json";
/// The one-time token `engine start` writes and the engine it starts consumes.
pub const START_TOKEN_FILE: &str = "start-token.json";
/// The engine's stdout and stderr.
pub const LOG_FILE: &str = "engine.log";
/// The slices a plan step returned, until every one is in the plan (E3).
pub const PLAN_FILE: &str = "plan.json";
/// How long a start token stays valid: `engine start` waits for the engine far less.
pub const START_TOKEN_TTL_SECS: i64 = 120;
/// The state file (`STATE_FILE`); the job directories (engine §3.4), `jobs/<step>/` (`JOBS_DIR`), one per job step,
/// with the job's items (`JOB_FILE`), its results, `results/<n>.json` (`JOB_RESULTS_DIR`, one per finished item,
/// `n` counting from 1) and the item its worker runs now, `{n, pid, pid_started}` (`JOB_RUNNING_FILE`): in caster-io,
/// which reads them to tell whether a proof job runs ([`running_proof`]).
pub use caster_io::proofjob::{JOB_FILE, JOB_RESULTS_DIR, JOB_RUNNING_FILE, JOBS_DIR, STATE_FILE};
/// A job's one-time token, which its worker consumes before it runs anything.
pub const JOB_TOKEN_FILE: &str = "token.json";
/// How long a job token stays valid: the engine starts the worker right after it writes the token.
pub const JOB_TOKEN_TTL_SECS: i64 = 120;

/// `@ops/engine/`.
pub fn dir(ops: &Path) -> PathBuf {
    ops.join(ENGINE_DIR)
}

pub fn lock_path(ops: &Path) -> PathBuf {
    dir(ops).join(LOCK_FILE)
}

pub fn state_path(ops: &Path) -> PathBuf {
    dir(ops).join(STATE_FILE)
}

/// `steps/<step>.json`.
pub fn step_path(ops: &Path, step: &str) -> PathBuf {
    steps_dir(ops).join(format!("{step}.json"))
}

/// `steps/<step>.jsonl`, where an agent step streams.
pub fn stream_path(ops: &Path, step: &str) -> PathBuf {
    steps_dir(ops).join(format!("{step}.jsonl"))
}

pub fn stop_path(ops: &Path) -> PathBuf {
    dir(ops).join(STOP_FILE)
}

pub fn start_token_path(ops: &Path) -> PathBuf {
    dir(ops).join(START_TOKEN_FILE)
}

pub fn log_path(ops: &Path) -> PathBuf {
    dir(ops).join(LOG_FILE)
}

/// `@ops/engine/jobs/`.
pub fn jobs_dir(ops: &Path) -> PathBuf {
    dir(ops).join(JOBS_DIR)
}

/// `@ops/engine/jobs/<step>/`: the only directory the engine reads a job step's results from.
pub fn job_dir(ops: &Path, step: &str) -> PathBuf {
    jobs_dir(ops).join(step)
}

/// `<job dir>/results/<n>.json`: item `n`'s result (from 1).
pub fn job_result_path(job_dir: &Path, n: u32) -> PathBuf {
    job_dir.join(JOB_RESULTS_DIR).join(format!("{n}.json"))
}

/// `@ops/engine/plan.json`: a plan step's slices waiting to be added to the plan (E3).
pub fn plan_path(ops: &Path) -> PathBuf {
    dir(ops).join(PLAN_FILE)
}

/// The plan a plan step returned and the engine has not added to the plan in full yet; `None` when there is none.
pub fn read_plan(ops: &Path) -> Option<EnginePlan> {
    opsfs::read_json(&plan_path(ops))
}

/// This machine's name, from the environment (`COMPUTERNAME`, `HOSTNAME` or `HOST`); empty when none is set.
pub fn host(env: &EnvFacts) -> String {
    ["COMPUTERNAME", "HOSTNAME", "HOST"]
        .iter()
        .filter_map(|k| env.get(k))
        .map(str::trim)
        .find(|v| !v.is_empty())
        .unwrap_or("")
        .to_string()
}

/// Whether a lock may still be held: its process is alive on this machine, or it was taken on another machine,
/// where its process cannot be checked (the run lock's rule).
pub fn lock_live(lock: &EngineLock, this_host: &str) -> bool {
    let local = lock.host.trim().is_empty() || lock.host.trim().eq_ignore_ascii_case(this_host);
    !local || caster_io::proc::pid_alive(lock.pid)
}

pub fn read_lock(ops: &Path) -> Option<EngineLock> {
    opsfs::read_json(&lock_path(ops))
}

/// The lock of a live engine, if one holds it.
pub fn live_lock(ops: &Path, env: &EnvFacts) -> Option<EngineLock> {
    read_lock(ops).filter(|l| lock_live(l, &host(env)))
}

pub fn read_state(ops: &Path) -> Option<EngineState> {
    opsfs::read_json(&state_path(ops))
}

pub fn read_step(ops: &Path, step: &str) -> Option<StepRecord> {
    opsfs::read_json(&step_path(ops, step))
}

/// The proof job that runs now, with about how long it has left (docs/design/specialists.md §7.9): one reading, in
/// caster-io so the UserPromptSubmit hook shares it, of the step records and `state.json`, each job's worker and
/// item checked by pid and start time ([`caster_io::proofjob::running_proof`]).
pub use caster_io::proofjob::{RunningProof, running_proof};

/// The refusal of an owner act of `kind` recorded from `from` while a proof job runs (docs/design/specialists.md
/// §7.9), or `None`: an approval act from anywhere but the terminal ([`caster_core::owner::waits_for_proof`]),
/// `RUN_ACTIVE`, with the wait in the owner's words and the act's terminal form, which does not wait
/// ([`caster_core::owner::proof_wait_reason`]). The app reads it before its dialog and the owner ops right before they
/// write the act's line, so a job that starts while the dialog is open still refuses the act.
pub fn approval_refusal(
    p: &ProjectHandle,
    kind: ActKind,
    from: &Provenance,
    now: DateTime<Utc>,
) -> Option<CasterError> {
    if !caster_core::owner::waits_for_proof(kind, from) {
        return None;
    }
    let job = running_proof(&p.ops_dir, now)?;
    let loc = caster_core::locale::resolve(&p.config);
    Some(
        CasterError::new(
            ErrorCode::RunActive,
            caster_core::owner::proof_wait_reason(kind, &loc, job.eta_min),
        )
        .with_run("caster engine status"),
    )
}

/// `engine status`: the state word (`stopped` unless a live engine holds the lock), the steps that wait on the owner
/// (engine §7), and the newest `limit` steps.
pub fn status(p: &ProjectHandle, env: &EnvFacts, limit: usize) -> EngineStatus {
    let ops = &p.ops_dir;
    let lock = live_lock(ops, env);
    let state = read_state(ops);
    let mut out = EngineStatus::default();
    out.project = p.id.clone();
    out.live = lock.is_some();
    if let Some(l) = &lock {
        out.pid = Some(l.pid);
        out.started_at = l.started_at;
    }
    match (&lock, &state) {
        (Some(_), Some(s)) => {
            out.state = s.state;
            out.reason = s.reason.clone();
            if s.state == EngineWord::Limited {
                out.limited_until = s.limited_until;
            }
        }
        (Some(_), None) => out.state = EngineWord::Running,
        (None, Some(s)) if s.state != EngineWord::Stopped => {
            out.state = EngineWord::Stopped;
            out.interrupted = true;
            out.reason = format!(
                "the engine (pid {}) ended without a stop; start it again to resume its steps",
                s.pid
            );
        }
        (None, Some(s)) => {
            out.state = EngineWord::Stopped;
            out.reason = s.reason.clone();
        }
        (None, None) => {}
    }
    if let Some(s) = &state {
        out.last_tick = s.last_tick;
        if out.started_at.is_none() {
            out.started_at = s.started_at;
        }
    }
    let mut steps = read_steps(ops);
    out.waiting = steps
        .iter()
        .filter(|s| s.state == StepState::WaitingOwner)
        .map(|s| {
            let mut w = WaitingStep::default();
            w.step = s.step.clone();
            w.kind = s.kind;
            w.slice = s.slice.clone();
            w.questions = s.questions.clone();
            w.since = s.waiting_since;
            w
        })
        .collect();
    steps.reverse();
    let total = steps.len();
    steps.truncate(limit);
    out.more = u32::try_from(total - steps.len()).unwrap_or(u32::MAX);
    out.steps = steps;
    out.specialists = p
        .config
        .specialists
        .iter()
        .map(|(id, s)| {
            let mut l = caster_contracts::engine::SpecialistLabel::default();
            l.id = id.clone();
            l.name = s.name.trim().to_string();
            l.scope = s.scope.trim().to_string();
            l
        })
        .collect();
    out
}

/// The engine in the StatusCard: `None` when the project never ran one.
pub fn summary(p: &ProjectHandle, env: &EnvFacts, now: DateTime<Utc>) -> Option<EngineSummary> {
    let ops = &p.ops_dir;
    if !state_path(ops).is_file() && !lock_path(ops).is_file() {
        return None;
    }
    let status = status(p, env, usize::MAX);
    let mut s = EngineSummary::default();
    s.state = status.state;
    s.reason = status.reason;
    s.live = status.live;
    s.running = status
        .steps
        .iter()
        .rev()
        .filter(|r| r.state == StepState::Running)
        .map(|r| {
            let mut i = EngineStepItem::default();
            i.step = r.step.clone();
            i.kind = r.kind;
            i.slice = r.slice.clone();
            i.role = r.agent.as_ref().map(|a| a.role);
            i.age_min = r
                .started_at
                .map_or(0, |t| u32::try_from((now - t).num_minutes().max(0)).unwrap_or(u32::MAX));
            i
        })
        .collect();
    Some(s)
}

/// `@ops/engine/start-token.json`: the one-time token of `engine start`. The engine it starts presents the nonce
/// in `CASTER_ENGINE_TOKEN`; without it, `caster-engine run` refuses, so the engine starts only through the owner
/// act.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct StartToken {
    pub nonce: String,
    pub created: Option<DateTime<Utc>>,
    pub expires: Option<DateTime<Utc>>,
}

impl StartToken {
    pub fn new(nonce: String, now: DateTime<Utc>) -> Self {
        Self {
            nonce,
            created: Some(now),
            expires: Some(now + Duration::seconds(START_TOKEN_TTL_SECS)),
        }
    }
}

/// Writes the start token under the ops lock.
pub fn write_start_token(ops: &Path, token: &StartToken) -> Result<(), CasterError> {
    create_dir(&dir(ops))?;
    let _lock = opsfs::lock(ops)?;
    opsfs::write_json(&start_token_path(ops), token)
}

/// Claims a start for `engine start`, under the ops lock: refused with `RUN_ACTIVE` while a live engine holds the
/// lock or another start's token is still fresh; otherwise `token` is written. An expired token is replaced.
pub fn claim_start(ops: &Path, env: &EnvFacts, token: &StartToken, now: DateTime<Utc>) -> Result<(), CasterError> {
    create_dir(&dir(ops))?;
    let _lock = opsfs::lock(ops)?;
    if let Some(l) = live_lock(ops, env) {
        return Err(CasterError::new(
            ErrorCode::RunActive,
            format!("the engine is already running (pid {})", l.pid),
        )
        .with_run("caster engine status"));
    }
    if let Some(other) = opsfs::read_json::<StartToken>(&start_token_path(ops))
        && other.expires.is_some_and(|e| now <= e)
    {
        let until = other
            .expires
            .map(|e| e.format("%H:%M:%S UTC").to_string())
            .unwrap_or_default();
        return Err(CasterError::new(
            ErrorCode::RunActive,
            format!("an engine start is in progress (its token is valid until {until})"),
        )
        .with_run("caster engine status"));
    }
    opsfs::write_json(&start_token_path(ops), token)
}

/// Removes the start token (a start that failed or timed out).
pub fn drop_start_token(ops: &Path) {
    let _ = std::fs::remove_file(start_token_path(ops));
}

/// Consumes the start token under the ops lock: the file is deleted whatever the verdict, and the nonce must match
/// (compared in constant time) a token that is not expired and not from the future (60 s of skew).
pub fn consume_start_token(ops: &Path, nonce: &str, now: DateTime<Utc>) -> Result<(), CasterError> {
    let refused = || {
        CasterError::new(
            ErrorCode::OwnerOnly,
            "the engine starts only through `caster engine start`, an owner act",
        )
        .with_run("caster engine start")
    };
    let path = start_token_path(ops);
    let _lock = opsfs::lock(ops)?;
    let token: Option<StartToken> = opsfs::read_json(&path);
    let _ = std::fs::remove_file(&path);
    let token = token.ok_or_else(refused)?;
    let skew = Duration::seconds(60);
    let fresh = token.created.is_some_and(|c| c <= now + skew) && token.expires.is_some_and(|e| now <= e);
    if !fresh || nonce.is_empty() || !same_secret(token.nonce.as_bytes(), nonce.as_bytes()) {
        return Err(refused());
    }
    Ok(())
}

/// Equality in time that does not depend on where the inputs differ.
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `<job dir>/token.json`: the one-time token of a job's worker (engine §3.4). The engine writes it right before it
/// starts the worker, which presents the nonce in `CASTER_JOB_TOKEN` and consumes the file before it runs anything;
/// without it `caster-engine job` refuses, so a worker runs only for a job the engine started. `digest` is the
/// SHA-256 of the `job.json` the engine wrote, which the worker checks before it runs an item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct JobToken {
    pub nonce: String,
    pub digest: String,
    pub created: Option<DateTime<Utc>>,
    pub expires: Option<DateTime<Utc>>,
}

impl JobToken {
    pub fn new(nonce: String, digest: String, now: DateTime<Utc>) -> Self {
        Self {
            nonce,
            digest,
            created: Some(now),
            expires: Some(now + Duration::seconds(JOB_TOKEN_TTL_SECS)),
        }
    }
}

/// Writes a job's token (replacing one a worker never consumed).
pub fn write_job_token(job_dir: &Path, token: &JobToken) -> Result<(), CasterError> {
    opsfs::write_json(&job_dir.join(JOB_TOKEN_FILE), token)
}

/// Consumes a job's token for its worker: the file is deleted whatever the verdict, and only the caller whose delete
/// removed it may use it (single use, also against a second worker racing the first); the nonce must match
/// (compared in constant time) a token that is not expired and not from the future (60 s of skew). Returns the
/// token, whose `digest` names the `job.json` the worker may run.
pub fn consume_job_token(job_dir: &Path, nonce: &str, now: DateTime<Utc>) -> Result<JobToken, CasterError> {
    let refused = || {
        CasterError::new(
            ErrorCode::PolicyDenied,
            "a job worker starts only from the engine, with the one-time token it wrote for that job",
        )
    };
    let path = job_dir.join(JOB_TOKEN_FILE);
    let token: Option<JobToken> = opsfs::read_json(&path);
    let removed = std::fs::remove_file(&path).is_ok();
    let token = token.filter(|_| removed).ok_or_else(refused)?;
    let skew = Duration::seconds(60);
    let fresh = token.created.is_some_and(|c| c <= now + skew) && token.expires.is_some_and(|e| now <= e);
    if !fresh || nonce.is_empty() || !same_secret(token.nonce.as_bytes(), nonce.as_bytes()) {
        return Err(refused());
    }
    Ok(token)
}

/// `stop.json`: when `engine stop` asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct StopRequest {
    pub requested_at: Option<DateTime<Utc>>,
}

/// Asks the running engine to stop.
pub fn request_stop(ops: &Path, now: DateTime<Utc>) -> Result<(), CasterError> {
    create_dir(&dir(ops))?;
    let r = StopRequest {
        requested_at: Some(now),
    };
    opsfs::write_json(&stop_path(ops), &r)
}

pub fn stop_requested(ops: &Path) -> bool {
    stop_path(ops).is_file()
}

/// Removes a stop request (the engine, once it stopped, and a new start, which must not stop at once).
pub fn clear_stop(ops: &Path) {
    let _ = std::fs::remove_file(stop_path(ops));
}

/// Lifts the usage limit `state.json` holds (E3), under the ops lock: `engine start`, an owner act, does so before
/// its engine starts, which would otherwise keep a limit an earlier engine hit until its reset, and the hold of
/// repeated hits forever. The hits are counted from zero again. A `limited` state word becomes
/// `stopped`, its reason cleared. Returns the reset it lifted; `None` when no reset held.
pub fn clear_limit(ops: &Path) -> Result<Option<DateTime<Utc>>, CasterError> {
    let _lock = opsfs::lock(ops)?;
    let Some(mut state) = read_state(ops) else {
        return Ok(None);
    };
    let until = state.limited_until.take();
    let held = until.is_some() || state.limit_stuck || state.limit_hits > 0;
    if !held && state.state != EngineWord::Limited {
        return Ok(None);
    }
    state.limit_hits = 0;
    state.limit_stuck = false;
    if state.state == EngineWord::Limited {
        state.state = EngineWord::Stopped;
        state.reason.clear();
    }
    opsfs::write_json(&state_path(ops), &state)?;
    Ok(until)
}

fn create_dir(d: &Path) -> Result<(), CasterError> {
    std::fs::create_dir_all(d)
        .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot create {}: {}", d.display(), e.kind())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_step_ids_sort_by_date_then_sequence() {
        let mut ids = [
            "20261120-0010-push",
            "20261120-0002-build-G1-S1",
            "20261119-0099-merge-G1-S2",
        ];
        ids.sort_by_key(|s| step_order(s));
        assert_eq!(
            ids,
            [
                "20261119-0099-merge-G1-S2",
                "20261120-0002-build-G1-S1",
                "20261120-0010-push"
            ]
        );
    }

    #[test]
    fn engine_start_token_is_single_use_and_checked() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let now = Utc::now();
        write_start_token(ops, &StartToken::new("a1".repeat(16), now)).unwrap();
        assert_eq!(
            consume_start_token(ops, "wrong", now).unwrap_err().code,
            ErrorCode::OwnerOnly
        );
        assert!(!start_token_path(ops).exists(), "a wrong nonce spends the token");
        write_start_token(ops, &StartToken::new("a1".repeat(16), now)).unwrap();
        consume_start_token(ops, &"a1".repeat(16), now).unwrap();
        assert!(consume_start_token(ops, &"a1".repeat(16), now).is_err(), "single use");
        write_start_token(ops, &StartToken::new("b2".repeat(16), now)).unwrap();
        let late = now + Duration::seconds(START_TOKEN_TTL_SECS + 1);
        assert!(consume_start_token(ops, &"b2".repeat(16), late).is_err(), "expired");
    }

    #[test]
    fn engine_job_token_is_single_use_and_bound_to_its_digest() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let now = Utc::now();
        let token = JobToken::new("f6".repeat(16), "ab".repeat(32), now);
        write_job_token(dir, &token).unwrap();
        assert_eq!(
            consume_job_token(dir, "wrong", now).unwrap_err().code,
            ErrorCode::PolicyDenied
        );
        assert!(!dir.join(JOB_TOKEN_FILE).exists(), "a wrong nonce spends the token");
        write_job_token(dir, &token).unwrap();
        let got = consume_job_token(dir, &"f6".repeat(16), now).unwrap();
        assert_eq!(got.digest, "ab".repeat(32), "the worker learns the job.json it may run");
        assert!(consume_job_token(dir, &"f6".repeat(16), now).is_err(), "single use");
        write_job_token(dir, &token).unwrap();
        let late = now + Duration::seconds(JOB_TOKEN_TTL_SECS + 1);
        assert!(consume_job_token(dir, &"f6".repeat(16), late).is_err(), "expired");
        assert_eq!(
            job_result_path(&job_dir(Path::new("/ops"), "s"), 3),
            Path::new("/ops/engine/jobs/s/results/3.json")
        );
    }

    #[test]
    fn engine_start_claim_refuses_a_second_start_while_a_token_is_fresh() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let env = EnvFacts::from_vars(Default::default(), false, false);
        let now = Utc::now();
        claim_start(ops, &env, &StartToken::new("c3".repeat(16), now), now).unwrap();
        let err = claim_start(ops, &env, &StartToken::new("d4".repeat(16), now), now).unwrap_err();
        assert_eq!(err.code, ErrorCode::RunActive);
        assert!(
            err.message.contains("an engine start is in progress"),
            "{}",
            err.message
        );
        let kept: StartToken = opsfs::read_json(&start_token_path(ops)).unwrap();
        assert_eq!(kept.nonce, "c3".repeat(16), "the first start's token stays");
        // Once the token expired, a new start replaces it.
        let late = now + Duration::seconds(START_TOKEN_TTL_SECS + 1);
        claim_start(ops, &env, &StartToken::new("e5".repeat(16), late), late).unwrap();
        drop_start_token(ops);
        assert!(!start_token_path(ops).exists());
    }
}
