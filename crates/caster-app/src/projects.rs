//! Project slots (docs/design/app.md §3.3, §11.4).
//!
//! Only the open project has a slot (wave 7): the launcher lists the user config's `[projects.<id>]` (honouring
//! `--user-config` and `CASTER_CONFIG` like the CLI) without one. A slot holds the project's identity, a
//! context factory (the CLI's context for that repository), a `caster_state::Collector` built with
//! `Collector::new` (the app drives rounds itself, never `spawn`), the last snapshot, what it watches and its dirty
//! mark (§3.8). The webview names the open project by its slot ID only.
//!
//! Every slot's context takes one shared caching session source ([`SharedSessions`]): `claude agents --json` is a
//! Node process and the sessions are machine-wide, so five projects would otherwise spawn it five times a round.

use crate::ipc::types::{Badges, ConfigState, ProjectEntry, ReadMarks};
use crate::watch::{Dirty, Targets};
use caster_contracts::config::UserConfig;
use caster_contracts::economy::Verdict;
use caster_contracts::session::{SessionInfo, SubagentInfo};
use caster_contracts::state::StatusSnapshot;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, EnvFacts, GlobalOpts, SessionSource, Surface, expand_home, same_path};
use caster_state::{Collector, CtxFactory};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long the shared session list is reused (§3.3).
pub const SESSIONS_TTL: Duration = Duration::from_secs(20);

/// The session source every slot's context shares: the first context's own source (`ClaudeSessions`) behind a
/// cache of [`SESSIONS_TTL`], one entry for live sessions and one for all. A failed read is not cached.
pub struct SharedSessions {
    ttl: Duration,
    inner: Mutex<Option<Arc<dyn SessionSource>>>,
    cache: Mutex<[CachedSessions; 2]>,
}

/// One cached session list and when it was read.
type CachedSessions = Option<(Instant, Vec<SessionInfo>)>;

impl SharedSessions {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            inner: Mutex::new(None),
            cache: Mutex::new([None, None]),
        }
    }

    /// Puts this source into `ctx`; the first context it adopts gives the source it wraps.
    pub fn adopt(self: &Arc<Self>, ctx: &mut Ctx) {
        {
            let mut inner = lock(&self.inner);
            if inner.is_none() {
                *inner = Some(ctx.providers.sessions.clone());
            }
        }
        ctx.providers.sessions = self.clone();
    }

    /// Sets the source this one wraps, in place of the one the first context gives, and drops the cache (tests:
    /// a fixed session list).
    pub fn set_source(&self, source: Arc<dyn SessionSource>) {
        *lock(&self.inner) = Some(source);
        *lock(&self.cache) = [None, None];
    }

    /// Drops both cached lists, so the next session read sees the current processes.
    pub fn invalidate(&self) {
        *lock(&self.cache) = [None, None];
    }

    fn inner(&self) -> Result<Arc<dyn SessionSource>, CasterError> {
        lock(&self.inner)
            .clone()
            .ok_or_else(|| CasterError::new(ErrorCode::Internal, "no session source yet"))
    }
}

impl SessionSource for SharedSessions {
    fn sessions(&self, all: bool) -> Result<Vec<SessionInfo>, CasterError> {
        // The cache stays locked during a read, so two rounds at once still spawn one read.
        let mut cache = lock(&self.cache);
        let entry = &mut cache[usize::from(all)];
        if let Some((at, v)) = entry.as_ref()
            && at.elapsed() < self.ttl
        {
            return Ok(v.clone());
        }
        let v = self.inner()?.sessions(all)?;
        *entry = Some((Instant::now(), v.clone()));
        Ok(v)
    }

    fn subagents(&self, session_id: &str) -> Result<Vec<SubagentInfo>, CasterError> {
        self.inner()?.subagents(session_id)
    }
}

/// How the app was asked to start (the arguments of §3.12 that choose projects and files).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchOpts {
    /// `-C <dir>`: add or focus this project.
    pub project_dir: Option<PathBuf>,
    /// `--project <id>`: focus this project.
    pub project_id: Option<String>,
    /// `--user-config <file>`.
    pub user_config: Option<PathBuf>,
    /// `--data-dir <dir>`.
    pub data_dir: Option<PathBuf>,
    /// `--feed-from <file>`: accepted and read by nothing since E5a, when the orchestrator's feed left the app;
    /// `cargo xtask screenshots` still passes it.
    pub feed_from: Option<PathBuf>,
    /// `--hidden`: start the core and tray without a webview.
    pub hidden: bool,
    /// `--measure-tray`: the smoke driver's close, wait, sample and reopen step.
    pub measure_tray: bool,
}

/// Locks a mutex, recovering the data of a poisoned one: a panicked round must not stop the app.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One project.
pub struct Slot {
    pub id: String,
    pub name: String,
    pub repo: PathBuf,
    pub milestone: String,
    pub config: ConfigState,
    /// Why the config did not load.
    pub error: Option<CasterError>,
    /// `[projects.<id>] orchestrator`: `auto`, a job name or a short ID.
    pub orchestrator: String,
    /// What the watcher registers for this project (§3.8); absent when its config did not load.
    pub watch: Option<Targets>,
    /// The decisions file and the queue folder, whose marks each round takes; absent when the config did not load.
    marked: Option<(PathBuf, PathBuf)>,
    marks: Mutex<ReadMarks>,
    factory: Option<CtxFactory>,
    collector: Mutex<Option<Collector>>,
    last: Mutex<Option<StatusSnapshot>>,
    last_round: Mutex<Option<Instant>>,
    dirty: Mutex<Option<Dirty>>,
}

impl std::fmt::Debug for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slot")
            .field("id", &self.id)
            .field("repo", &self.repo)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl Slot {
    /// The context factory, absent for a project whose config did not load.
    pub fn factory(&self) -> Option<&CtxFactory> {
        self.factory.as_ref()
    }

    /// The last snapshot, if a round ran.
    pub fn last(&self) -> Option<StatusSnapshot> {
        lock(&self.last).clone()
    }

    /// The marks the last round took.
    pub fn marks(&self) -> ReadMarks {
        lock(&self.marks).clone()
    }

    /// When the last round finished.
    pub fn last_round(&self) -> Option<Instant> {
        *lock(&self.last_round)
    }

    /// Marks a change seen at `now` (§3.8).
    pub fn mark_dirty(&self, now: Instant) {
        let mut d = lock(&self.dirty);
        *d = Some(Dirty::touch(*d, now));
    }

    /// Whether a change waits for a round.
    pub fn is_dirty(&self) -> bool {
        lock(&self.dirty).is_some()
    }

    /// Clears the mark and says yes when its round is due at `now` (the debounce of §3.8).
    pub fn take_if_due(&self, now: Instant, focused: bool) -> bool {
        let mut d = lock(&self.dirty);
        if d.is_some_and(|x| x.due(now, focused)) {
            *d = None;
            return true;
        }
        false
    }

    /// One round: `Collector::snapshot()` (which computes without storing `snapshot.json`), then the read marks.
    /// `force` starts from a fresh collector, so the state is computed again even when the git stamp has not moved.
    /// `None` for a project whose config did not load.
    pub fn round(&self, force: bool) -> Option<Round> {
        let factory = self.factory.clone()?;
        let snap = {
            let mut c = lock(&self.collector);
            if force || c.is_none() {
                *c = Some(Collector::new(factory));
            }
            c.as_mut().map(Collector::snapshot)?
        };
        *lock(&self.last_round) = Some(Instant::now());
        let changed = {
            let mut last = lock(&self.last);
            let changed = last.as_ref().is_none_or(|old| !same_but_time(old, &snap));
            *last = Some(snap.clone());
            changed
        };
        let marks_moved = self.marked.as_ref().is_some_and(|(decisions, queue)| {
            let now = ReadMarks {
                decisions: file_mark(decisions),
                queue: folder_mark(queue),
            };
            let mut m = lock(&self.marks);
            let moved = *m != now;
            *m = now;
            moved
        });
        Some(Round {
            snap,
            changed,
            marks_moved,
        })
    }

    /// The card entry of this slot.
    pub fn entry(&self) -> ProjectEntry {
        let last = self.last();
        let orchestrator = Some(self.orchestrator.as_str()).filter(|o| !o.trim().is_empty());
        ProjectEntry {
            id: self.id.clone(),
            name: self.name.clone(),
            repo: crate::paths::plain(&self.repo).to_string_lossy().into_owned(),
            config: self.config,
            error: self.error.clone(),
            badges: last
                .as_ref()
                .map(|s| badges(s, orchestrator, &self.repo))
                .unwrap_or_default(),
            card: last.map(|s| s.card),
            milestone: self.milestone.clone(),
        }
    }
}

/// What one round found.
#[derive(Debug, Clone)]
pub struct Round {
    pub snap: StatusSnapshot,
    /// The snapshot differs from the last one (`card.at` aside).
    pub changed: bool,
    /// The read marks differ from the last round's: a decision or a queue note was written.
    pub marks_moved: bool,
}

/// A digest of `parts`, as hex: marks travel in every `status:changed`, so they stay short.
fn digest(parts: &[(String, u64, u128)]) -> String {
    use std::hash::{Hash, Hasher};
    if parts.is_empty() {
        return String::new();
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// One entry's (name, size, modification time in ns), from its metadata only: taking a mark reads no file.
fn entry(name: String, m: &std::fs::Metadata) -> (String, u64, u128) {
    let at = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    (name, m.len(), at)
}

/// The mark of one file: empty when it does not exist.
pub fn file_mark(path: &Path) -> String {
    std::fs::metadata(path).map_or_else(|_| String::new(), |m| digest(&[entry(String::new(), &m)]))
}

/// The mark of a folder's files (not recursive): empty when it does not exist or holds none.
pub fn folder_mark(dir: &Path) -> String {
    let mut parts: Vec<(String, u64, u128)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file()
                .then(|| entry(e.file_name().to_string_lossy().into_owned(), &m))
        })
        .collect();
    parts.sort();
    digest(&parts)
}

/// Whether two snapshots are equal with `card.at` aside.
pub fn same_but_time(a: &StatusSnapshot, b: &StatusSnapshot) -> bool {
    let mut b = b.clone();
    b.card.at = a.card.at;
    *a == b
}

/// The badges of a card (§3.6). `needs_you` counts the hold, open questions, waiting gates, protected requests
/// (`owner.protected_waiting`), sessions of this repository waiting for input, and a budget verdict other than `go`.
pub fn badges(s: &StatusSnapshot, orchestrator: Option<&str>, repo: &Path) -> Badges {
    let c = &s.card;
    let waiting_sessions = s
        .sessions
        .iter()
        .filter(|x| !x.needs.trim().is_empty() && caster_op::is_within(Path::new(&x.cwd), repo))
        .count();
    let n = |len: usize| u32::try_from(len).unwrap_or(u32::MAX);
    let mut b = Badges {
        questions: c.owner.open_questions,
        gates: n(c.owner.gates_waiting.len()),
        protected: n(c.owner.protected_waiting.len()),
        hold: c.hold.active,
        running: n(c.running.len()),
        merge: n(c.ready.merge.len()),
        review: n(c.ready.review.len()),
        decide: n(c.ready.decide.len()),
        verdict: c.budget.verdict,
        session: caster_claude::orchestrator::pick(&s.sessions, orchestrator.unwrap_or("auto"), repo)
            .map(|x| x.state.clone()),
        errors: n(s.errors.len()),
        ..Badges::default()
    };
    let slow = !matches!(b.verdict, Verdict::Go);
    b.needs_you = b
        .questions
        .saturating_add(b.gates)
        .saturating_add(b.protected)
        .saturating_add(u32::from(b.hold))
        .saturating_add(n(waiting_sessions))
        .saturating_add(u32::from(slow));
    b
}

/// The user config and the project a launch names.
pub struct ProjectList {
    pub user: UserConfig,
    pub user_file: Option<PathBuf>,
    /// The open project's slot: the project `-C` or `--project` named, when it is listed and its config loads.
    pub slots: Vec<Arc<Slot>>,
    /// The slot of `-C` or `--project`, when it opened.
    pub launch_slot: Option<String>,
    /// A named folder that needs setup: its setup flow starts on the window's first `app_mode` call.
    pub pending_setup: Option<PathBuf>,
    /// Why the named project did not open (a config error, a missing folder, an unknown ID).
    pub note: String,
    /// The session source every slot's context shares.
    pub sessions: Arc<SharedSessions>,
}

/// The user config file this launch reads: `--user-config`, else `CASTER_CONFIG` (the flag wins, A§4.3).
pub fn explicit_user_config(launch: &LaunchOpts, env: &EnvFacts) -> Option<PathBuf> {
    launch.user_config.clone().or_else(|| {
        env.get("CASTER_CONFIG")
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
    })
}

/// The folder a launch names: `-C <dir>` (made absolute), else the repo of `--project <id>`.
pub fn launch_folder(launch: &LaunchOpts, user: &UserConfig, env: &EnvFacts) -> Result<Option<PathBuf>, String> {
    if let Some(dir) = &launch.project_dir {
        let dir = if dir.is_absolute() {
            dir.clone()
        } else {
            std::env::current_dir()
                .map_err(|_| "cannot read the current directory".to_string())?
                .join(dir)
        };
        // The repository the folder is in, as the CLI's `-C` finds it (§11.6).
        return Ok(Some(crate::launcher::launch_root(
            &std::fs::canonicalize(&dir).unwrap_or(dir),
        )));
    }
    if let Some(id) = &launch.project_id {
        let p = user.projects.get(id).ok_or_else(|| {
            let shown: String = id.chars().take(64).collect();
            format!("no project {shown:?} in the user config")
        })?;
        let home = env.home();
        let raw = p.repo.trim();
        return Ok(Some(crate::paths::plain(
            &expand_home(raw, home.as_deref()).unwrap_or_else(|| PathBuf::from(raw)),
        )));
    }
    Ok(None)
}

/// Loads the user config and, when the launch names a project that is listed and whose config loads, its slot
/// (§11.6). A named folder that needs setup is kept for its setup flow; anything else becomes the launcher's note.
pub fn load(launch: &LaunchOpts, env: &EnvFacts) -> Result<ProjectList, CasterError> {
    let explicit = explicit_user_config(launch, env);
    // A user config that does not load starts the app on the launcher with no project; the launcher reads the file
    // again and shows its error (§11.1).
    let (user, user_file) = caster_core::config::load_user(explicit.as_deref()).unwrap_or_default();
    let sessions = Arc::new(SharedSessions::new(SESSIONS_TTL));
    let mut list = ProjectList {
        user,
        user_file,
        slots: Vec::new(),
        launch_slot: None,
        pending_setup: None,
        note: String::new(),
        sessions,
    };
    let folder = match launch_folder(launch, &list.user, env) {
        Ok(Some(f)) => f,
        Ok(None) => return Ok(list),
        Err(note) => {
            list.note = note;
            return Ok(list);
        }
    };
    let home = env.home();
    let listed = list.user.projects.iter().find_map(|(id, p)| {
        let raw = p.repo.trim();
        if raw.is_empty() {
            return None;
        }
        let repo = crate::paths::plain(&expand_home(raw, home.as_deref()).unwrap_or_else(|| PathBuf::from(raw)));
        (same_path(&repo, &folder) || caster_op::is_within(&folder, &repo))
            .then(|| (id.clone(), repo, p.orchestrator.clone()))
    });
    let at = listed
        .as_ref()
        .map_or_else(|| folder.clone(), |(_, repo, _)| repo.clone());
    let c = crate::launcher::classify(&at, listed.is_some());
    match (c.state, listed) {
        (crate::ipc::types::RowState::Ready, Some((id, repo, orchestrator))) => {
            let s = build_slot(&id, &repo, &orchestrator, launch, env, &list.sessions);
            if s.factory().is_some() {
                list.launch_slot = Some(s.id.clone());
                list.slots.push(Arc::new(s));
            } else {
                list.note = s.error.map(|e| e.message).unwrap_or_default();
            }
        }
        (crate::ipc::types::RowState::NeedsSetup, _) => list.pending_setup = Some(at),
        (crate::ipc::types::RowState::ConfigError, _) => {
            list.note = format!("{}: caster.toml does not load: {}", at.display(), c.detail);
        }
        (_, _) => list.note = format!("{} is missing", at.display()),
    }
    Ok(list)
}

/// The slot of a listed project: `id` is its `[projects.<id>]` key, `repo` its folder.
pub fn build_slot(
    id: &str,
    repo: &Path,
    orchestrator: &str,
    launch: &LaunchOpts,
    env: &EnvFacts,
    sessions: &Arc<SharedSessions>,
) -> Slot {
    slot(id, &crate::paths::plain(repo), orchestrator, launch, env, sessions)
}

/// One slot for repository `repo`, listed under `id` (empty for the `-C` project: its config names it).
fn slot(
    id: &str,
    repo: &Path,
    orchestrator: &str,
    launch: &LaunchOpts,
    env: &EnvFacts,
    sessions: &Arc<SharedSessions>,
) -> Slot {
    let mut opts = GlobalOpts::default();
    opts.json = true;
    opts.project = Some(repo.to_path_buf());
    opts.config = explicit_user_config(launch, env);
    let mut s = Slot {
        id: id.to_string(),
        name: String::new(),
        repo: repo.to_path_buf(),
        milestone: String::new(),
        config: ConfigState::Ok,
        error: None,
        orchestrator: orchestrator.to_string(),
        watch: None,
        marked: None,
        marks: Mutex::new(ReadMarks::default()),
        factory: None,
        collector: Mutex::new(None),
        last: Mutex::new(None),
        last_round: Mutex::new(None),
        dirty: Mutex::new(None),
    };
    match caster::app_context(&opts, env.clone()) {
        Ok(ctx) => match (&ctx.project, &ctx.project_error) {
            (Some(p), _) => {
                if s.id.is_empty() {
                    s.id.clone_from(&p.id);
                }
                s.name = if p.config.project.name.trim().is_empty() {
                    s.id.clone()
                } else {
                    p.config.project.name.clone()
                };
                s.milestone.clone_from(&p.config.project.milestone);
                s.repo = crate::paths::plain(&p.main_root);
                s.watch = Some(Targets::of(p));
                s.marked = Some((
                    caster_state::paths::project_path(p, &p.config.paths.decisions),
                    p.ops_dir.join("queue"),
                ));
                let env = env.clone();
                let sessions = sessions.clone();
                // The app's surface (§3.3, §3.10): owner acts are recorded with provenance `app`, and `owner_act`
                // comes from `Capabilities::compute_desktop`, which needs the ancestor walk the app ran at start.
                s.factory = Some(Arc::new(move || {
                    let mut ctx = caster::app_context(&opts, env.clone())?;
                    ctx.providers.quotas.retain(|q| q.name() == "claude");
                    sessions.adopt(&mut ctx);
                    ctx.set_surface(Surface::App);
                    Ok(ctx)
                }));
            }
            (None, Some(e)) => {
                s.config = ConfigState::Invalid;
                s.error = Some(e.clone());
            }
            (None, None) => {
                s.config = ConfigState::Missing;
                s.error = Some(CasterError::new(
                    ErrorCode::ConfigMissing,
                    format!("no caster.toml in {}", crate::paths::plain(repo).display()),
                ));
            }
        },
        Err(e) => {
            s.config = ConfigState::Invalid;
            s.error = Some(e);
        }
    }
    if s.name.is_empty() {
        s.name.clone_from(&s.id);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::session::SessionInfo;

    #[test]
    fn badges_count_what_waits_on_the_owner() {
        let repo = std::env::temp_dir().join("badge-repo");
        let mut s = StatusSnapshot::default();
        s.card.owner.open_questions = 2;
        s.card.owner.gates_waiting = vec!["release-1".into()];
        s.card.owner.protected_waiting = vec!["G1-S2".into()];
        s.card.hold.active = true;
        s.card.budget.verdict = Verdict::Slow;
        s.card.ready.merge = vec!["G1-S1".into()];
        let mut waiting = SessionInfo::default();
        waiting.cwd = repo.to_string_lossy().into_owned();
        waiting.needs = "permission".into();
        waiting.state = "waiting".into();
        waiting.live = true;
        let mut elsewhere = waiting.clone();
        elsewhere.cwd = std::env::temp_dir().join("other").to_string_lossy().into_owned();
        s.sessions = vec![waiting, elsewhere];
        s.errors = vec!["git: x".into()];
        let b = badges(&s, Some("auto"), &repo);
        assert_eq!(b.needs_you, 2 + 1 + 1 + 1 + 1 + 1, "{b:?}");
        assert_eq!((b.merge, b.errors, b.hold, b.protected), (1, 1, true, 1));
        assert_eq!(b.session.as_deref(), Some("waiting"));
    }

    /// A session source that counts its reads.
    #[derive(Default)]
    struct Counting(std::sync::atomic::AtomicUsize);

    impl Counting {
        fn reads(&self) -> usize {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl SessionSource for Counting {
        fn sessions(&self, _all: bool) -> Result<Vec<SessionInfo>, CasterError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(vec![SessionInfo::default()])
        }
        fn subagents(&self, _: &str) -> Result<Vec<SubagentInfo>, CasterError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn app_shared_sessions_read_once_per_ttl_for_every_project() {
        let counting = Arc::new(Counting::default());
        let shared = Arc::new(SharedSessions::new(Duration::from_millis(200)));
        let mut contexts: Vec<Ctx> = (0..5)
            .map(|_| {
                let mut providers = caster_op::fakes::providers();
                providers.sessions = counting.clone();
                Ctx::new(
                    std::env::temp_dir(),
                    EnvFacts::default(),
                    UserConfig::default(),
                    providers,
                )
            })
            .collect();
        for c in &mut contexts {
            shared.adopt(c);
        }
        for c in &contexts {
            assert_eq!(c.providers.sessions.sessions(false).unwrap().len(), 1);
        }
        assert_eq!(counting.reads(), 1, "five projects, one read");
        contexts[0].providers.sessions.sessions(true).unwrap();
        assert_eq!(counting.reads(), 2, "`all` is its own entry");
        std::thread::sleep(Duration::from_millis(250));
        contexts[3].providers.sessions.sessions(false).unwrap();
        assert_eq!(counting.reads(), 3, "read again after the TTL");
    }

    #[test]
    fn snapshots_compare_without_their_time() {
        let a = StatusSnapshot::default();
        let mut b = a.clone();
        b.card.at = chrono::Utc::now();
        assert!(same_but_time(&a, &b));
        b.errors.push("x".into());
        assert!(!same_but_time(&a, &b));
    }
}
