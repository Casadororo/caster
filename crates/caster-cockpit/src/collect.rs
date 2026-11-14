//! Builds snapshots (architecture §14). The project state comes from caster-state: its collector (`caster.status/1`:
//! stages, flags, runs, questions and quota readings, computed again only when the state moved, with quotas read
//! on their own thread so a slow network never stalls a refresh), or `caster_state::snapshot` for the one-shot
//! modes. Each round adds what only the cockpit draws:
//!
//! - the orchestrator's session, its feed and its subagents (caster-claude);
//! - the integration branch's recent commits and each slice's steps (caster-io's git reader, asked again only when
//!   a watched git file changed, or a minute went by);
//! - the quota history and the raw bodies of the owner's questions;
//! - when each question was added (the ledger's `ask.added` lines, read on from where the last round stopped).

use crate::config::Config;
use crate::model::{
    Agent, AgentStatus, Commit, ExecRun, Integration, Job, Orchestrator, Question, QuotaPoint, Slice, Snapshot, Stage,
    Step,
};
use caster_claude::ClaudeHome;
use caster_claude::subagents::AgentReader;
use caster_claude::transcript::TranscriptReader;
use caster_contracts::config::UserConfig;
use caster_contracts::exec::RunSummary;
use caster_contracts::ledger::Event;
use caster_contracts::state::{Flag, SliceRow, StatusSnapshot};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::conventions::{CommitKind, Conventions};
use caster_core::ids::{IdGrammar, Ids};
use caster_io::gitx::{CommitInfo, Git, GitEnv, RefInfo, Stamp};
use caster_io::text::one_line;
use caster_op::{Ctx, EnvFacts, ProjectHandle};
use caster_state::studies::StudyReader;
use caster_state::{CtxFactory, Detail};
use chrono::{DateTime, Duration, Utc};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::{Duration as Wait, Instant};

pub use caster_state::Command;

/// Git is asked again at least this often, even when none of its watched files changed.
const GIT_FULL: Wait = Wait::from_secs(60);
/// How often the Claude CLI is asked for the sessions when the job files name no orchestrator.
const LIST_EVERY: Wait = Wait::from_secs(30);
/// How far back the quota history is read.
const HISTORY_DAYS: i64 = 8;
/// How long the cockpit thread waits for a state snapshot before it looks at its commands again.
const POLL: Wait = Wait::from_millis(200);

/// The git answers kept between rounds.
#[derive(Default)]
struct GitView {
    dir: PathBuf,
    stamp: Option<Stamp>,
    at: Option<Instant>,
    /// The integration branch's commits over the plan horizon, newest first.
    log: Vec<CommitInfo>,
    /// Every branch and executor ref.
    refs: Vec<RefInfo>,
    error: Option<String>,
}

impl GitView {
    /// Asks git again when a watched file changed, the directory changed, or [`GIT_FULL`] went by.
    fn refresh(&mut self, git: &Git, branch: &str, days: i64) {
        let stamp = Git::stamp(&git.watched(&[branch]));
        let moved = self.dir != git.toplevel() || self.stamp.as_ref() != Some(&stamp);
        if !moved && self.at.is_some_and(|t| t.elapsed() < GIT_FULL) {
            return;
        }
        self.dir = git.toplevel().to_path_buf();
        self.error = None;
        self.log = match git.log(&format!("refs/heads/{branch}"), None, Some(days.max(1))) {
            Ok(l) => l,
            Err(e) => {
                self.error = Some(format!("git: {}", e.message));
                Vec::new()
            }
        };
        let mut refs = git.refs("refs/heads").unwrap_or_default();
        refs.extend(git.refs("refs/caster").unwrap_or_default());
        self.refs = refs;
        self.stamp = Some(stamp);
        self.at = Some(Instant::now());
    }
}

/// What the cockpit reads besides `caster.status/1`, kept between rounds so unchanged files are not read again.
#[derive(Default)]
pub struct Extras {
    transcript: TranscriptReader,
    agents: AgentReader,
    studies: StudyReader,
    git: GitView,
    /// The history file's mtime when it was read, and its points.
    history: (Option<DateTime<Utc>>, Vec<QuotaPoint>),
    /// The CLI's session listing and when it was taken, used while the job files name no orchestrator.
    listed: Option<(Instant, Vec<Job>)>,
    asked: Asked,
}

/// When each question was added, from the ledger's `ask.added` lines, and how far the live ledger was read.
#[derive(Default)]
struct Asked {
    ops: PathBuf,
    offset: u64,
    at: BTreeMap<u32, DateTime<Utc>>,
}

impl Asked {
    /// Reads the ledger on from the last offset; another ops dir starts over. A ledger that cannot be read leaves
    /// what was read before.
    fn read(&mut self, ops: &Path) -> &BTreeMap<u32, DateTime<Utc>> {
        if self.ops != ops {
            *self = Self {
                ops: ops.to_path_buf(),
                ..Self::default()
            };
        }
        if let Ok((lines, next)) = caster_io::ledger::Ledger::open(ops).and_then(|l| l.read_from(self.offset)) {
            for l in lines {
                if let Event::AskAdded(a) = &l.event {
                    self.at.entry(a.n).or_insert(l.ts);
                }
            }
            self.offset = next;
        }
        &self.at
    }
}

impl Extras {
    /// The next round asks git again.
    pub fn forget(&mut self) {
        self.git.at = None;
    }

    /// The cockpit's snapshot: `status` and what the cockpit reads besides it.
    pub fn round(&mut self, ctx: &Ctx, cfg: &Config, status: StatusSnapshot) -> Snapshot {
        let now = ctx.now();
        let mut snap = Snapshot {
            taken: Some(now),
            errors: status.errors.clone(),
            ..Snapshot::default()
        };
        snap.claude = status.usage.iter().find(|u| u.provider == "claude").cloned();
        snap.exec = status.usage.iter().find(|u| u.provider != "claude").cloned();
        self.read_history(&ctx.user, now);
        snap.history = self.history.1.clone();
        let Some(p) = ctx.project.as_ref() else {
            snap.status = status;
            return snap;
        };
        let g = &cfg.grammar;
        let conv = Conventions::from_project(&p.config).ok();
        let branch = p.config.git.integration_branch.clone();

        // Git: the recent commits, the refs, and the legacy study commits.
        let git = Git::open_with(&integration_dir(p), git_env(&ctx.env));
        match &git {
            Ok(git) => self.git.refresh(git, &branch, cfg.plan_days.max(cfg.recent_days)),
            Err(e) => self.git.error = Some(format!("git: {}", e.message)),
        }
        if let Some(e) = &self.git.error
            && !snap.errors.iter().any(|x| x == e)
        {
            snap.errors.push(e.clone());
        }
        snap.integration = integration(&status, &self.git.log, &branch);
        if p.config.ids.legacy_studies
            && let Ok(git) = &git
        {
            let head = status.card.integration.head.clone();
            snap.studies = self.studies.read(Some(git), &branch, &head, cfg.plan_days.max(1));
        }

        // The orchestrator, its feed and its subagents.
        if ctx.caps.read_claude_data {
            let home = ctx
                .claude_home
                .clone()
                .map_or_else(|| ClaudeHome::locate(&ctx.user, &ctx.env), ClaudeHome::at);
            let jobs = self.jobs(&home, ctx, cfg, &p.main_root);
            let (orchestrator, agents) = self.orchestrator(&home, &jobs, cfg, &p.main_root);
            if orchestrator.is_none() {
                snap.errors.push(crate::ui::no_session(&cfg.orchestrator));
            }
            snap.orchestrator = orchestrator;
            snap.agents = agents;
        }

        // Runs, slices, questions.
        snap.runs = runs(&status, now - Duration::days(cfg.recent_days));
        let known = known_set(g, &status.slices);
        let horizon = cfg.plan_horizon(now);
        let steps = conv.as_ref().map(|c| steps_of(&self.git.log, c)).unwrap_or_default();
        for row in &status.slices {
            match Stage::from_state(row.stage) {
                None => snap.planned.push((row.id.clone(), row.title.clone())),
                Some(stage) => {
                    snap.known_ids.push(row.id.clone());
                    if stage == Stage::Pushed && row.updated.is_some_and(|t| t < horizon) {
                        continue;
                    }
                    let mut s = slice(row, stage, &steps, &self.git.refs, g, &p.ops_dir);
                    s.active = active(row, &snap.runs, &snap.agents, &known, g);
                    snap.slices.push(s);
                }
            }
        }
        snap.questions = questions(p, cfg);
        snap.asked = self.asked.read(&p.ops_dir).clone();
        snap.status = status;
        snap
    }

    /// The jobs of the job files; when they name no orchestrator, also the CLI's listing (asked at most every
    /// [`LIST_EVERY`]).
    fn jobs(&mut self, home: &ClaudeHome, ctx: &Ctx, cfg: &Config, repo: &Path) -> Vec<Job> {
        let mut jobs = caster_claude::sessions::read_jobs(&home.root, cfg.recent_days);
        if jobs.iter().any(|j| is_orchestrator(j, &cfg.orchestrator, repo)) {
            return jobs;
        }
        if self.listed.as_ref().is_none_or(|(at, _)| at.elapsed() >= LIST_EVERY) {
            let listed = caster_claude::ClaudeSessions::new(home.clone(), ctx.user.claude.cli.clone())
                .with_recent_days(cfg.recent_days)
                .jobs(false)
                .unwrap_or_default();
            self.listed = Some((Instant::now(), listed));
        }
        if let Some((_, listed)) = &self.listed {
            for j in listed {
                if !jobs.iter().any(|x| x.short == j.short) {
                    jobs.push(j.clone());
                }
            }
        }
        jobs
    }

    /// The orchestrator (its session, feed and working subagents) and the subagents of every session that is the
    /// orchestrator's, so a restarted orchestrator keeps its lanes in the pipeline.
    fn orchestrator(
        &mut self,
        home: &ClaudeHome,
        jobs: &[Job],
        cfg: &Config,
        repo: &Path,
    ) -> (Option<Orchestrator>, Vec<Agent>) {
        let mine: Vec<&Job> = jobs
            .iter()
            .filter(|j| is_orchestrator(j, &cfg.orchestrator, repo))
            .collect();
        let sessions: Vec<(&str, &str)> = mine
            .iter()
            .filter(|j| !j.session_id.is_empty())
            .map(|j| (j.session_id.as_str(), j.short.as_str()))
            .collect();
        let mut agents = self.agents.read(home, &sessions, cfg.recent_days);
        let infos: Vec<_> = mine.iter().map(|j| j.info(None)).collect();
        let Some(job) = caster_claude::orchestrator::pick(&infos, &cfg.orchestrator, repo).and_then(|info| {
            mine.iter()
                .find(|j| j.short == info.short_id && j.session_id == info.session_id)
        }) else {
            return (None, agents);
        };
        let f = self.transcript.read(home, &job.session_id);
        // A subagent the orchestrator stopped never marks itself finished; its end notification says so.
        for a in agents.iter_mut().filter(|a| a.job == job.short) {
            if a.status != AgentStatus::Done && caster_claude::orchestrator::has_ended(&f.ended, &a.id, a.last) {
                a.status = AgentStatus::Done;
            }
        }
        let working = agents
            .iter()
            .filter(|a| a.job == job.short && a.status == AgentStatus::Running)
            .cloned()
            .collect();
        let o = Orchestrator {
            job: (*job).clone(),
            feed: f.feed,
            talk: f.talk,
            recap: f.recap,
            recap_at: f.recap_at,
            model: f.model,
            context: f.context,
            last: f.last,
            turn_since: f.turn_since,
            working,
        };
        (Some(o), agents)
    }

    /// The quota history, read again when its file changed.
    fn read_history(&mut self, user: &UserConfig, now: DateTime<Utc>) {
        let dir = quota_dir(user);
        let stamp = caster_io::fsx::mtime(&dir.join("history.jsonl"));
        if stamp != self.history.0 || stamp.is_none() {
            let points = caster_io::quota_cache::history(&dir, now - Duration::days(HISTORY_DAYS));
            self.history = (stamp, points);
        }
    }
}

/// Whether a job is the orchestrator's: by name or short ID, or, with `auto` (or nothing), any session working
/// in the repository.
fn is_orchestrator(j: &Job, name: &str, repo: &Path) -> bool {
    let name = name.trim();
    if !name.is_empty() && name != "auto" {
        return j.name == name || j.short == name;
    }
    !j.cwd.is_empty() && !repo.as_os_str().is_empty() && caster_op::is_within(Path::new(&j.cwd), repo)
}

/// The integration branch: the card's counts, and its commits over the horizon (the first `ahead` not pushed).
fn integration(status: &StatusSnapshot, log: &[CommitInfo], branch: &str) -> Option<Integration> {
    let c = &status.card.integration;
    if c.head.is_empty() && log.is_empty() {
        return None;
    }
    let recent: Vec<Commit> = log
        .iter()
        .enumerate()
        .map(|(i, x)| Commit {
            sha: sha7(&x.sha).to_string(),
            when: x.when,
            subject: x.subject.clone(),
            pushed: i >= c.ahead as usize,
        })
        .collect();
    Some(Integration {
        branch: if c.branch.is_empty() {
            branch.to_string()
        } else {
            c.branch.clone()
        },
        head: if c.head.is_empty() {
            recent.first().map(|x| x.sha.clone()).unwrap_or_default()
        } else {
            c.head.clone()
        },
        subject: recent.first().map(|x| x.subject.clone()).unwrap_or_default(),
        ahead: c.ahead,
        behind: c.behind,
        dirty: c.dirty,
        recent,
    })
}

/// The first seven characters of a SHA.
fn sha7(s: &str) -> &str {
    &s[..s.len().min(7)]
}

fn step(c: &CommitInfo) -> Step {
    Step {
        sha: sha7(&c.sha).to_string(),
        subject: c.subject.clone(),
        when: c.when,
    }
}

/// Each slice's brief, lane and merge commits on the integration branch, by the commit conventions; later
/// commits win.
#[derive(Debug, Default)]
struct Steps {
    brief: HashMap<String, Step>,
    lane: HashMap<String, Step>,
    merge: HashMap<String, Step>,
}

fn steps_of(log: &[CommitInfo], conv: &Conventions) -> Steps {
    let mut s = Steps::default();
    for c in log.iter().rev() {
        match conv.classify(&c.subject, &c.trailers) {
            CommitKind::Brief { ids } => {
                for id in ids {
                    s.brief.insert(id.raw, step(c));
                }
            }
            CommitKind::Merge { id, .. } => {
                s.merge.insert(id.raw, step(c));
            }
            CommitKind::Lane { id } => {
                if conv.legacy_direct() {
                    s.merge.insert(id.raw.clone(), step(c));
                }
                s.lane.insert(id.raw, step(c));
            }
            _ => {}
        }
    }
    s
}

/// One slice row with its steps.
fn slice(row: &SliceRow, stage: Stage, steps: &Steps, refs: &[RefInfo], g: &IdGrammar, ops: &Path) -> Slice {
    let lane_ref = row.lane.as_deref().map(|l| {
        if l.starts_with("refs/") {
            l.to_string()
        } else {
            format!("refs/heads/{l}")
        }
    });
    let lane = lane_ref
        .and_then(|name| refs.iter().find(|r| r.name == name))
        .map(|r| Step {
            sha: sha7(&r.sha).to_string(),
            subject: r.subject.clone(),
            when: r.when,
        })
        .or_else(|| steps.lane.get(&row.id).cloned());
    let review = g.parse(&row.id).and_then(|id| {
        let file = format!("{}.json", g.review_key(&id));
        let at = caster_io::fsx::mtime(&ops.join("reviews").join(&file))?;
        Some((file, Some(at)))
    });
    let started = stage >= Stage::Building || lane.is_some();
    Slice {
        id: row.id.clone(),
        stage,
        flags: row.flags.clone(),
        who: if started { row.executor.clone() } else { String::new() },
        brief: steps.brief.get(&row.id).cloned(),
        lane,
        review,
        merge: steps.merge.get(&row.id).cloned(),
        active: None,
        updated: row.updated,
    }
}

/// The known-ID set of the rows, to find the slices a subagent's description names.
fn known_set(g: &IdGrammar, rows: &[SliceRow]) -> Ids {
    let mut ids = Ids::default();
    for r in rows {
        if let Some(id) = g.parse(&r.id) {
            ids.insert(id);
        }
    }
    ids
}

/// What works on a slice now: a running executor run, else a running subagent that names it (its role).
fn active(row: &SliceRow, runs: &[ExecRun], agents: &[Agent], known: &Ids, g: &IdGrammar) -> Option<String> {
    if let Some(r) = runs.iter().find(|r| r.running && r.slice == row.id) {
        return Some(r.executor.clone());
    }
    if row.flags.iter().any(|f| matches!(f, Flag::Cut | Flag::Stalled)) {
        return None;
    }
    agents
        .iter()
        .filter(|a| a.status == AgentStatus::Running)
        .find(|a| {
            known
                .find_known(g, &format!("{}\n{}", a.description, a.branch))
                .iter()
                .any(|id| id.raw == row.id)
        })
        .map(|a| a.role().to_string())
}

/// The executor runs: running ones from the card, finished ones from their summaries within `since`.
fn runs(status: &StatusSnapshot, since: DateTime<Utc>) -> Vec<ExecRun> {
    let mut out: Vec<ExecRun> = status
        .card
        .executors
        .iter()
        .filter_map(|e| {
            Some(ExecRun {
                executor: e.name.clone(),
                slice: e.running.clone()?,
                running: true,
                ..ExecRun::default()
            })
        })
        .collect();
    for s in &status.runs {
        let finished = run_of(s);
        let replaced = out
            .iter()
            .any(|r| r.running && r.executor == finished.executor && r.slice == finished.slice);
        if !replaced && finished.finished.is_some_and(|t| t >= since) {
            out.push(finished);
        }
    }
    out.sort_by(|a, b| b.running.cmp(&a.running).then(b.finished.cmp(&a.finished)));
    out
}

/// A finished run from its summary.
fn run_of(s: &RunSummary) -> ExecRun {
    let last = s
        .last_message
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .take(6)
        .collect::<Vec<_>>()
        .join(" ");
    ExecRun {
        executor: s.executor.clone(),
        slice: s.id.clone(),
        running: false,
        exit_code: s.exit.map(i64::from),
        wall_s: s
            .ended_at
            .map(|e| (e - s.started_at).num_milliseconds().max(0) as f64 / 1000.0),
        finished: s.ended_at.or(Some(s.started_at)),
        accepted: s
            .handoff
            .as_ref()
            .map(|h| h.accepted.trim().to_lowercase())
            .filter(|a| !a.is_empty()),
        last: one_line(&last, 400),
    }
}

/// The owner's questions, with their raw bodies; a missing file has none.
fn questions(p: &ProjectHandle, cfg: &Config) -> Vec<Question> {
    let Ok(text) = std::fs::read_to_string(project_path(p, &p.config.paths.questions)) else {
        return Vec::new();
    };
    let loc = &cfg.locale;
    let mut qs: Vec<Question> = caster_formats::questions::parse(&text, loc)
        .into_iter()
        .map(|q| {
            let body = caster_formats::questions::question_body(&text, q.n).unwrap_or_default();
            let slots = caster_formats::questions::answer_slots(&body, loc);
            let (open, total) = if slots.is_empty() {
                (usize::from(q.is_open()), 1)
            } else {
                (slots.iter().filter(|s| s.trim().is_empty()).count(), slots.len())
            };
            Question {
                number: q.n.to_string(),
                title: q.title,
                open,
                total,
                body,
            }
        })
        .collect();
    qs.sort_by_key(|q| q.number.parse::<u32>().unwrap_or(0));
    qs
}

// CR: caster-state::paths::git_env — the git environment of a context (architecture §17), private to caster-state;
// this copy follows the same rule, so the cockpit's git calls are hermetic wherever caster-state's are.
/// The variables a git child gets from the captured environment: every `GIT_*` variable and the ones git reads its
/// user-level files and locale from; the redirecting variables the captured environment lacks are removed.
fn git_env(env: &EnvFacts) -> GitEnv {
    const PASS: &[&str] = &["HOME", "XDG_CONFIG_HOME", "LC_ALL"];
    const REDIRECTS: &[&str] = &[
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_PREFIX",
        "GIT_CEILING_DIRECTORIES",
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_QUARANTINE_PATH",
    ];
    let set: Vec<(String, String)> = env
        .vars
        .iter()
        .filter(|(k, _)| k.starts_with("GIT_") || PASS.iter().any(|p| p.eq_ignore_ascii_case(k)))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let remove: Vec<&str> = REDIRECTS.iter().copied().filter(|k| env.get(k).is_none()).collect();
    GitEnv::new(set, remove)
}

// CR: caster-state::paths::integration_dir — the integration worktree's directory (architecture §4.1), private to
// caster-state; this copy follows the same rule.
/// `git.integration_worktree` when set (relative to the main root), else the main checkout.
fn integration_dir(p: &ProjectHandle) -> PathBuf {
    let w = p.config.git.integration_worktree.trim();
    if w.is_empty() {
        return p.main_root.clone();
    }
    let path = PathBuf::from(w);
    if path.is_absolute() {
        path
    } else {
        p.main_root.join(path)
    }
}

// CR: caster-state::paths::project_path — a configured project path (`@ops/<rest>` in the ops dir), private to
// caster-state; this copy follows the same rule.
/// A configured project path: `@ops/<rest>` lives in the ops dir, anything else in the integration worktree.
fn project_path(p: &ProjectHandle, rel: &str) -> PathBuf {
    let rel = rel.trim();
    let (base, rest) = match rel.strip_prefix("@ops/") {
        Some(rest) => (p.ops_dir.clone(), rest),
        None => (integration_dir(p), rel),
    };
    rest.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .fold(base, |acc, s| acc.join(s))
}

// CR: caster-state::paths::quota_dir — the quota cache and history directory (architecture §5), private to
// caster-state; this copy follows the same rule.
/// `<data_local_dir>/caster/quota`, or `<ops.root>/.quota` with a configured `ops.root`.
fn quota_dir(user: &UserConfig) -> PathBuf {
    let root = caster_core::config::ops_root(user);
    if user.ops.root.trim().is_empty() {
        match root.parent() {
            Some(parent) => parent.join("quota"),
            None => root.join(".quota"),
        }
    } else {
        root.join(".quota")
    }
}

/// `caster.status/1` now, as `caster status --full --json` gives it in its envelope's `data` (`--json`).
pub fn status_json(ctx: &Ctx) -> Result<String, CasterError> {
    let s = caster_state::snapshot(ctx, Detail::Full)?;
    serde_json::to_string_pretty(&s)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the status snapshot does not serialise"))
}

/// One snapshot now (the non-interactive modes): `caster_state::snapshot` (quotas read when their cache is old)
/// and one round of the extras.
pub fn snapshot_once(ctx: &Ctx, cfg: &Config) -> Snapshot {
    match caster_state::snapshot(ctx, Detail::Full) {
        Ok(status) => Extras::default().round(ctx, cfg, status),
        Err(e) => {
            let mut status = StatusSnapshot::default();
            status.errors.push(format!("state: {}", e.message));
            Extras::default().round(ctx, cfg, status)
        }
    }
}

/// Starts the collectors: caster-state's (with its quota thread) and the cockpit's own, which adds the extras to
/// each state snapshot. Snapshots arrive on the returned receiver; commands force a round.
pub fn spawn(factory: CtxFactory, cfg: Config) -> (Receiver<Snapshot>, Sender<Command>) {
    let (status_rx, state_cmd) = caster_state::Collector::new(factory.clone()).spawn();
    let (snap_tx, snap_rx) = channel();
    let (cmd_tx, cmd_rx) = channel::<Command>();
    std::thread::spawn(move || {
        let mut extras = Extras::default();
        loop {
            loop {
                match cmd_rx.try_recv() {
                    Ok(c) => {
                        if c == Command::Refresh {
                            extras.forget();
                        }
                        let _ = state_cmd.send(c);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            match status_rx.recv_timeout(POLL) {
                Ok(status) => {
                    let snap = match factory() {
                        Ok(ctx) => extras.round(&ctx, &cfg, status),
                        Err(e) => {
                            let mut s = Snapshot {
                                taken: Some(Utc::now()),
                                ..Snapshot::default()
                            };
                            s.errors.push(format!("context: {}", e.message));
                            s
                        }
                    };
                    if snap_tx.send(snap).is_err() {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    (snap_rx, cmd_tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::derive::Cockpit;
    use caster_contracts::economy::{Usage, Window};
    use caster_contracts::exec::Handoff;
    use caster_contracts::state::ExecutorSummary;
    use caster_core::config::Project;
    use caster_op::fakes::FakeQuota;
    use caster_op::{Capabilities, ConfigSource, fakes};
    use caster_testkit::FixtureRepo;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    /// A fixture config with the legacy question markers.
    const CONFIG: &str = "schema = 1\n\n[project]\nid = \"fixture\"\nname = \"Fixture\"\nowner_language = \"legacy\"\n\n\
                          [gate]\nverify = \"echo verify\"\n";

    /// A context on the fixture: its hermetic git environment, every capability, a Claude home and an ops dir
    /// under the fixture's scratch dir, and a CLI name that resolves to nothing (no real `claude` runs).
    fn ctx_of(repo: &FixtureRepo) -> Ctx {
        let mut ctx = fakes::ctx(repo.root());
        let vars: BTreeMap<String, String> = repo
            .git_env()
            .vars()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        ctx.env = EnvFacts::from_vars(vars, false, false);
        ctx.caps = Capabilities::all();
        ctx.user.ops.root = repo.scratch().join("ops-root").to_string_lossy().into_owned();
        ctx.user.claude.cli = "caster-test-no-such-cli".into();
        ctx.claude_home = Some(repo.scratch().join("claude"));
        let p = Project::load(&repo.root().join("caster.toml")).expect("the fixture config loads");
        ctx.project = Some(ProjectHandle::new(
            p.cfg,
            ConfigSource::MainRoot,
            p.root,
            p.main_root,
            repo.scratch().join("ops"),
        ));
        ctx
    }

    /// The state collector's snapshot of a context.
    fn status_of(ctx: &Ctx) -> StatusSnapshot {
        let c = ctx.clone();
        caster_state::Collector::new(Arc::new(move || Ok(c.clone()))).snapshot()
    }

    /// The settings of a context, reading every fixture commit (their dates are fixed in the past).
    fn cfg_of(ctx: &Ctx) -> Config {
        let mut cfg = Config::from_ctx(ctx);
        cfg.plan_days = 100_000;
        cfg
    }

    fn work() -> FixtureRepo {
        FixtureRepo::new("main")
            .config(CONFIG)
            .plan("G1", &["G1-S1", "G1-S2", "G1-S3"])
            .brief("G1-S1")
            .lane("G1-S1", &[("src/a.txt", "a\n")])
            .merge("G1-S1")
            .push()
            .brief("G1-S2")
    }

    #[test]
    fn cockpit_round_builds_slices_and_steps_from_state() {
        let repo = work();
        let ctx = ctx_of(&repo);
        let cfg = cfg_of(&ctx);
        let snap = Extras::default().round(&ctx, &cfg, status_of(&ctx));

        let s1 = snap.slices.iter().find(|s| s.id == "G1-S1").expect("G1-S1 is a slice");
        assert_eq!(s1.stage, Stage::Pushed, "{:?}", snap.status.slices);
        let merge = s1.merge.as_ref().expect("the merge commit is its merge step");
        assert_eq!(merge.sha.len(), 7);
        assert!(s1.brief.is_some(), "the brief commit is its brief step");
        assert_eq!(
            s1.who,
            caster_testkit::LANE_EXECUTOR,
            "the merge subject names who built it"
        );
        let s2 = snap.slices.iter().find(|s| s.id == "G1-S2").expect("G1-S2 is a slice");
        assert_eq!(s2.stage, Stage::Briefed);
        assert!(s2.brief.is_some() && s2.merge.is_none() && s2.lane.is_none());
        assert_eq!(s2.who, "", "no lane yet");
        assert!(
            snap.slices.iter().all(|s| s.id != "G1-S3"),
            "a planned slice is not a slice"
        );
        assert_eq!(snap.planned, [("G1-S3".to_string(), "Fixture slice G1-S3".to_string())]);
        assert!(snap.known_ids.iter().any(|x| x == "G1-S1"));

        let i = snap.integration.as_ref().expect("the integration branch");
        assert_eq!(i.branch, "main");
        assert_eq!(i.ahead, 1, "the second brief is not pushed");
        assert!(!i.recent[0].pushed && i.recent[1].pushed);
        assert_eq!(i.head, i.recent[0].sha);
        assert!(i.subject.contains("G1-S2"), "{}", i.subject);
        assert!(snap.orchestrator.is_none());
        assert!(
            snap.errors.iter().any(|e| e.contains("no session")),
            "{:?}",
            snap.errors
        );

        let cock = Cockpit::build(&snap, &cfg);
        let s3 = cock.tile("G1-S3").expect("the planned tile");
        assert!(s3.is_planned());
        assert_eq!(s3.name, "Fixture slice G1-S3", "a plan entry is named by its title");
        assert!(s3.planned.as_ref().is_some_and(|p| p.in_plan()));
        assert_eq!(cock.tile("G1-S1").map(|t| t.short()), Some("S1"));
    }

    #[test]
    fn cockpit_round_finds_the_orchestrator_and_its_feed() {
        let repo = work();
        let ctx = ctx_of(&repo);
        let home = repo.scratch().join("claude");
        let job = home.join("jobs").join("0f3c9a1d");
        std::fs::create_dir_all(&job).unwrap();
        let state = serde_json::json!({
            "state": "blocked", "name": "lead", "sessionId": "sess-1", "daemonShort": "0f3c9a1d",
            "cwd": repo.root().to_string_lossy(), "needs": "reply go to resume",
            "updatedAt": Utc::now().to_rfc3339(),
        });
        std::fs::write(job.join("state.json"), state.to_string()).unwrap();
        let other = home.join("jobs").join("9e8d7c6b");
        std::fs::create_dir_all(&other).unwrap();
        let elsewhere = serde_json::json!({
            "state": "working", "name": "other", "sessionId": "sess-2", "daemonShort": "9e8d7c6b",
            "cwd": repo.scratch().join("elsewhere").to_string_lossy(), "updatedAt": Utc::now().to_rfc3339(),
        });
        std::fs::write(other.join("state.json"), elsewhere.to_string()).unwrap();
        let project = home.join("projects").join("repo");
        std::fs::create_dir_all(&project).unwrap();
        let lines = [
            r#"{"type":"user","uuid":"u1","timestamp":"2026-11-01T11:00:00Z","message":{"role":"user","content":"Brief G1-S2 next."}}"#,
            r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","timestamp":"2026-11-01T11:00:10Z","message":{"id":"m1","model":"claude-opus-5-5","content":[{"type":"text","text":"Writing the G1-S2 brief."}]}}"#,
        ];
        std::fs::write(project.join("sess-1.jsonl"), lines.join("\n") + "\n").unwrap();

        let cfg = cfg_of(&ctx);
        let snap = Extras::default().round(&ctx, &cfg, status_of(&ctx));
        let o = snap
            .orchestrator
            .as_ref()
            .expect("the session working in the repository");
        assert_eq!(o.job.short, "0f3c9a1d", "auto picks the session in the repository");
        assert!(o.job.needs_input());
        assert!(
            o.feed
                .iter()
                .any(|f| f.kind == crate::model::Feed::You && f.text.contains("G1-S2"))
        );
        assert!(o.feed.iter().any(|f| f.kind == crate::model::Feed::Said));
        assert_eq!(o.model, "claude-opus-5-5");
        assert!(
            !snap.errors.iter().any(|e| e.contains("no session")),
            "{:?}",
            snap.errors
        );

        let mut by_name = cfg.clone();
        by_name.orchestrator = "other".into();
        let snap = Extras::default().round(&ctx, &by_name, status_of(&ctx));
        assert_eq!(
            snap.orchestrator.map(|o| o.job.short),
            Some("9e8d7c6b".to_string()),
            "by name"
        );
    }

    #[test]
    fn cockpit_round_reads_the_questions_file() {
        let repo = work();
        let ctx = ctx_of(&repo);
        let ops = repo.scratch().join("ops");
        std::fs::create_dir_all(&ops).unwrap();
        std::fs::write(
            ops.join("questions.md"),
            "# Perguntas\n\n## 21. Limite de taxa — 10-31\n\n1. (recomendo) Fila\n2. Corte\n\nResposta:\n\n## 22. Esboço\n0. OK?  Resposta:\n1. Ordem?  Resposta: sim\n\n## 20. Cache\nResposta: só a janela\n",
        )
        .unwrap();
        let cfg = cfg_of(&ctx);
        let snap = Extras::default().round(&ctx, &cfg, status_of(&ctx));
        let got: Vec<(&str, usize, usize)> = snap
            .questions
            .iter()
            .map(|q| (q.number.as_str(), q.open, q.total))
            .collect();
        assert_eq!(got, [("20", 0, 1), ("21", 1, 1), ("22", 1, 2)]);
        let state: Vec<u32> = snap.status.questions.iter().map(|q| q.n).collect();
        assert_eq!(
            state,
            [20, 21, 22],
            "caster-state reads the same file (the CR copy of project_path)"
        );
        let q21 = &snap.questions[1];
        assert!(q21.body.contains("(recomendo) Fila"), "{}", q21.body);
        let cock = Cockpit::build(&snap, &cfg);
        let v = cock.question(21).expect("question 21");
        assert_eq!(v.title, "Limite de taxa");
        assert_eq!(v.date.as_deref(), Some("10-31"));
        assert!(v.has_defaults(), "the recommendation is its default");
    }

    #[test]
    fn cockpit_json_is_the_status_contract() {
        let repo = work();
        let ctx = ctx_of(&repo);
        let ours: serde_json::Value = serde_json::from_str(&status_json(&ctx).unwrap()).unwrap();
        let mut input = caster_contracts::input::StatusInput::default();
        input.full = true;
        let op = <caster_state::StatusOp as caster_op::Op>::run(&ctx, input).expect("caster status --full");
        assert_eq!(
            ours,
            serde_json::to_value(op).unwrap(),
            "the same caster.status/1 as caster status --full"
        );
        let back: StatusSnapshot = serde_json::from_value(ours).unwrap();
        assert!(back.slices.iter().any(|s| s.id == "G1-S1"));
        let mut broken = ctx.clone();
        broken.project = None;
        assert!(
            status_json(&broken).is_err(),
            "no project, no snapshot: an error, not an empty one"
        );
    }

    #[test]
    fn cockpit_reads_when_questions_were_added() {
        let repo = work();
        let ctx = ctx_of(&repo);
        let ops = ctx.project.as_ref().unwrap().ops_dir.clone();
        let ledger = caster_io::ledger::Ledger::open(&ops).unwrap();
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let added = |n: u32| {
            let mut a = caster_contracts::ledger::AskAdded::default();
            a.n = n;
            Event::AskAdded(a)
        };
        let src = caster_contracts::ledger::Source::cockpit();
        ledger
            .append_at(at("2026-11-01T10:00:00Z"), added(3), src.clone())
            .unwrap();
        let mut extras = Extras::default();
        let cfg = cfg_of(&ctx);
        let snap = extras.round(&ctx, &cfg, status_of(&ctx));
        assert_eq!(snap.asked.get(&3), Some(&at("2026-11-01T10:00:00Z")));
        ledger.append_at(at("2026-11-01T11:00:00Z"), added(4), src).unwrap();
        let snap = extras.round(&ctx, &cfg, status_of(&ctx));
        assert_eq!(snap.asked.len(), 2, "read on from where it stopped");
        assert_eq!(snap.asked.get(&4), Some(&at("2026-11-01T11:00:00Z")));
    }

    #[test]
    fn executor_runs_come_from_the_card_and_the_summaries() {
        let now = Utc::now();
        let mut status = StatusSnapshot::default();
        let mut busy = ExecutorSummary::default();
        busy.name = "exec".into();
        busy.running = Some("G1-S4".into());
        status.card.executors = vec![busy];
        let summary = |id: &str, ended: DateTime<Utc>, accepted: &str| {
            let mut s = RunSummary::default();
            s.executor = "exec".into();
            s.id = id.into();
            s.started_at = ended - Duration::minutes(40);
            s.ended_at = Some(ended);
            s.exit = Some(0);
            s.last_message = "# hand-off\n\n- branch: `x`\n- accepted: yes\n".into();
            let mut h = Handoff::default();
            h.accepted = accepted.into();
            s.handoff = Some(h);
            s
        };
        status.runs = vec![
            summary("G1-S2", now - Duration::hours(1), "Yes"),
            summary("G1-S4", now - Duration::hours(2), "no"),
            summary("G1-S1", now - Duration::days(9), "yes"),
        ];
        let r = runs(&status, now - Duration::days(3));
        let got: Vec<(&str, bool)> = r.iter().map(|x| (x.slice.as_str(), x.running)).collect();
        assert_eq!(
            got,
            [("G1-S4", true), ("G1-S2", false)],
            "running first; old and replaced runs drop out"
        );
        assert!(r[1].accepted());
        assert_eq!(r[1].accepted.as_deref(), Some("yes"));
        assert_eq!(r[1].wall_s, Some(2400.0));
        assert!(!r[1].last.contains("hand-off"), "headings are dropped: {}", r[1].last);
        assert!(r[1].last.contains("accepted: yes"));
    }

    #[test]
    fn project_paths_follow_the_ops_prefix() {
        let mut cfg = caster_contracts::config::ProjectConfig::default();
        cfg.project.id = "p".into();
        cfg.git.integration_worktree = "../integ".into();
        let h = ProjectHandle::new(
            cfg,
            ConfigSource::MainRoot,
            PathBuf::from("/r"),
            PathBuf::from("/r"),
            PathBuf::from("/ops/p"),
        );
        assert_eq!(
            project_path(&h, "@ops/questions.md"),
            Path::new("/ops/p").join("questions.md")
        );
        assert_eq!(
            project_path(&h, "docs/plan.toml"),
            Path::new("/r").join("..").join("integ").join("docs").join("plan.toml")
        );
        let mut user = UserConfig::default();
        assert!(quota_dir(&user).ends_with(Path::new("caster").join("quota")));
        user.ops.root = "/data/ops".into();
        assert_eq!(quota_dir(&user), Path::new("/data/ops").join(".quota"));
    }

    /// Guards the CR copy of `quota_dir`: the history the cockpit reads is the one caster-state's quota read wrote.
    #[test]
    fn cockpit_quota_history_reads_where_state_writes() {
        let repo = work();
        let mut ctx = ctx_of(&repo);
        let mut w = Window::default();
        w.label = "5h".into();
        w.used = 42.0;
        let mut u = Usage::default();
        u.provider = "claude".into();
        u.windows = vec![w];
        u.read_at = ctx.now();
        let q = Arc::new(FakeQuota::new("claude", u));
        ctx.providers.quotas = vec![q.clone()];
        let status = caster_state::snapshot(&ctx, Detail::Full).expect("the fixture's state");
        assert_eq!(
            q.reads(),
            1,
            "nothing cached yet: caster-state reads the quota and stores it"
        );
        let snap = Extras::default().round(&ctx, &cfg_of(&ctx), status);
        assert!(
            snap.claude
                .as_ref()
                .is_some_and(|c| (c.windows[0].used - 42.0).abs() < 1e-9),
            "{:?}",
            snap.claude
        );
        assert!(
            snap.history
                .iter()
                .any(|p| p.source == "claude" && p.windows == [("5h".to_string(), 42.0)]),
            "the cockpit's quota dir is caster-state's: {:?}",
            snap.history
        );
    }
}
