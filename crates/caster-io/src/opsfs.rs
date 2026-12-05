//! The ops dir: the exclusive lock on `<ops>/.lock` (2 s, then `LOCK_TIMEOUT`), JSON state files written
//! atomically, and the engine's step records (`@ops/engine/steps/<step>.json`), which the engine writes and `next`,
//! the status card and the merge read.

use crate::err;
use crate::fsx::atomic_write;
use caster_contracts::engine::StepRecord;
use caster_contracts::{CasterError, ErrorCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// How long [`lock`] waits for another holder (architecture §5).
pub const LOCK_WAIT: Duration = Duration::from_secs(2);

/// The held ops-dir lock; released on drop.
#[derive(Debug)]
pub struct OpsLock {
    file: Option<File>,
    dir: PathBuf,
}

impl OpsLock {
    /// The directory this lock guards.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for OpsLock {
    fn drop(&mut self) {
        if let Some(f) = self.file.take() {
            let _ = fs4::FileExt::unlock(&f);
        }
    }
}

/// Takes the exclusive advisory lock on `<ops_dir>/.lock` (LockFileEx on Windows, flock elsewhere), creating
/// the directory when needed. Waits up to 2 s for another holder, then fails with `LOCK_TIMEOUT`.
///
/// The lock is not reentrant: a caller that holds it and appends to the ledger uses
/// [`crate::ledger::Ledger::append_line_held`].
pub fn lock(ops_dir: &Path) -> Result<OpsLock, CasterError> {
    lock_within(ops_dir, LOCK_WAIT)
}

/// [`lock`] with another wait.
pub fn lock_within(ops_dir: &Path, wait: Duration) -> Result<OpsLock, CasterError> {
    std::fs::create_dir_all(ops_dir).map_err(|e| err::io("cannot create", ops_dir, &e))?;
    let path = ops_dir.join(".lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| err::io("cannot open", &path, &e))?;
    match fs4::FileExt::try_lock(&file) {
        Ok(()) => {
            return Ok(OpsLock {
                file: Some(file),
                dir: ops_dir.to_path_buf(),
            });
        }
        Err(fs4::TryLockError::WouldBlock) => {}
        Err(fs4::TryLockError::Error(e)) => return Err(err::io("cannot lock", &path, &e)),
    }
    // Contended: wait in the kernel's queue on a helper thread, so waiters are served in turn instead of polling.
    // When the wait runs out, the helper still gets the lock eventually; its send then fails and it drops the
    // file, which releases the lock at once.
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let r = fs4::FileExt::lock(&file).map(|()| file);
        let _ = tx.send(r);
    });
    match rx.recv_timeout(wait) {
        Ok(Ok(file)) => Ok(OpsLock {
            file: Some(file),
            dir: ops_dir.to_path_buf(),
        }),
        Ok(Err(e)) => Err(err::io("cannot lock", &path, &e)),
        Err(_) => Err(CasterError::new(
            ErrorCode::LockTimeout,
            format!("{} is locked by another caster process", ops_dir.display()),
        )),
    }
}

/// A JSON file's value; `None` when it is missing or does not parse.
pub fn read_json<T: DeserializeOwned>(p: &Path) -> Option<T> {
    let bytes = std::fs::read(p).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Writes a JSON state file atomically (pretty, with a final newline). It takes no lock: a caller that reads,
/// changes and writes a shared file holds [`lock`] around all three.
pub fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<(), CasterError> {
    let mut bytes = serde_json::to_vec_pretty(v)
        .map_err(|_| CasterError::new(ErrorCode::Internal, format!("cannot serialise {}", p.display())))?;
    bytes.push(b'\n');
    atomic_write(p, &bytes)
}

/// The engine's directory in the ops dir.
pub const ENGINE_DIR: &str = "engine";
/// The step records' directory in the engine's.
pub const STEPS_DIR: &str = "steps";

/// `@ops/engine/steps/`.
pub fn steps_dir(ops: &Path) -> PathBuf {
    ops.join(ENGINE_DIR).join(STEPS_DIR)
}

/// The order of step IDs: `<date>-<seq>-…` by date, then by the sequence number as a number.
pub fn step_order(step: &str) -> (String, u64, String) {
    let mut parts = step.splitn(3, '-');
    let date = parts.next().unwrap_or_default().to_string();
    let seq = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (date, seq, step.to_string())
}

/// Every readable step record, oldest first.
pub fn read_steps(ops: &Path) -> Vec<StepRecord> {
    let Ok(rd) = std::fs::read_dir(steps_dir(ops)) else {
        return Vec::new();
    };
    let mut steps: Vec<StepRecord> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| read_json::<StepRecord>(&e.path()))
        .filter(|s| !s.step.is_empty())
        .collect();
    steps.sort_by_key(|s| step_order(&s.step));
    steps
}

/// Every readable step record, oldest first ([`read_steps`]), but a steps directory that is there and cannot be listed
/// is an error, never "no step": what decides which proof receipts count (`crate::receipts::read`) must not read an
/// unlistable directory as none. A missing directory has no step.
pub fn read_steps_checked(ops: &Path) -> Result<Vec<StepRecord>, CasterError> {
    let dir = steps_dir(ops);
    match std::fs::read_dir(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot list {}: {}", dir.display(), e.kind()),
        )),
        _ => Ok(read_steps(ops)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn io_ops_lock_times_out_then_frees() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path().join("ops");
        let held = lock(&ops).unwrap();
        assert_eq!(held.dir(), ops.as_path());
        let started = Instant::now();
        let e = lock_within(&ops, Duration::from_millis(200)).unwrap_err();
        assert_eq!(e.code, ErrorCode::LockTimeout);
        assert!(e.retryable);
        assert!(started.elapsed() >= Duration::from_millis(150));
        drop(held);
        let again = lock_within(&ops, Duration::from_secs(5)).unwrap();
        drop(again);
    }

    #[test]
    fn io_ops_lock_waiter_gets_it_when_released() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path().to_path_buf();
        let held = lock(&ops).unwrap();
        let other = ops.clone();
        let waiter = std::thread::spawn(move || lock(&other).map(|_| ()));
        std::thread::sleep(Duration::from_millis(100));
        drop(held);
        waiter.join().unwrap().unwrap();
    }

    #[test]
    fn io_ops_json_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("state").join("sessions.json");
        assert_eq!(read_json::<serde_json::Value>(&p), None);
        write_json(&p, &serde_json::json!({"a": [1, 2]})).unwrap();
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "{\n  \"a\": [\n    1,\n    2\n  ]\n}\n"
        );
        assert_eq!(read_json::<serde_json::Value>(&p).unwrap()["a"][1], 2);
        std::fs::write(&p, "not json").unwrap();
        assert_eq!(read_json::<serde_json::Value>(&p), None);
    }
}
