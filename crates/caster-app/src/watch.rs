//! File watching and debounce (docs/design/app.md §3.8).
//!
//! Each project watches its ops dir (recursive), the git common dir (`HEAD`, `packed-refs`, `refs/`,
//! `worktrees/*/HEAD` and `caster/gate.log`), the main root's process folder (recursive) and the user config file.
//! A change marks the project dirty; a round runs after 300 ms of quiet for the focused project (2 s for the
//! others), and at the latest 2 s (10 s) after the first change. Rounds go through the worker, like every other.
//!
//! **No read loops.** caster's own reads and running executors write some files all the time, so these never count:
//! `snapshot.json` (the `status`, `card` and `next` ops store it on every call), the ops lock `.lock`, `hooks.log`,
//! everything under `txn/`, and under `runs/` everything but `runs/<executor>/<ID>.summary.json` and
//! `runs/<executor>/<ID>.lock` (an executor's growing `*.jsonl` stream among them). The atomic writer's temporary
//! files (`.<name>.<pid>-<seq>.tmp`) count as the file they replace. Access events never count.
//!
//! **Folders that come and go.** `.git/worktrees` (the first lane), `.git/caster` (the first gate run), the ops dir
//! (caster's first write) and the process folder may not exist when the app starts, and `git worktree prune` removes
//! `.git/worktrees` again. Every 2 s, and right after a creation event, the registrations are brought up to date:
//! a folder that appeared is registered and marks its project (it may already hold the change that created it), and
//! a folder that vanished is let go, so it is registered again when it comes back.
//!
//! **Rescans.** When the system's event buffer overflows, notify sends one event flagged `Rescan` instead of the
//! changes it lost: every project is marked.
//!
//! **Watcher failure** (too many handles, a path that vanished) moves the project to polling: a round every 5 s,
//! which the collector answers from its last snapshot while the state stamp has not moved. It is reported once as
//! an `app:notice`.

use crate::ipc::types::{Notice, NoticeLevel};
use crate::state::AppCore;
use crate::worker::{Emit, Job};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::ProjectHandle;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// The quiet time before a round of the focused project.
pub const FOCUSED_QUIET: Duration = Duration::from_millis(300);
/// The longest wait for a round of the focused project after its first change.
pub const FOCUSED_LATEST: Duration = Duration::from_secs(2);
/// The quiet time before a round of another project.
pub const OTHERS_QUIET: Duration = Duration::from_secs(2);
/// The longest wait for a round of another project after its first change.
pub const OTHERS_LATEST: Duration = Duration::from_secs(10);
/// The polling period of a project whose watch failed.
pub const POLL_EVERY: Duration = Duration::from_secs(5);
/// How often the watch thread registers the folders that appeared and lets go of those that vanished.
pub const RESYNC_EVERY: Duration = Duration::from_secs(2);
/// How often the watch thread checks the debounce timers.
const STEP: Duration = Duration::from_millis(100);

/// What one project watches: its ops dir, the git common dir and the process folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Targets {
    pub ops_dir: Option<PathBuf>,
    pub git_dir: Option<PathBuf>,
    pub process_dir: Option<PathBuf>,
    /// The main root: the process folder is registered only while it resolves inside it.
    pub root: Option<PathBuf>,
    /// The focused orchestrator's transcript; its parent is watched non-recursively and only this file counts.
    pub transcript: Option<PathBuf>,
}

impl Targets {
    /// The targets of a loaded project: `<ops.root>/<id>`, `<main root>/.git` and the folder of `paths.plan`
    /// (`docs/process/` by default) under the main root.
    pub fn of(p: &ProjectHandle) -> Self {
        let git = p.main_root.join(".git");
        let process = Path::new(p.config.paths.plan.trim())
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| p.main_root.join(d));
        Self {
            ops_dir: Some(p.ops_dir.clone()),
            git_dir: git.is_dir().then_some(git),
            process_dir: process,
            root: Some(p.main_root.clone()),
            transcript: None,
        }
    }

    /// The folders to register with the watcher, those that exist now: a missing one is registered by a later
    /// [`Watch`] resync, when it appears. The process folder is left out when it resolves (through `..`, a link
    /// or a junction) outside the main root.
    pub fn registrations(&self) -> Vec<(PathBuf, RecursiveMode)> {
        let mut v = Vec::new();
        if let Some(ops) = &self.ops_dir {
            v.push((ops.clone(), RecursiveMode::Recursive));
        }
        if let Some(git) = &self.git_dir {
            v.push((git.clone(), RecursiveMode::NonRecursive));
            v.push((git.join("refs"), RecursiveMode::Recursive));
            v.push((git.join("worktrees"), RecursiveMode::Recursive));
            v.push((git.join("caster"), RecursiveMode::NonRecursive));
        }
        if let Some(p) = &self.process_dir
            && self.root.as_deref().is_none_or(|root| resolves_inside(p, root))
        {
            v.push((p.clone(), RecursiveMode::Recursive));
        }
        if let Some(parent) = self.transcript.as_deref().and_then(Path::parent) {
            v.push((parent.to_path_buf(), RecursiveMode::NonRecursive));
        }
        v.retain(|(p, _)| p.is_dir());
        v
    }

    /// Whether a change at `path` concerns this project (§3.8, with the exclusions above).
    pub fn concerns(&self, path: &Path) -> bool {
        if let Some(rel) = self.ops_dir.as_deref().and_then(|d| rel_parts(d, path)) {
            return ops_change_counts(&rel);
        }
        if let Some(rel) = self.git_dir.as_deref().and_then(|d| rel_parts(d, path)) {
            return git_change_counts(&rel);
        }
        self.process_dir
            .as_deref()
            .is_some_and(|d| rel_parts(d, path).is_some())
    }
}

/// Whether `path` and `root` both exist and `path`, with every link resolved, lies under `root`.
fn resolves_inside(path: &Path, root: &Path) -> bool {
    match (std::fs::canonicalize(path), std::fs::canonicalize(root)) {
        (Ok(p), Ok(r)) => p.starts_with(r),
        _ => false,
    }
}

/// The components of `path` under `dir`, `None` when it is not under it (`dir` itself gives an empty list).
fn rel_parts(dir: &Path, path: &Path) -> Option<Vec<String>> {
    let rel = path.strip_prefix(dir).ok()?;
    Some(
        rel.components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect(),
    )
}

/// The file an atomic write's temporary file replaces: `.snapshot.json.123-4.tmp` is `snapshot.json`.
pub fn replaced_name(file: &str) -> &str {
    file.strip_prefix('.')
        .and_then(|f| f.strip_suffix(".tmp"))
        .and_then(|f| f.rsplit_once('.'))
        .map_or(file, |(name, _)| name)
}

/// Whether a change in the ops dir, at these components under it, starts a round.
pub fn ops_change_counts(rel: &[String]) -> bool {
    let Some(last) = rel.last() else {
        return false;
    };
    let name = replaced_name(last);
    match rel.first().map(String::as_str) {
        Some("txn") => false,
        // Only a run's summary and lock: their creation and removal mark the run's start and end.
        Some("runs") => rel.len() == 3 && (name.ends_with(".summary.json") || name.ends_with(".lock")),
        _ if rel.len() == 1 && matches!(name, "snapshot.json" | ".lock" | "hooks.log") => false,
        _ => name != "hooks.log",
    }
}

/// Whether a change in the git common dir, at these components under it, starts a round.
pub fn git_change_counts(rel: &[String]) -> bool {
    let parts: Vec<&str> = rel.iter().map(String::as_str).collect();
    match parts.as_slice() {
        ["HEAD" | "packed-refs"] => true,
        ["refs", ..] => parts.len() > 1,
        ["worktrees", _, "HEAD"] => true,
        ["caster", "gate.log"] => true,
        _ => false,
    }
}

/// A project's pending change: when the first and the last change arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dirty {
    pub first: Instant,
    pub last: Instant,
}

impl Dirty {
    /// A change at `now`, after the pending one if any.
    pub fn touch(prev: Option<Dirty>, now: Instant) -> Self {
        Self {
            first: prev.map_or(now, |d| d.first),
            last: now,
        }
    }

    /// Whether the round is due: quiet long enough, or waiting too long since the first change.
    pub fn due(&self, now: Instant, focused: bool) -> bool {
        let (quiet, latest) = if focused {
            (FOCUSED_QUIET, FOCUSED_LATEST)
        } else {
            (OTHERS_QUIET, OTHERS_LATEST)
        };
        now.saturating_duration_since(self.last) >= quiet || now.saturating_duration_since(self.first) >= latest
    }
}

/// The watcher of every project: notify's watcher (absent when it could not start) and its events.
pub struct Watch {
    watcher: Option<RecommendedWatcher>,
    rx: Receiver<notify::Result<Event>>,
    /// The projects whose watch failed: polled every [`POLL_EVERY`].
    polled: BTreeSet<String>,
    /// Messages for the window, each project's failure once.
    notices: Vec<String>,
    /// Each watched project's registered folders.
    registered: BTreeMap<String, BTreeSet<PathBuf>>,
    /// When the registrations were last brought up to date.
    synced: Instant,
    /// A creation event arrived: bring the registrations up to date at the next step.
    resync: bool,
}

impl Watch {
    /// Registers every project's paths and the user config file. A project whose paths cannot be registered is
    /// polled; when the watcher itself cannot start, every project is.
    pub fn new(core: &AppCore) -> Self {
        let (tx, rx) = channel();
        let mut w = Self {
            watcher: None,
            rx,
            polled: BTreeSet::new(),
            notices: Vec::new(),
            registered: BTreeMap::new(),
            synced: Instant::now(),
            resync: false,
        };
        let watcher = notify::recommended_watcher(move |ev: notify::Result<Event>| {
            let _ = tx.send(ev);
        });
        match watcher {
            Ok(watcher) => w.watcher = Some(watcher),
            Err(e) => {
                let ids: Vec<String> = core.slots().iter().map(|s| s.id.clone()).collect();
                w.fall_back(core, &ids, &e.to_string());
                return w;
            }
        }
        w.sync(core, false);
        if let Some(dir) = core.user_file.as_deref().and_then(Path::parent)
            && dir.is_dir()
            && let Some(watcher) = w.watcher.as_mut()
            && let Err(e) = watcher.watch(dir, RecursiveMode::NonRecursive)
        {
            core.log_error(
                "watch",
                &CasterError::new(ErrorCode::Io, format!("cannot watch the user config: {e}")),
            );
        }
        w
    }

    /// The projects that are polled instead of watched.
    pub fn polled(&self) -> &BTreeSet<String> {
        &self.polled
    }

    /// The messages to show once, taken.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// The folders a watched project has registered now.
    pub fn registered(&self, project: &str) -> BTreeSet<PathBuf> {
        self.registered.get(project).cloned().unwrap_or_default()
    }

    /// Registers the folders that appeared since the last call and lets go of those that vanished. With `mark`, a
    /// project that gained a folder is marked dirty: the folder may already hold the change that created it (the
    /// first `caster/gate.log`, the first lane's `worktrees/<name>/HEAD`). A folder that cannot be registered moves
    /// its project to polling.
    fn sync(&mut self, core: &AppCore, mark: bool) {
        let now = Instant::now();
        self.synced = now;
        self.resync = false;
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        // A project closed since (§11.4): its folders go, and it is polled no more.
        let open: BTreeSet<String> = core.slots().iter().map(|s| s.id.clone()).collect();
        self.registered.retain(|id, paths| {
            let keep = open.contains(id);
            if !keep {
                for p in paths.iter() {
                    let _ = watcher.unwatch(p);
                }
            }
            keep
        });
        self.polled.retain(|id| open.contains(id));
        let mut failed = Vec::new();
        for s in core.slots() {
            let Some(t) = crate::feed::targets(core, &s) else {
                continue;
            };
            if self.polled.contains(&s.id) {
                continue;
            }
            let wanted = t.registrations();
            let have = self.registered.entry(s.id.clone()).or_default();
            have.retain(|p| {
                let keep = wanted.iter().any(|(w, _)| w == p);
                if !keep {
                    // notify may have let it go already, when the folder went away.
                    let _ = watcher.unwatch(p);
                }
                keep
            });
            let mut appeared = false;
            for (path, mode) in wanted {
                if have.contains(&path) {
                    continue;
                }
                match watcher.watch(&path, mode) {
                    Ok(()) => {
                        have.insert(path);
                        appeared = true;
                    }
                    Err(e) => {
                        failed.push((s.id.clone(), e.to_string()));
                        break;
                    }
                }
            }
            if appeared && mark {
                s.mark_dirty(now);
            }
        }
        for (id, why) in failed {
            self.fall_back(core, std::slice::from_ref(&id), &why);
        }
    }

    fn fall_back(&mut self, core: &AppCore, ids: &[String], why: &str) {
        for id in ids {
            if self.polled.insert(id.clone()) {
                let text = format!("{id}: watching its files failed; polling every 5 s instead");
                core.log_error("watch", &CasterError::new(ErrorCode::Io, format!("{text} ({why})")));
                self.notices.push(text);
            }
        }
    }

    /// Moves the events that arrive within `wait` (and every one already waiting) onto the projects' dirty marks.
    /// Returns how many projects were marked.
    pub fn pump(&mut self, core: &AppCore, wait: Duration) -> usize {
        let mut marked = 0;
        let mut next = self.rx.recv_timeout(wait).ok();
        while let Some(ev) = next {
            marked += self.apply(core, ev);
            next = self.rx.try_recv().ok();
        }
        marked
    }

    /// Applies one event from notify: marks the projects it concerns (every project for a rescan), or moves the
    /// projects of a failure to polling. Returns how many projects were marked.
    pub fn apply(&mut self, core: &AppCore, ev: notify::Result<Event>) -> usize {
        let now = Instant::now();
        match ev {
            Ok(ev) => {
                if ev.need_rescan() {
                    // The system dropped events: any project may have changed, and a folder may have appeared.
                    self.resync = true;
                    for s in core.slots() {
                        s.mark_dirty(now);
                    }
                    return core.slots().len();
                }
                if matches!(ev.kind, EventKind::Access(_)) {
                    return 0;
                }
                if matches!(ev.kind, EventKind::Create(_)) {
                    self.resync = true;
                }
                let user_config = ev
                    .paths
                    .iter()
                    .any(|p| core.user_file.as_deref().is_some_and(|f| caster_op::same_path(f, p)));
                let mut n = 0;
                for s in core.slots() {
                    if crate::feed::concerns(core, &s.id, &ev.paths) {
                        crate::feed::poll(core, &s.id);
                    }
                    let hit = user_config || s.watch.as_ref().is_some_and(|t| ev.paths.iter().any(|p| t.concerns(p)));
                    if hit {
                        s.mark_dirty(now);
                        n += 1;
                    }
                }
                n
            }
            Err(e) => {
                let ids: Vec<String> = core
                    .slots()
                    .iter()
                    .filter(|s| {
                        e.paths.is_empty()
                            || s.watch.as_ref().is_some_and(|t| {
                                e.paths.iter().any(|p| {
                                    t.concerns(p)
                                        || [&t.ops_dir, &t.git_dir, &t.process_dir]
                                            .into_iter()
                                            .flatten()
                                            .any(|d| p.starts_with(d) || d.starts_with(p))
                                })
                            })
                    })
                    .map(|s| s.id.clone())
                    .collect();
                self.fall_back(core, &ids, &e.to_string());
                0
            }
        }
    }

    /// One step of the watch thread: pumps for at most `wait`, brings the registrations up to date (after a
    /// creation event, or every [`RESYNC_EVERY`]), queues every due round, and a round of each polled project
    /// whose period passed (`last_poll` keeps the times).
    pub fn step(&mut self, core: &AppCore, wait: Duration, last_poll: &mut BTreeMap<String, Instant>) {
        self.pump(core, wait);
        let resync = self.resync || self.synced.elapsed() >= RESYNC_EVERY;
        if resync {
            self.sync(core, true);
        }
        let now = Instant::now();
        let focused = core.focused();
        if resync && let Some(project) = focused.as_deref() {
            crate::feed::poll(core, project);
        }
        for s in core.slots() {
            if s.take_if_due(now, focused.as_deref() == Some(s.id.as_str())) {
                core.enqueue(Job::Round {
                    project: s.id.clone(),
                    force: false,
                });
            }
        }
        for id in &self.polled {
            let at = last_poll.entry(id.clone()).or_insert(now);
            if now.saturating_duration_since(*at) >= POLL_EVERY {
                *at = now;
                core.enqueue(Job::Round {
                    project: id.clone(),
                    force: false,
                });
            }
        }
    }
}

/// Starts the watch thread: it registers every project, then turns changes into debounced rounds, polls the
/// projects it could not watch and tells the window once about each failure.
pub fn start(core: Arc<AppCore>, emit: Arc<dyn Emit>) {
    let for_thread = core.clone();
    let started = std::thread::Builder::new()
        .name("caster-app-watch".into())
        .spawn(move || {
            let core = for_thread;
            let mut w = Watch::new(&core);
            let mut last_poll = BTreeMap::new();
            loop {
                w.step(&core, STEP, &mut last_poll);
                for text in w.take_notices() {
                    emit.notice(&Notice::new(NoticeLevel::Warn, text));
                }
            }
        });
    if let Err(e) = started {
        core.log_error(
            "watch",
            &CasterError::new(
                ErrorCode::Internal,
                format!("cannot start the watch thread: {}", e.kind()),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(s: &str) -> Vec<String> {
        s.split('/').map(str::to_string).collect()
    }

    #[test]
    fn watch_ignores_what_reads_and_running_executors_write() {
        for counts in [
            "ledger.jsonl",
            "questions.md",
            "sessions.json",
            "lanes.json",
            "reviews/G1-S1.md",
            "queue/2026-11-15.md",
            "runs/kimi/G1-S1.summary.json",
            "runs/kimi/G1-S1.lock",
            ".ledger.jsonl.42-0.tmp",
        ] {
            assert!(ops_change_counts(&parts(counts)), "{counts}");
        }
        for ignored in [
            "snapshot.json",
            ".snapshot.json.1234-7.tmp",
            ".lock",
            "hooks.log",
            "txn/abc/journal.json",
            "txn",
            "runs/kimi/G1-S1.jsonl",
            "runs/kimi/deep/G1-S1.summary.json",
            "runs/kimi",
        ] {
            assert!(!ops_change_counts(&parts(ignored)), "{ignored}");
        }
        assert!(!ops_change_counts(&[]));
        assert_eq!(replaced_name(".snapshot.json.1234-7.tmp"), "snapshot.json");
        assert_eq!(replaced_name("plain.tmp"), "plain.tmp");
    }

    #[test]
    fn watch_takes_only_the_git_files_that_move_the_state() {
        for counts in [
            "HEAD",
            "packed-refs",
            "refs/heads/main",
            "worktrees/lane/HEAD",
            "caster/gate.log",
        ] {
            assert!(git_change_counts(&parts(counts)), "{counts}");
        }
        for ignored in [
            "index",
            "objects/ab/cdef",
            "logs/HEAD",
            "worktrees/lane/index",
            "refs",
            "FETCH_HEAD",
        ] {
            assert!(!git_change_counts(&parts(ignored)), "{ignored}");
        }
    }

    #[test]
    fn watch_targets_route_paths_to_their_project() {
        let root = std::env::temp_dir().join("watch-routes");
        let t = Targets {
            ops_dir: Some(root.join("ops").join("demo")),
            git_dir: Some(root.join("repo").join(".git")),
            process_dir: Some(root.join("repo").join("docs").join("process")),
            root: Some(root.join("repo")),
            transcript: None,
        };
        assert!(t.concerns(&root.join("ops/demo/ledger.jsonl")));
        assert!(!t.concerns(&root.join("ops/demo/snapshot.json")));
        assert!(!t.concerns(&root.join("ops/other/ledger.jsonl")));
        assert!(t.concerns(&root.join("repo/.git/refs/heads/main")));
        assert!(!t.concerns(&root.join("repo/.git/index")));
        assert!(t.concerns(&root.join("repo/docs/process/STATUS.md")));
        assert!(!t.concerns(&root.join("repo/src/lib.rs")));
    }

    #[test]
    fn watch_registers_existing_folders_and_the_process_folder_only_inside_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let git = repo.join(".git");
        std::fs::create_dir_all(git.join("refs")).unwrap();
        std::fs::create_dir_all(repo.join("docs/process")).unwrap();
        std::fs::create_dir_all(tmp.path().join("outside")).unwrap();
        let mut t = Targets {
            ops_dir: Some(tmp.path().join("ops/demo")),
            git_dir: Some(git.clone()),
            process_dir: Some(repo.join("docs/process")),
            root: Some(repo.clone()),
            transcript: None,
        };
        let paths = |t: &Targets| -> Vec<PathBuf> { t.registrations().into_iter().map(|(p, _)| p).collect() };
        // No ops dir, no worktrees/ and no caster/ yet: a later resync registers them when they appear.
        assert_eq!(paths(&t), [git.clone(), git.join("refs"), repo.join("docs/process")]);
        std::fs::create_dir_all(git.join("caster")).unwrap();
        std::fs::create_dir_all(tmp.path().join("ops/demo")).unwrap();
        assert!(paths(&t).contains(&git.join("caster")));
        assert!(paths(&t).contains(&tmp.path().join("ops/demo")));
        // A plan folder that resolves outside the repo is never watched.
        t.process_dir = Some(repo.join("..").join("outside"));
        assert!(!paths(&t).iter().any(|p| p.ends_with("outside")), "{:?}", paths(&t));
    }

    #[test]
    fn watch_debounce_waits_for_quiet_and_never_too_long() {
        let t0 = Instant::now();
        let d = Dirty::touch(None, t0);
        assert!(!d.due(t0 + Duration::from_millis(299), true));
        assert!(d.due(t0 + FOCUSED_QUIET, true));
        assert!(!d.due(t0 + Duration::from_millis(1999), false));
        assert!(d.due(t0 + OTHERS_QUIET, false));
        // A change every 200 ms never leaves 300 ms of quiet: the focused round still runs 2 s after the first.
        let mut d = d;
        for i in 1..=9u32 {
            let at = t0 + Duration::from_millis(200) * i;
            d = Dirty::touch(Some(d), at);
            assert!(!d.due(at + Duration::from_millis(100), true), "change {i}");
        }
        assert_eq!(d.first, t0);
        assert!(d.due(t0 + FOCUSED_LATEST, true));
        // Another project waits for 2 s of quiet after the last change (at 1.8 s), or 10 s after the first.
        assert!(!d.due(t0 + Duration::from_millis(3700), false));
        assert!(d.due(t0 + Duration::from_millis(3800), false));
        let mut d = Dirty::touch(None, t0);
        for i in 1..=99u32 {
            d = Dirty::touch(Some(d), t0 + Duration::from_millis(100) * i);
        }
        assert!(!d.due(t0 + Duration::from_millis(9950), false));
        assert!(d.due(t0 + OTHERS_LATEST, false));
    }
}
