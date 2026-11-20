//! What the engine writes under `@ops/engine/` (docs/design/engine.md §2, §3): its lock, `state.json`, the step
//! records, and its ledger lines. The readers are `caster_state::engine`.

use caster_contracts::engine::{ENGINE_FILES_VERSION, EngineLock, EngineState, StepKind, StepRecord};
use caster_contracts::ledger::{Event, Source};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::opsfs;
use caster_op::EnvFacts;
use caster_state::engine as files;
use chrono::{DateTime, Utc};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The engine's lock while it is held; dropping it removes the file when it is still this process's.
#[derive(Debug)]
pub struct EngineLockGuard {
    path: PathBuf,
    pid: u32,
}

impl Drop for EngineLockGuard {
    fn drop(&mut self) {
        let ours = opsfs::read_json::<EngineLock>(&self.path).is_some_and(|l| l.pid == self.pid);
        if ours {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn io_err(what: &str, p: &Path, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("cannot {what} {}: {}", p.display(), e.kind()))
}

/// Creates the lock file only when no file is there (`create_new`), with this process's lock.
fn create_lock(path: &Path, lock: &EngineLock) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut bytes = serde_json::to_vec_pretty(lock).map_err(std::io::Error::other)?;
    bytes.push(b'\n');
    f.write_all(&bytes)?;
    f.sync_all()
}

/// Takes `@ops/engine/engine.lock` under the ops lock, with the run lock's rule: the file is created only when
/// none exists; a lock whose process is alive on this machine (or that another machine took) refuses with
/// `RUN_ACTIVE`; a dead holder's lock, or an unreadable one, is taken over, with a note saying so.
pub fn take_lock(
    ops: &Path,
    env: &EnvFacts,
    now: DateTime<Utc>,
    version: &str,
) -> Result<(EngineLockGuard, Option<String>), CasterError> {
    let dir = files::dir(ops);
    std::fs::create_dir_all(&dir).map_err(|e| io_err("create", &dir, &e))?;
    let path = files::lock_path(ops);
    let this_host = files::host(env);
    let mut lock = EngineLock::default();
    lock.pid = std::process::id();
    lock.started_at = Some(now);
    lock.host = this_host.clone();
    lock.version = version.to_string();
    let _ops = opsfs::lock(ops)?;
    let mut note = None;
    match create_lock(&path, &lock) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            match files::read_lock(ops) {
                Some(held) if files::lock_live(&held, &this_host) => {
                    let at = if held.host.trim().is_empty() || held.host.trim().eq_ignore_ascii_case(&this_host) {
                        String::new()
                    } else {
                        format!(" on {}", held.host.trim())
                    };
                    return Err(CasterError::new(
                        ErrorCode::RunActive,
                        format!("the engine is already running (pid {}{at})", held.pid),
                    )
                    .with_run("caster engine status"));
                }
                Some(held) => {
                    note = Some(format!(
                        "took over the engine lock of pid {}, which is no longer running",
                        held.pid
                    ));
                }
                None => note = Some("replaced an unreadable engine lock".to_string()),
            }
            std::fs::remove_file(&path).map_err(|e| io_err("remove", &path, &e))?;
            create_lock(&path, &lock).map_err(|e| io_err("write", &path, &e))?;
        }
        Err(e) => return Err(io_err("write", &path, &e)),
    }
    Ok((EngineLockGuard { path, pid: lock.pid }, note))
}

/// Writes `state.json`.
pub fn write_state(ops: &Path, state: &EngineState) -> Result<(), CasterError> {
    let mut s = state.clone();
    s.v = ENGINE_FILES_VERSION;
    opsfs::write_json(&files::state_path(ops), &s)
}

/// Writes a step record.
pub fn write_step(ops: &Path, rec: &StepRecord) -> Result<(), CasterError> {
    let dir = files::steps_dir(ops);
    std::fs::create_dir_all(&dir).map_err(|e| io_err("create", &dir, &e))?;
    let mut r = rec.clone();
    r.v = ENGINE_FILES_VERSION;
    opsfs::write_json(&files::step_path(ops, &rec.step), &r)
}

/// A new step's ID: `<YYYYMMDD>-<seq>-<kind>[-<slice>]`, its sequence one more than the day's highest so far
/// (engine §3).
pub fn next_step_id(ops: &Path, now: DateTime<Utc>, kind: StepKind, slice: Option<&str>) -> String {
    let day = now.format("%Y%m%d").to_string();
    let seq = files::read_steps(ops)
        .iter()
        .map(|s| files::step_order(&s.step))
        .filter(|(date, _, _)| *date == day)
        .map(|(_, seq, _)| seq)
        .max()
        .unwrap_or(0)
        + 1;
    let mut id = format!("{day}-{seq:04}-{}", kind.as_str());
    if let Some(s) = slice.filter(|s| !s.is_empty()) {
        id.push('-');
        id.push_str(&safe(s));
    }
    id
}

/// A slice ID as a file-name part: anything but letters, digits, `-`, `_` and `.` becomes `_`.
fn safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Appends one of the engine's own ledger lines (`src: {engine: true}`).
pub fn record(ops: &Path, ev: Event) -> Result<(), CasterError> {
    caster_io::ledger::Ledger::open(ops)?.append(ev, Source::engine())
}
