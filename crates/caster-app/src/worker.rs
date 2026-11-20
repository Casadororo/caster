//! The worker (docs/design/app.md §3.2, §3.8): one thread, one job queue, run serially, the focused project's jobs
//! first. Collector rounds spawn git; running them one at a time bounds CPU and memory.
//!
//! Rounds come from `project_refresh` (forced), `focus_project`, the slow refresh (every 60 s for the focused
//! project, every 5 min for the others) and, from D1b on, file changes. The quota tick runs the registry op `quota`
//! once per `[quota] refresh_secs` (at least a minute) on the focused project's context. After a round whose
//! snapshot changed, and after every forced round (F5 shows that it ran), the worker emits `projects:changed` and,
//! for the focused project, `status:changed`.
//!
//! A job that panics (a malformed file, an unexpected git output) is caught: the worker logs it, tells the window with
//! an `app:notice` and goes on with the next job, so one bad round never stops the refresh of every project.

use crate::ipc::types::{FeedAppended, Notice, NoticeLevel, OwnerCheck, StatusChanged};
use crate::state::AppCore;
use caster_contracts::state::StatusSnapshot;
use caster_contracts::{CasterError, ErrorCode};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// The slow refresh of the focused project.
pub const FOCUSED_EVERY: Duration = Duration::from_secs(60);
/// The slow refresh of the other projects.
pub const OTHERS_EVERY: Duration = Duration::from_secs(300);
/// The shortest quota period.
pub const QUOTA_MIN: Duration = Duration::from_secs(60);
/// How often the worker wakes to check its timers when no job comes.
const TICK: Duration = Duration::from_secs(1);
/// How often the worker follows the orchestrator starts in flight (§10.7: the session cache every 5 s).
const START_EVERY: Duration = Duration::from_secs(5);

/// A job for the worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// A round for one project; `force` computes again even when the git stamp has not moved.
    Round { project: String, force: bool },
    /// Read the quotas now.
    Quota,
}

/// What the worker tells the window. The Tauri implementation emits to the main window only; tests record.
pub trait Emit: Send + Sync {
    fn projects_changed(&self, core: &AppCore);
    fn status_changed(&self, ev: &StatusChanged);
    fn notice(&self, n: &Notice);
    /// The focused orchestrator's transcript grew or was replaced (`feed:appended`, §3.5).
    fn feed_appended(&self, _ev: &FeedAppended) {}
    /// The owner check changed (`owner:changed`, §3.5).
    fn owner_changed(&self, _check: &OwnerCheck) {}
    /// What the window shows changed: the launcher, a setup flow or a project (`mode:changed`, §11.6).
    fn mode_changed(&self, _mode: &crate::ipc::types::AppMode) {}
}

/// An emitter that drops everything (the headless modes).
pub struct NoEmit;

impl Emit for NoEmit {
    fn projects_changed(&self, _: &AppCore) {}
    fn status_changed(&self, _: &StatusChanged) {}
    fn notice(&self, _: &Notice) {}
}

/// The pending jobs: at most one round per project (a forced one wins), and one quota read.
#[derive(Debug, Default)]
pub struct Queue {
    rounds: BTreeMap<String, (bool, Instant)>,
    quota: bool,
}

impl Queue {
    pub fn push(&mut self, job: Job) {
        match job {
            Job::Round { project, force } => {
                let e = self.rounds.entry(project).or_insert((false, Instant::now()));
                e.0 |= force;
            }
            Job::Quota => self.quota = true,
        }
    }

    /// The next job: the focused project's round first, then the oldest round, then the quota read.
    pub fn pop(&mut self, focused: Option<&str>) -> Option<Job> {
        let pick = focused
            .filter(|f| self.rounds.contains_key(*f))
            .map(str::to_string)
            .or_else(|| {
                self.rounds
                    .iter()
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(k, _)| k.clone())
            });
        if let Some(project) = pick {
            let (force, _) = self.rounds.remove(&project)?;
            return Some(Job::Round { project, force });
        }
        std::mem::take(&mut self.quota).then_some(Job::Quota)
    }

    pub fn is_empty(&self) -> bool {
        self.rounds.is_empty() && !self.quota
    }
}

/// Starts the worker thread; jobs go to the returned sender. Every slot gets a first round at once.
pub fn start(core: Arc<AppCore>, emit: Arc<dyn Emit>) -> Sender<Job> {
    let (tx, rx) = channel::<Job>();
    for s in core.slots() {
        let _ = tx.send(Job::Round {
            project: s.id.clone(),
            force: false,
        });
    }
    let for_thread = core.clone();
    let started = std::thread::Builder::new()
        .name("caster-app-worker".into())
        .spawn(move || run(&for_thread, emit.as_ref(), &rx));
    if let Err(e) = started {
        core.log_error(
            "worker",
            &CasterError::new(
                ErrorCode::Internal,
                format!("cannot start the worker thread: {}", e.kind()),
            ),
        );
    }
    tx
}

fn run(core: &AppCore, emit: &dyn Emit, rx: &Receiver<Job>) {
    let mut queue = Queue::default();
    let quota_every = core.quota_period();
    let mut last_quota: Option<Instant> = None;
    let mut last_start = Instant::now();
    loop {
        // Gather what arrived; wait for the next tick only when nothing is pending.
        let wait = if queue.is_empty() { TICK } else { Duration::ZERO };
        match rx.recv_timeout(wait) {
            Ok(job) => {
                queue.push(job);
                while let Ok(job) = rx.try_recv() {
                    queue.push(job);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let focused = core.focused();
        for s in core.slots() {
            let every = if Some(&s.id) == focused.as_ref() {
                FOCUSED_EVERY
            } else {
                OTHERS_EVERY
            };
            if s.factory().is_some() && s.last_round().is_some_and(|t| t.elapsed() >= every) {
                queue.push(Job::Round {
                    project: s.id.clone(),
                    force: false,
                });
            }
        }
        if last_start.elapsed() >= START_EVERY {
            last_start = Instant::now();
            let _ = catch_unwind(AssertUnwindSafe(|| crate::console::follow(core)));
            // The executor logins the app follows (§10.8), each on its own 10 s poll.
            let _ = catch_unwind(AssertUnwindSafe(|| crate::executors::follow(core)));
        }
        if let Some(every) = quota_every
            && last_quota.is_none_or(|t| t.elapsed() >= every)
        {
            queue.push(Job::Quota);
        }
        let Some(job) = queue.pop(focused.as_deref()) else {
            continue;
        };
        if job == Job::Quota {
            last_quota = Some(Instant::now());
        }
        run_job(core, emit, job);
    }
}

/// Runs one job; a panic in it is logged and shown as an `app:notice`, and the worker goes on.
pub fn run_job(core: &AppCore, emit: &dyn Emit, job: Job) {
    let what = match &job {
        Job::Round { project, .. } => format!("the round of {project}"),
        Job::Quota => "the quota read".to_string(),
    };
    let ran = catch_unwind(AssertUnwindSafe(|| match job {
        Job::Round { project, force } => round(core, emit, &project, force),
        Job::Quota => {
            if let Err(e) = core.read_quota() {
                core.log_error("quota", &e);
            }
        }
    }));
    if ran.is_err() {
        let message = format!("{what} failed unexpectedly; the app goes on");
        core.log_error("worker", &CasterError::new(ErrorCode::Internal, message.clone()));
        let _ = catch_unwind(AssertUnwindSafe(|| {
            emit.notice(&Notice::new(NoticeLevel::Warn, message));
        }));
    }
}

/// Runs one round and emits what changed.
pub fn round(core: &AppCore, emit: &dyn Emit, project: &str, force: bool) {
    let Some(slot) = core.slot(project) else {
        return;
    };
    let Some(r) = slot.round(force) else {
        return;
    };
    // Moved read marks (a decision or a queue note) are announced like a forced round: the snapshot is the same,
    // and its first error was already shown.
    publish(core, emit, project, &r.snap, r.changed, force || r.marks_moved);
}

/// Tells the window about a round: its first error as a notice when the snapshot changed, then `projects:changed`
/// and, for the focused project, `status:changed` with the slot's read marks, when the snapshot changed or the round
/// was forced.
pub fn publish(core: &AppCore, emit: &dyn Emit, project: &str, snap: &StatusSnapshot, changed: bool, force: bool) {
    if let Some(first) = snap.errors.first()
        && changed
    {
        emit.notice(&Notice::new(NoticeLevel::Warn, format!("{project}: {first}")));
    }
    if !(changed || force) {
        return;
    }
    emit.projects_changed(core);
    if core.focused().as_deref() == Some(project) {
        emit.status_changed(&StatusChanged {
            project: project.to_string(),
            status: snap.clone(),
            marks: core.slot(project).map(|s| s.marks()).unwrap_or_default(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_runs_the_focused_project_first_and_merges_rounds() {
        let mut q = Queue::default();
        q.push(Job::Quota);
        q.push(Job::Round {
            project: "a".into(),
            force: false,
        });
        q.push(Job::Round {
            project: "b".into(),
            force: false,
        });
        q.push(Job::Round {
            project: "b".into(),
            force: true,
        });
        assert_eq!(
            q.pop(Some("b")),
            Some(Job::Round {
                project: "b".into(),
                force: true
            })
        );
        assert_eq!(
            q.pop(Some("b")),
            Some(Job::Round {
                project: "a".into(),
                force: false
            })
        );
        assert_eq!(q.pop(None), Some(Job::Quota));
        assert!(q.is_empty() && q.pop(None).is_none());
    }
}
