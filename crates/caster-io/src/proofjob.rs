//! Whether a proof job runs now, and about how long it has left (docs/design/specialists.md §7.9): one reading for
//! the UserPromptSubmit hook, the app and the owner ops, which refuse an approval act from a prompt or the app while
//! a proof job runs, since lane-built code can synthesize input into the owner's windows then.
//!
//! A job runs when its worker or the item it runs is alive: the pid of the step record's job (`StepJob`) or of the
//! job's `running.json`, each checked with the start time recorded beside it ([`crate::proc::process_matches`]), so
//! a stale record or a stale `state.json` never holds the owner up, and a worker a stopped engine left running still
//! counts; so does, for [`START_GRACE_SECS`] after its start, a running record whose job has no worker pid yet (the
//! engine records the job, starts its worker, then records the pid). The candidates are the proof step records with a job, and the steps `state.json` lists as running whose
//! own record does not read, when their `job.json` is a proof job's. Lane code runs with the owner's rights and can
//! write every one of these files (§7.9): the reading raises the bar, it does not close it.
//!
//! The wait ([`RunningProof::eta_min`]) adds, for each item with no result yet, its duration in the newest earlier
//! proof job that ran an item of the same name to exit 0, or else its timeout, each at most its timeout; the item
//! under way counts only what is left of it since the job's last result (or the step's start).
//!
//! It lives here, under the tier-3 crates, because `caster-hooks` and `caster-state` may not depend on each other.

use crate::opsfs::{ENGINE_DIR, read_steps, step_order};
use crate::proc::{pid_alive, process_matches};
use caster_contracts::engine::{EngineState, StepJob, StepKind, StepRecord, StepState};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The engine's state file in its directory.
pub const STATE_FILE: &str = "state.json";
/// The job directories (engine §3.4): `jobs/<step>/`, one per job step.
pub const JOBS_DIR: &str = "jobs";
/// A job's items, as the engine wrote them.
pub const JOB_FILE: &str = "job.json";
/// A job's results: `results/<n>.json`, one per finished item, `n` counting from 1.
pub const JOB_RESULTS_DIR: &str = "results";
/// The item a job's worker runs now: `{n, pid, pid_started}`.
pub const JOB_RUNNING_FILE: &str = "running.json";

/// The largest job file this reading opens; a larger one does not read (the engine's own cap on `job.json`).
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// The items of one job this reading looks at (the engine's cap).
const MAX_ITEMS: usize = 256;
/// The earlier proof jobs the wait looks back at for an item's last duration.
const EARLIER_JOBS: usize = 10;
/// How long a running proof record whose job has no worker pid yet counts as running: the engine's job token lives
/// as long, and the engine records the worker's pid right after it starts it.
pub const START_GRACE_SECS: i64 = 120;
/// The timeout of every proof job item, in seconds: the worker kills an item's tree at it (specialists §7.3).
pub const ITEM_TIMEOUT_SECS: u64 = 30 * 60;

/// A proof job that runs now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunningProof {
    /// Its step ID, also its job directory's name.
    pub step: String,
    /// The slice it measures, when its record reads.
    pub slice: Option<String>,
    /// About how many minutes it has left, at least 1; `None` when its `job.json` does not read.
    pub eta_min: Option<u32>,
}

/// The subset of `job.json` this reading needs.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct JobFile {
    items: Vec<JobFileItem>,
    /// A proof job's own part: present only in a proof job's file.
    proof: Option<serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct JobFileItem {
    name: String,
    timeout_secs: u64,
}

/// The subset of `results/<n>.json`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ResultFile {
    n: u32,
    name: String,
    code: Option<i32>,
    timed_out: bool,
    error: Option<String>,
    started_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
}

/// `running.json`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RunningFile {
    pid: Option<u32>,
    pid_started: Option<u64>,
}

/// `@ops/engine/jobs/`.
pub fn jobs_dir(ops: &Path) -> PathBuf {
    ops.join(ENGINE_DIR).join(JOBS_DIR)
}

/// `@ops/engine/state.json`.
fn state_path(ops: &Path) -> PathBuf {
    ops.join(ENGINE_DIR).join(STATE_FILE)
}

/// A JSON file of at most [`MAX_FILE_BYTES`], read through a cap whatever its size says; `None` when it is missing,
/// larger or does not parse.
fn read_capped<T: DeserializeOwned>(p: &Path) -> Option<T> {
    let mut bytes = Vec::new();
    std::fs::File::open(p)
        .ok()?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if u64::try_from(bytes.len()).ok()? > MAX_FILE_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// Whether a step ID has the engine's shape (`caster-engine`'s job step check): ASCII letters, digits, `-`, `_` and
/// `.`, ending in a letter or digit, so `jobs/<step>` is one directory inside the jobs directory on every platform.
fn plain(step: &str) -> bool {
    step.len() <= 200
        && step.ends_with(|c: char| c.is_ascii_alphanumeric())
        && step
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The job directory of a step, when its ID is one plain path part.
fn job_dir(ops: &Path, step: &str) -> Option<PathBuf> {
    plain(step).then(|| jobs_dir(ops).join(step))
}

/// Whether a record's worker is alive: its pid runs and started when it was recorded. A worker whose start time the
/// engine could not read counts while its record still runs and its pid is alive, and a running record with no
/// worker pid yet counts for [`START_GRACE_SECS`] after its start, both erring toward the wait.
fn worker_alive(rec: &StepRecord, job: &StepJob, now: DateTime<Utc>) -> bool {
    let running = rec.state == StepState::Running;
    match (job.pid, job.pid_started) {
        (Some(pid), Some(started)) => process_matches(pid, started),
        (Some(pid), None) => running && pid_alive(pid),
        (None, _) => {
            running
                && rec
                    .started_at
                    .is_some_and(|at| at <= now && (now - at).num_seconds() < START_GRACE_SECS)
        }
    }
}

/// Whether the item a job's `running.json` names is alive, by its pid and start time.
fn item_alive(dir: &Path) -> bool {
    read_capped::<RunningFile>(&dir.join(JOB_RUNNING_FILE))
        .and_then(|r| r.pid.zip(r.pid_started))
        .is_some_and(|(pid, started)| process_matches(pid, started))
}

/// The proof job that runs now, or `None`; of two, the one with the longer wait.
pub fn running_proof(ops: &Path, now: DateTime<Utc>) -> Option<RunningProof> {
    let steps = read_steps(ops);
    let mut candidates: Vec<(String, Option<&StepRecord>)> = steps
        .iter()
        .filter(|s| s.kind == StepKind::Proof && s.job.is_some())
        .map(|s| (s.step.clone(), Some(s)))
        .collect();
    if let Some(state) = read_capped::<EngineState>(&state_path(ops)) {
        for id in state.running {
            if !steps.iter().any(|s| s.step == id) {
                candidates.push((id, None));
            }
        }
    }
    let mut best: Option<RunningProof> = None;
    for (step, rec) in candidates {
        let dir = job_dir(ops, &step);
        let spec: Option<JobFile> = dir.as_deref().and_then(|d| read_capped(&d.join(JOB_FILE)));
        // A running step with no record that reads counts only when its job is a proof job's.
        if rec.is_none() && !spec.as_ref().is_some_and(|j| j.proof.is_some()) {
            continue;
        }
        let worker = rec.is_some_and(|r| r.job.as_ref().is_some_and(|j| worker_alive(r, j, now)));
        if !worker && !dir.as_deref().is_some_and(item_alive) {
            continue;
        }
        let eta_min = match (spec.as_ref(), dir.as_deref()) {
            (Some(spec), Some(dir)) => Some(minutes(left_secs(ops, &steps, &step, rec, dir, spec, now))),
            _ => None,
        };
        let r = RunningProof {
            step,
            slice: rec.and_then(|r| r.slice.clone()),
            eta_min,
        };
        if best.as_ref().is_none_or(|b| r.eta_min > b.eta_min) {
            best = Some(r);
        }
    }
    best
}

/// How many proof jobs the engine's `state.json` lists as queued for the machine at or before `at` (specialists §8):
/// at most those a `machine` act recorded at `at` lets run, each only while still due at the pair it was queued at
/// (an entry an earlier act let go counts too). A file that does not read lists none.
pub fn machine_queued(ops: &Path, at: DateTime<Utc>) -> usize {
    read_capped::<EngineState>(&state_path(ops)).map_or(0, |s| {
        s.machine
            .iter()
            .filter(|w| w.since.is_some_and(|since| since <= at))
            .count()
    })
}

/// About how many seconds a proof job not started yet takes (specialists §8, the machine card): for each of
/// `runs` (job item names, `<item>[@<key>=<value>]...`), its duration in the newest of the last proof jobs that ran
/// an item of that name to exit 0, else [`ITEM_TIMEOUT_SECS`], each at most that.
pub fn expected_secs(ops: &Path, steps: &[StepRecord], runs: &[String]) -> u64 {
    let names: BTreeSet<&str> = runs.iter().map(String::as_str).collect();
    let last = last_durations(ops, steps, None, &names);
    runs.iter()
        .map(|r| {
            last.get(r.as_str())
                .copied()
                .unwrap_or(ITEM_TIMEOUT_SECS)
                .min(ITEM_TIMEOUT_SECS)
        })
        .fold(0u64, u64::saturating_add)
}

/// Seconds as whole minutes, rounded up, at least 1.
fn minutes(secs: u64) -> u32 {
    u32::try_from(secs.div_ceil(60)).unwrap_or(u32::MAX).max(1)
}

/// The seconds an item ran to exit 0 within its timeout, from its result's times; `None` for a run that failed,
/// which may have ended early.
fn ran_secs(r: &ResultFile) -> Option<u64> {
    if r.code != Some(0) || r.timed_out || r.error.is_some() {
        return None;
    }
    let (start, end) = (r.started_at?, r.ended_at?);
    u64::try_from((end - start).num_seconds()).ok()
}

/// The results of a job directory, by item number: `1..=items`, each whose file reads and names its number.
fn results(dir: &Path, items: usize) -> BTreeMap<u32, ResultFile> {
    (1..=items.min(MAX_ITEMS))
        .filter_map(|n| {
            let n = u32::try_from(n).ok()?;
            let r: ResultFile = read_capped(&dir.join(JOB_RESULTS_DIR).join(format!("{n}.json")))?;
            (r.n == n).then_some((n, r))
        })
        .collect()
}

/// About how many seconds a running job has left ([`RunningProof::eta_min`]).
fn left_secs(
    ops: &Path,
    steps: &[StepRecord],
    step: &str,
    rec: Option<&StepRecord>,
    dir: &Path,
    spec: &JobFile,
    now: DateTime<Utc>,
) -> u64 {
    let done = results(dir, spec.items.len());
    let left: Vec<&JobFileItem> = spec
        .items
        .iter()
        .take(MAX_ITEMS)
        .enumerate()
        .filter(|(i, _)| u32::try_from(i + 1).is_ok_and(|n| !done.contains_key(&n)))
        .map(|(_, item)| item)
        .collect();
    let names: BTreeSet<&str> = left.iter().map(|i| i.name.as_str()).collect();
    let last = last_durations(ops, steps, Some(step), &names);
    let since = done
        .values()
        .filter_map(|r| r.ended_at)
        .max()
        .or_else(|| rec.and_then(|r| r.started_at))
        .unwrap_or(now);
    let elapsed = u64::try_from((now - since).num_seconds()).unwrap_or(0);
    left.iter()
        .enumerate()
        .map(|(k, item)| {
            let timeout = item.timeout_secs.max(1);
            let expect = last.get(item.name.as_str()).copied().unwrap_or(timeout).min(timeout);
            if k == 0 { expect.saturating_sub(elapsed) } else { expect }
        })
        .fold(0u64, u64::saturating_add)
}

/// The last duration of each named item: its run to exit 0 ([`ran_secs`]) in the newest of the last
/// [`EARLIER_JOBS`] proof jobs before `step` (any, for `None`) that ran an item of that name.
fn last_durations<'a>(
    ops: &Path,
    steps: &[StepRecord],
    step: Option<&str>,
    names: &BTreeSet<&'a str>,
) -> BTreeMap<&'a str, u64> {
    let mut found: BTreeMap<&str, u64> = BTreeMap::new();
    let before = step.map(step_order);
    let earlier = steps
        .iter()
        .rev()
        .filter(|s| s.kind == StepKind::Proof && before.as_ref().is_none_or(|b| step_order(&s.step) < *b))
        .filter_map(|s| Some((job_dir(ops, &s.step)?, s.job.as_ref()?.items)))
        .take(EARLIER_JOBS);
    for (dir, items) in earlier {
        if found.len() == names.len() {
            break;
        }
        for r in results(&dir, usize::try_from(items).unwrap_or(MAX_ITEMS)).values() {
            if let (Some(name), Some(secs)) = (names.get(r.name.as_str()), ran_secs(r)) {
                found.entry(*name).or_insert(secs);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opsfs::{steps_dir, write_json};
    use chrono::TimeZone;
    use serde_json::json;

    fn t(min: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 1, 14, 0, 0).single().unwrap() + chrono::Duration::minutes(min)
    }

    /// A proof step record of `step`, started 10 minutes before `t(0)`, its job's worker `pid` started at `started`.
    fn record(ops: &Path, step: &str, state: StepState, pid: Option<u32>, started: Option<u64>, items: u32) {
        let mut job = StepJob::default();
        job.pid = pid;
        job.pid_started = started;
        job.items = items;
        let mut r = StepRecord::default();
        r.step = step.into();
        r.kind = StepKind::Proof;
        r.slice = Some("G1-S1".into());
        r.state = state;
        r.started_at = Some(t(-10));
        r.job = Some(job);
        write_json(&steps_dir(ops).join(format!("{step}.json")), &r).unwrap();
    }

    fn job(ops: &Path, step: &str, items: &[(&str, u64)]) {
        let items: Vec<_> = items
            .iter()
            .map(|(name, timeout)| json!({"name": name, "program": "", "cwd": "", "timeout_secs": timeout}))
            .collect();
        let v = json!({"v": 1, "step": step, "items": items, "keep_going": true, "proof": {"slice": "G1-S1"}});
        write_json(&jobs_dir(ops).join(step).join(JOB_FILE), &v).unwrap();
    }

    /// Item `n`'s result, ended with `code`, from `t(from)` to `t(to)`.
    fn result(ops: &Path, step: &str, n: u32, name: &str, code: i32, (from, to): (i64, i64)) {
        let v =
            json!({"n": n, "name": name, "code": code, "timed_out": false, "started_at": t(from), "ended_at": t(to)});
        write_json(
            &jobs_dir(ops).join(step).join(JOB_RESULTS_DIR).join(format!("{n}.json")),
            &v,
        )
        .unwrap();
    }

    fn me() -> (u32, u64) {
        let me = std::process::id();
        (me, crate::proc::process_started(me).expect("this process runs"))
    }

    #[test]
    fn proofjob_counts_a_live_worker_and_words_its_wait() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        assert_eq!(running_proof(ops, t(0)), None, "no engine dir");
        // An earlier job ran the item to exit 0 in 5 minutes; a later one failed it in 1, which says nothing of its
        // length; a job queued after the running one ran it in 1, and is not earlier.
        record(ops, "20261101-1-proof-G1-S1", StepState::Done, None, None, 2);
        result(ops, "20261101-1-proof-G1-S1", 2, "alpha.shot", 0, (-60, -55));
        record(ops, "20261101-2-proof-G1-S1", StepState::Failed, None, None, 2);
        result(ops, "20261101-2-proof-G1-S1", 2, "alpha.shot", 3, (-40, -39));
        record(ops, "20261101-4-proof-G1-S1", StepState::Queued, None, None, 2);
        result(ops, "20261101-4-proof-G1-S1", 2, "alpha.shot", 0, (-30, -29));
        // This process is the running job's worker; its fingerprint ended a minute ago.
        let (me, started) = me();
        let step = "20261101-3-proof-G1-S1";
        record(ops, step, StepState::Running, Some(me), Some(started), 3);
        job(
            ops,
            step,
            &[("fingerprint", 1800), ("alpha.shot", 1800), ("alpha.never", 600)],
        );
        result(ops, step, 1, "fingerprint", 0, (-3, -1));
        let r = running_proof(ops, t(0)).expect("a live worker");
        assert_eq!(r.step, step);
        assert_eq!(r.slice.as_deref(), Some("G1-S1"));
        // alpha.shot: 5 min less the minute under way; alpha.never: its 10-minute timeout.
        assert_eq!(r.eta_min, Some(14));
        // Past its last duration, the item under way adds nothing.
        assert_eq!(running_proof(ops, t(30)).unwrap().eta_min, Some(10));
        // Every item has a result while the worker still runs: at least a minute shows.
        result(ops, step, 2, "alpha.shot", 0, (-1, 0));
        result(ops, step, 3, "alpha.never", 0, (0, 1));
        assert_eq!(running_proof(ops, t(2)).unwrap().eta_min, Some(1));
        // A job whose job.json does not read still runs, with no wait to say.
        std::fs::remove_file(jobs_dir(ops).join(step).join(JOB_FILE)).unwrap();
        assert_eq!(running_proof(ops, t(2)).unwrap().eta_min, None);
    }

    #[test]
    fn proofjob_ignores_stale_records_and_reads_state_json() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let (me, started) = me();
        // A record that says running, with a pid that started at another time (reused), is no running job.
        record(
            ops,
            "20261101-1-proof-G1-S1",
            StepState::Running,
            Some(me),
            Some(started + 3600),
            1,
        );
        job(ops, "20261101-1-proof-G1-S1", &[("alpha.shot", 1800)]);
        assert_eq!(running_proof(ops, t(0)), None);
        // Nor one with no worker pid ten minutes after its start, nor a done one whose pid has no start time.
        record(ops, "20261101-2-proof-G1-S1", StepState::Running, None, None, 1);
        record(ops, "20261101-3-proof-G1-S1", StepState::Done, Some(me), None, 1);
        assert_eq!(running_proof(ops, t(0)), None);
        // A running one whose pid has no start time counts while the pid runs, erring toward the wait.
        record(ops, "20261101-3-proof-G1-S1", StepState::Running, Some(me), None, 1);
        assert_eq!(running_proof(ops, t(0)).unwrap().step, "20261101-3-proof-G1-S1");
        record(ops, "20261101-3-proof-G1-S1", StepState::Done, Some(me), None, 1);
        // A running one with no worker pid yet counts within the grace after its start: the engine records the pid
        // right after it starts the worker.
        assert_eq!(running_proof(ops, t(-9)).unwrap().step, "20261101-2-proof-G1-S1");
        assert_eq!(running_proof(ops, t(-8)), None, "past the grace");
        // The item a running.json names counts on its own, when its pid started then.
        let item = json!({"n": 1, "pid": me, "pid_started": started});
        write_json(
            &jobs_dir(ops).join("20261101-1-proof-G1-S1").join(JOB_RUNNING_FILE),
            &item,
        )
        .unwrap();
        assert_eq!(running_proof(ops, t(0)).unwrap().step, "20261101-1-proof-G1-S1");

        // A step state.json lists as running whose record does not read counts by its job: a proof job's only, and
        // only under a step ID of the engine's shape.
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let mut state = EngineState::default();
        state.running = vec![
            "20261101-3-proof-G1-S2".into(),
            "20261101-4-worktree-G1-S3".into(),
            "../20261101-5-proof-G1-S4".into(),
            "20261101-6-proof-G1-S5.".into(),
        ];
        write_json(&state_path(ops), &state).unwrap();
        std::fs::create_dir_all(steps_dir(ops)).unwrap();
        std::fs::write(steps_dir(ops).join("20261101-3-proof-G1-S2.json"), "{ not json").unwrap();
        for step in ["20261101-3-proof-G1-S2", "20261101-4-worktree-G1-S3"] {
            write_json(&jobs_dir(ops).join(step).join(JOB_RUNNING_FILE), &item).unwrap();
        }
        for step in ["20261101-5-proof-G1-S4", "jobs/20261101-6-proof-G1-S5"] {
            let dir = ops.join("engine").join(step);
            job(ops, "unused", &[("alpha.shot", 120)]);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::copy(jobs_dir(ops).join("unused").join(JOB_FILE), dir.join(JOB_FILE)).unwrap();
            write_json(&dir.join(JOB_RUNNING_FILE), &item).unwrap();
        }
        assert_eq!(
            running_proof(ops, t(0)),
            None,
            "no job.json: not known to be a proof job"
        );
        let setup = json!({"v": 1, "step": "20261101-4-worktree-G1-S3", "items": []});
        write_json(&jobs_dir(ops).join("20261101-4-worktree-G1-S3").join(JOB_FILE), &setup).unwrap();
        assert_eq!(running_proof(ops, t(0)), None, "a setup job is no proof job");
        job(ops, "20261101-3-proof-G1-S2", &[("alpha.shot", 120)]);
        let r = running_proof(ops, t(0)).expect("the job state.json names");
        assert_eq!(
            (r.step.as_str(), r.slice.as_deref(), r.eta_min),
            ("20261101-3-proof-G1-S2", None, Some(2))
        );
        assert!(!plain("") && !plain("..") && !plain("a/b") && !plain("a\\b") && !plain("a.") && !plain("a b"));
    }
}
