//! Builds snapshots. Local sources (files, git) every `refresh_secs`; quotas every `quota_secs` on their own thread
//! so a slow network never stalls a refresh.

use crate::config::Config;
use crate::model::{AgentStatus, Integration, Orchestrator, QuotaPoint, Snapshot, Usage};
use crate::sources::orchestrator::{self, TranscriptReader};
use crate::sources::{agents::AgentReader, git, jobs, kimi_runs, mtime, pipeline, questions, quota, studies};
use chrono::{DateTime, Duration, Utc};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration as Wait, Instant, SystemTime};

/// Git is asked again at least this often, even when none of its watched files changed.
const GIT_FULL: Wait = Wait::from_secs(60);
/// The integration worktree's changed files are counted this often (editing a file changes no git file).
const GIT_DIRTY: Wait = Wait::from_secs(10);

/// The git answers kept between refreshes. A refresh asks git again only when one of the watched git files changed
/// (HEAD, the index, the branch refs), or a minute went by; the dirty count has its own slower clock.
#[derive(Default)]
struct GitCache {
    watched: Vec<PathBuf>,
    stamp: Vec<Option<SystemTime>>,
    at: Option<Instant>,
    dirty_at: Option<Instant>,
    integration: Option<Result<Integration, String>>,
    dirty: u32,
    lane_refs: Vec<git::Ref>,
    kimi_refs: Vec<git::Ref>,
}

impl GitCache {
    fn refresh(&mut self, cfg: &Config) {
        let full_due = self.at.is_none_or(|t| t.elapsed() >= GIT_FULL);
        if self.watched.is_empty() && full_due {
            self.watched = git::watched(
                &cfg.repo(),
                &cfg.integration_worktree(),
                &cfg.integration_branch,
                &cfg.kimi_clone(),
            );
        }
        let stamp = git::stamp(&self.watched);
        let changed = self.watched.is_empty() || stamp != self.stamp;
        if changed || full_due {
            let repo = cfg.repo();
            self.integration = Some(
                git::integration(&repo, &cfg.integration_branch, cfg.plan_days.max(cfg.recent_days))
                    .map_err(|e| e.to_string()),
            );
            self.lane_refs = git::refs(&repo, "refs/heads/worktree-agent-*");
            self.kimi_refs = git::refs(&cfg.kimi_clone(), "refs/heads/kimi/");
            self.stamp = stamp;
            self.at = Some(Instant::now());
        }
        if changed || full_due || self.dirty_at.is_none_or(|t| t.elapsed() >= GIT_DIRTY) {
            self.dirty = git::dirty(&cfg.integration_worktree());
            self.dirty_at = Some(Instant::now());
        }
    }

    fn forget(&mut self) {
        self.at = None;
    }
}

#[derive(Default, Clone)]
pub struct Quotas {
    pub claude: Option<Usage>,
    pub kimi: Option<Usage>,
}

pub struct Collector {
    cfg: Config,
    agents: AgentReader,
    transcript: TranscriptReader,
    studies: studies::StudyReader,
    git: GitCache,
    /// The quota history and the history file's mtime when it was read.
    history: (Option<DateTime<Utc>>, Vec<QuotaPoint>),
    quotas: Arc<Mutex<Quotas>>,
}

impl Collector {
    pub fn new(cfg: Config) -> Self {
        let cache = quota::Cache::new(Config::data_dir());
        let quotas = Quotas {
            claude: cache.load("claude"),
            kimi: cache.load("kimi"),
        };
        Self {
            cfg,
            agents: AgentReader::default(),
            transcript: TranscriptReader::default(),
            studies: studies::StudyReader::default(),
            git: GitCache::default(),
            history: (None, vec![]),
            quotas: Arc::new(Mutex::new(quotas)),
        }
    }

    /// Fetches both quotas now (blocking).
    pub fn fetch_quotas(cfg: &Config, into: &Mutex<Quotas>) {
        let cache = quota::Cache::new(Config::data_dir());
        let claude = quota::read_or_cached(quota::claude(&cfg.claude_home()), &cache, "claude");
        let kimi = quota::read_or_cached(quota::kimi(&cfg.kimi_home()), &cache, "kimi");
        if let Ok(mut q) = into.lock() {
            *q = Quotas { claude, kimi };
        }
    }

    pub fn snapshot(&mut self) -> Snapshot {
        let cfg = &self.cfg;
        let mut errors = Vec::new();
        let repo = cfg.repo();
        // Agents, jobs and feeds look back `recent_days`; the work (slices, stage counts, the map) looks back the
        // plan horizon, so finished work keeps counting as done.
        let horizon = cfg.plan_horizon(Utc::now());

        // Only the orchestrator matters: its job (the newest live one with its name) and the subagents of every
        // session that carried its name in the window, so a restarted orchestrator keeps its lanes in the pipeline.
        let jobs: Vec<_> = jobs::read(&cfg.claude_home(), cfg.recent_days)
            .into_iter()
            .filter(|j| orchestrator::is_orchestrator(j, &cfg.orchestrator))
            .collect();
        let mut agents = self.agents.read(&cfg.claude_home(), &jobs, cfg.recent_days);
        let orchestrator = orchestrator::pick(&jobs, &cfg.orchestrator).map(|job| {
            let p = self.transcript.read(&cfg.claude_home(), &job.session_id);
            // A subagent the orchestrator stopped never marks itself finished; its end notification says so.
            for a in agents.iter_mut().filter(|a| a.job == job.short) {
                if a.status != AgentStatus::Done && orchestrator::has_ended(&p.ended, &a.id, a.last) {
                    a.status = AgentStatus::Done;
                }
            }
            Orchestrator {
                job: job.clone(),
                feed: p.feed,
                talk: p.talk,
                recap: p.recap,
                recap_at: p.recap_at,
                model: p.model,
                context: p.context,
                last: p.last,
                turn_since: p.turn_since,
                working: agents
                    .iter()
                    .filter(|a| a.job == job.short && a.status == AgentStatus::Running)
                    .cloned()
                    .collect(),
            }
        });
        if orchestrator.is_none() {
            errors.push(format!("no background job named {:?}", cfg.orchestrator));
        }
        let data = Config::data_dir();
        let stamp = mtime(&data.join("quota-history.jsonl"));
        if stamp != self.history.0 {
            self.history = (stamp, quota::history(&data, Utc::now() - Duration::days(8)));
        }
        let kimi_runs = kimi_runs::read(&cfg.kimi_clone(), cfg.recent_days);

        self.git.refresh(cfg);
        let integration = match &self.git.integration {
            Some(Ok(i)) => Some(Integration {
                dirty: self.git.dirty,
                ..i.clone()
            }),
            Some(Err(e)) => {
                errors.push(format!("git: {e}"));
                None
            }
            None => None,
        };
        let (lane_refs, kimi_refs) = (&self.git.lane_refs, &self.git.kimi_refs);
        let reviews = pipeline::review_files(&cfg.ops_dir());
        let slices = pipeline::build(&pipeline::Inputs {
            integration: integration.as_ref().map(|i| i.recent.as_slice()).unwrap_or(&[]),
            lane_refs,
            kimi_refs,
            reviews: &reviews,
            agents: &agents,
            kimi_runs: &kimi_runs,
            cutoff: horizon,
        });
        let questions = match std::fs::read_to_string(cfg.questions_path()) {
            Ok(t) => questions::parse(&t),
            Err(_) => {
                errors.push(format!("questions: {} not found", cfg.questions_path().display()));
                vec![]
            }
        };
        let head = integration.as_ref().map(|i| i.head.as_str()).unwrap_or("");
        let studies = self.studies.read(&repo, &cfg.integration_branch, head, cfg.plan_days);
        // The IDs known over the plan horizon come from the same integration log the slices do.
        let known_ids = studies::known_ids(
            integration
                .iter()
                .flat_map(|i| i.recent.iter().map(|c| c.subject.as_str())),
        );
        let q = self.quotas.lock().map(|q| q.clone()).unwrap_or_default();
        Snapshot {
            taken: Some(Utc::now()),
            claude: q.claude,
            kimi: q.kimi,
            history: self.history.1.clone(),
            integration,
            orchestrator,
            agents,
            kimi_runs,
            slices,
            questions,
            studies,
            known_ids,
            errors,
        }
    }
}

pub enum Command {
    Refresh,
    RefreshQuotas,
}

/// Starts the collector thread: snapshots arrive on the returned receiver; send commands to force a round.
pub fn spawn(cfg: Config) -> (Receiver<Snapshot>, Sender<Command>) {
    let (snap_tx, snap_rx) = channel();
    let (cmd_tx, cmd_rx) = channel::<Command>();
    std::thread::spawn(move || {
        let mut c = Collector::new(cfg.clone());
        let quotas = c.quotas.clone();
        let quota_cfg = cfg.clone();
        let (quota_tx, quota_rx) = channel::<()>();
        std::thread::spawn(move || {
            loop {
                Collector::fetch_quotas(&quota_cfg, &quotas);
                // Wait for the period or a forced refresh.
                let _ = quota_rx.recv_timeout(std::time::Duration::from_secs(quota_cfg.quota_secs.max(60)));
            }
        });
        let period = std::time::Duration::from_secs(cfg.refresh_secs.max(1));
        loop {
            let started = Instant::now();
            if snap_tx.send(c.snapshot()).is_err() {
                return;
            }
            match cmd_rx.recv_timeout(period.saturating_sub(started.elapsed())) {
                Ok(Command::RefreshQuotas) => {
                    let _ = quota_tx.send(());
                }
                Ok(Command::Refresh) => c.git.forget(),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    (snap_rx, cmd_tx)
}
