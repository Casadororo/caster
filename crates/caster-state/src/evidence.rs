//! Gathering the evidence of a project (architecture §3.3): git, the ledger, the plan, briefs, reviews, executor
//! runs, recorded lanes, sessions and the gate log, read once. A source that fails adds a line to
//! `Evidence::errors` and the rest is still read, so one broken file never hides the whole state.

use crate::Evidence;
use crate::paths::{git_env, host, integration_dir, join_rel, project_path};
use crate::studies::StudyReader;
use caster_contracts::CasterError;
use caster_contracts::exec::{RunLock, RunSummary};
use caster_contracts::flow::GateRecord;
use caster_contracts::review::Review;
use caster_contracts::state::{Integration, LaneInfo, LaneList};
use caster_core::ids::IdGrammar;
use caster_io::gitx::{Git, MergeTreeOutcome, RefInfo, Stamp};
use caster_io::ledger::{Filter, Ledger};
use caster_op::Ctx;
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The empty tree of a SHA-1 repository.
const EMPTY_TREE_SHA1: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// The empty tree of a SHA-256 repository.
const EMPTY_TREE_SHA256: &str = "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321";
/// The most lane and executor refs whose own commits are read (newest first); the rest count by their tip only.
const MAX_LANE_LOGS: usize = 64;

/// One executor run as its files in `<ops>/runs/<executor>/` show it (architecture §12.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunEvidence {
    pub executor: String,
    pub id: String,
    /// `<ID>.lock`, while a run holds it.
    pub lock: Option<RunLock>,
    /// The lock's process is alive (or lives on another host, so it cannot be checked).
    pub alive: bool,
    /// `<ID>.summary.json`.
    pub summary: Option<RunSummary>,
    /// When `<ID>.jsonl` last grew.
    pub stream_at: Option<DateTime<Utc>>,
}

impl RunEvidence {
    /// A run is active while its lock is held by a live process and no summary newer than the lock exists.
    pub fn active(&self) -> bool {
        self.lock.is_some() && self.alive && !self.finished_after_lock()
    }

    /// The lock's process is gone and no summary was written for it (flag `run_dead`).
    pub fn dead(&self) -> bool {
        self.lock.is_some() && !self.alive && !self.finished_after_lock()
    }

    /// A summary exists for this lock (or for a run with no lock left).
    pub fn finished_after_lock(&self) -> bool {
        match (&self.lock, &self.summary) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(l), Some(s)) => s.started_at >= l.started_at,
        }
    }
}

/// Mutable readers kept between collection rounds (the collector keeps one; a single call uses a fresh one).
#[derive(Debug, Default)]
pub(crate) struct Readers {
    pub studies: StudyReader,
}

/// Gathers the evidence of the context's project.
pub(crate) fn gather_with(ctx: &Ctx, readers: &mut Readers) -> Result<Evidence, CasterError> {
    let p = ctx.project()?;
    let cfg = &p.config;
    let g = IdGrammar::from_cfg(&cfg.ids)?;
    let mut e = Evidence {
        config: cfg.clone(),
        ..Evidence::default()
    };
    let branch = cfg.git.integration_branch.clone();
    let remote = cfg.git.remote.clone();
    let idir = integration_dir(p);
    let mut errors: Vec<String> = Vec::new();

    let git = match Git::open_with(&idir, git_env(&ctx.env)) {
        Ok(g) => Some(g),
        Err(err) => {
            errors.push(format!("git: {}", err.message));
            None
        }
    };
    e.integration = Integration::default();
    e.integration.branch = branch.clone();

    if let Some(git) = &git {
        read_git(git, &g, &branch, &remote, cfg, &mut e, &mut errors);
        if cfg.ids.legacy_studies {
            let days = i64::from(ctx.user.cockpit.plan_days.max(1));
            let head = e.integration.head.clone();
            e.studies = readers.studies.read(Some(git), &branch, &head, days);
        }
        e.stamp = Stamp(Git::stamp(&git.watched(&[branch.as_str()])).0);
    }

    // The ledger.
    match Ledger::open(&p.ops_dir).and_then(|l| l.read(&Filter::default())) {
        Ok(lines) => e.ledger = lines,
        Err(err) => errors.push(format!("ledger: {}", err.message)),
    }

    // The plan: the integration worktree's file, else the integration branch's copy.
    let plan_file = project_path(p, &cfg.paths.plan);
    let plan_text = match std::fs::read_to_string(&plan_file) {
        Ok(t) => Some(t),
        Err(_) => git.as_ref().and_then(|g| {
            g.show_file(&format!("refs/heads/{branch}"), &cfg.paths.plan)
                .ok()
                .flatten()
        }),
    };
    if let Some(text) = plan_text {
        match caster_formats::plan::parse(&text) {
            Ok(plan) => e.plan = Some(plan),
            Err(err) => errors.push(format!("plan: {}: {err}", cfg.paths.plan)),
        }
    }

    e.reviews = read_reviews(&p.ops_dir.join("reviews"));
    e.runs = read_runs(&p.ops_dir.join("runs"), &host(&ctx.env));
    e.lanes = read_lanes(&p.ops_dir.join("lanes.json"));

    // Sessions and their subagents, when this invocation may read Claude Code data.
    if ctx.caps.read_claude_data {
        match ctx.providers.sessions.sessions(false) {
            Ok(sessions) => e.sessions = sessions,
            Err(err) => errors.push(format!("sessions: {}", err.message)),
        }
        let roots: Vec<PathBuf> = std::iter::once(p.main_root.clone())
            .chain(e.worktrees.iter().map(|w| w.path.clone()))
            .collect();
        for s in e.sessions.iter().filter(|s| s.live && in_repo(&s.cwd, &roots)) {
            match ctx.providers.sessions.subagents(&s.session_id) {
                Ok(subs) => e.subagents.extend(subs),
                Err(err) => errors.push(format!("subagents: {}", err.message)),
            }
        }
        for a in &e.subagents {
            if let Some(t) = a.transcript.as_deref().filter(|t| !t.is_empty())
                && let Some(idle) = ctx.providers.transcripts.idle_minutes(Path::new(t))
            {
                e.idle.insert(a.agent_id.clone(), idle);
            }
        }
    }

    e.errors = errors;
    Ok(e)
}

/// Whether a session's working directory lies in this repository or one of its worktrees.
fn in_repo(cwd: &str, roots: &[PathBuf]) -> bool {
    let cwd = cwd.trim();
    !cwd.is_empty() && roots.iter().any(|r| caster_op::is_within(Path::new(cwd), r))
}

/// Everything read from git: the integration branch, its commits that name an ID, the remote, the lane and
/// executor refs with their own commits, the worktrees, the brief files, the lane heads' trees and the gate log.
fn read_git(
    git: &Git,
    g: &IdGrammar,
    branch: &str,
    remote: &str,
    cfg: &caster_contracts::config::ProjectConfig,
    e: &mut Evidence,
    errors: &mut Vec<String>,
) {
    let local = format!("refs/heads/{branch}");
    match git.integration(branch, remote, 0) {
        Ok(i) => e.integration = i,
        Err(err) => errors.push(format!("git: {}", err.message)),
    }
    let have_branch = !e.integration.head.is_empty();
    if have_branch {
        match git.log(&local, Some(&g.to_ere()), None) {
            Ok(c) => e.commits = c,
            Err(err) => errors.push(format!("git log: {}", err.message)),
        }
    }

    // The remote: which integration commits are not on it yet.
    let tracking = format!("refs/remotes/{remote}/{branch}");
    e.remote_known = git
        .refs(&tracking)
        .map(|r| r.iter().any(|x| x.name == tracking))
        .unwrap_or(false);
    if have_branch {
        if !e.remote_known {
            e.unpushed = e.commits.iter().map(|c| c.sha.clone()).collect();
        } else if e.integration.ahead > 0 {
            match git.log(&format!("{tracking}..{local}"), None, None) {
                Ok(c) => e.unpushed = c.into_iter().map(|c| c.sha).collect(),
                Err(err) => errors.push(format!("git log: {}", err.message)),
            }
        }
    }

    // Lane branches by `git.lane_branch_globs`, then executor refs.
    let mut refs: Vec<RefInfo> = Vec::new();
    for glob in &cfg.git.lane_branch_globs {
        let pattern = format!("refs/heads/{}", glob.glob.trim());
        match git.refs(&pattern) {
            Ok(r) => refs.extend(r),
            Err(err) => errors.push(format!("git refs: {}", err.message)),
        }
    }
    match git.refs("refs/caster") {
        Ok(r) => refs.extend(r.into_iter().filter(|r| r.name.starts_with("refs/caster/"))),
        Err(err) => errors.push(format!("git refs: {}", err.message)),
    }
    let mut seen = BTreeSet::new();
    refs.retain(|r| seen.insert(r.name.clone()));
    refs.sort_by(|a, b| b.when.cmp(&a.when).then(a.name.cmp(&b.name)));
    if have_branch {
        for r in refs.iter().take(MAX_LANE_LOGS) {
            match git.log(&format!("{local}..{}", r.name), None, None) {
                Ok(c) => {
                    e.lane_commits.insert(r.name.clone(), c);
                }
                Err(err) => errors.push(format!("git log {}: {}", r.name, err.message)),
            }
        }
    }
    // Trees of the lane heads that carry their own commits, for the gate check.
    for r in &refs {
        if r.name.starts_with("refs/heads/")
            && e.lane_commits.get(&r.name).is_some_and(|c| !c.is_empty())
            && let Some(t) = tree_of(git, &r.sha)
        {
            e.trees.insert(r.sha.clone(), t);
        }
    }
    e.refs = refs;

    match git.worktrees() {
        Ok(w) => e.worktrees = w,
        Err(err) => errors.push(format!("git worktree: {}", err.message)),
    }

    // Brief files committed on the integration branch.
    if have_branch {
        let full = git.rev_parse(&local).unwrap_or_default();
        let empty = if full.len() == 64 {
            EMPTY_TREE_SHA256
        } else {
            EMPTY_TREE_SHA1
        };
        let dir = cfg.paths.briefs.trim().trim_matches('/').replace('\\', "/");
        match git.changed_paths(&format!("{empty}..{local}")) {
            Ok(paths) => {
                let mut briefs: Vec<String> = paths
                    .iter()
                    .filter_map(|path| {
                        let rest = path.strip_prefix(&dir)?.strip_prefix('/')?;
                        let name = rest.strip_suffix(".md")?;
                        (!name.contains('/') && !name.is_empty()).then(|| name.to_string())
                    })
                    .collect();
                briefs.sort();
                e.briefs = briefs;
            }
            Err(err) => errors.push(format!("git briefs: {}", err.message)),
        }
    }

    // The gate log, and the verify digests a pass may carry.
    if let Ok(common) = git.common_dir() {
        let text = std::fs::read(caster_io::gatelog::path(&common)).unwrap_or_default();
        e.gates = String::from_utf8_lossy(&text)
            .lines()
            .filter_map(caster_io::gatelog::parse_line)
            .collect::<Vec<GateRecord>>();
    }
    e.verify_digests = verify_digests(cfg);
}

/// The tree of a commit.
///
/// CR: caster-io::gitx::Git::tree — a three-way merge of a commit with itself is that commit's tree; this shim
/// goes once `Git` can name a commit's tree directly.
fn tree_of(git: &Git, sha: &str) -> Option<String> {
    match git.merge_tree(sha, sha, sha) {
        Ok(MergeTreeOutcome::Clean { tree }) => Some(tree),
        _ => None,
    }
}

/// The digests of the verify command strings a gate pass may be keyed by: the single command, each step, the
/// steps joined by newlines and by ` && `, and the fast command.
pub(crate) fn verify_digests(cfg: &caster_contracts::config::ProjectConfig) -> Vec<String> {
    let steps = cfg.gate.verify.steps();
    let mut cmds: Vec<String> = steps.iter().map(|s| (*s).to_string()).collect();
    if steps.len() > 1 {
        cmds.push(steps.join("\n"));
        cmds.push(steps.join(" && "));
    }
    if !cfg.gate.fast.trim().is_empty() {
        cmds.push(cfg.gate.fast.clone());
    }
    let mut out: Vec<String> = cmds.iter().map(|c| caster_io::gatelog::verify_digest(c)).collect();
    out.sort();
    out.dedup();
    out
}

/// `<ops>/reviews/<key>.json` by key; packets (`<key>.packet.json`) and files that do not parse are skipped.
fn read_reviews(dir: &Path) -> BTreeMap<String, Review> {
    let mut out = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(key) = name.strip_suffix(".json") else {
            continue;
        };
        if key.ends_with(".packet") {
            continue;
        }
        let Some(v) = caster_io::opsfs::read_json::<serde_json::Value>(&entry.path()) else {
            continue;
        };
        if let Ok(r) = caster_formats::review::from_json(&v) {
            out.insert(key.to_string(), r);
        }
    }
    out
}

/// `<ops>/runs/<executor>/<ID>.{lock,summary.json,jsonl}`.
fn read_runs(dir: &Path, this_host: &str) -> Vec<RunEvidence> {
    let mut by: BTreeMap<(String, String), RunEvidence> = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    for exec in rd.flatten().filter(|e| e.path().is_dir()) {
        let executor = exec.file_name().to_string_lossy().into_owned();
        let Ok(files) = std::fs::read_dir(exec.path()) else {
            continue;
        };
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let path = f.path();
            let (id, part) = if let Some(id) = name.strip_suffix(".summary.json") {
                (id, "summary")
            } else if let Some(id) = name.strip_suffix(".lock") {
                (id, "lock")
            } else if let Some(id) = name.strip_suffix(".jsonl") {
                (id, "jsonl")
            } else {
                continue;
            };
            let r = by
                .entry((executor.clone(), id.to_string()))
                .or_insert_with(|| RunEvidence {
                    executor: executor.clone(),
                    id: id.to_string(),
                    ..RunEvidence::default()
                });
            match part {
                "summary" => r.summary = caster_io::opsfs::read_json::<RunSummary>(&path),
                "lock" => {
                    if let Some(l) = caster_io::opsfs::read_json::<RunLock>(&path) {
                        let local = l.host.trim().is_empty() || l.host.trim().eq_ignore_ascii_case(this_host);
                        r.alive = !local || caster_io::proc::pid_alive(l.pid);
                        r.lock = Some(l);
                    }
                }
                _ => r.stream_at = caster_io::fsx::mtime(&path),
            }
        }
    }
    by.into_values().collect()
}

/// `<ops>/lanes.json`: a `caster.lane.list/1` object (`{"lanes": [...]}`), or a bare array of lanes.
pub(crate) fn read_lanes(path: &Path) -> Vec<LaneInfo> {
    let Some(v) = caster_io::opsfs::read_json::<serde_json::Value>(path) else {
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

/// The key of the snapshot cache: the git stamp and the ops files that change the state (ledger, lanes, questions,
/// reviews, runs, the gate log, the plan), hashed to hex.
pub(crate) fn state_key(ctx: &Ctx, e_stamp: &Stamp) -> String {
    let mut h = Fnv::default();
    for t in &e_stamp.0 {
        h.time(*t);
    }
    if let Ok(p) = ctx.project() {
        let cfg = &p.config;
        let mut files: Vec<PathBuf> = vec![
            p.ops_dir.join("ledger.jsonl"),
            p.ops_dir.join("lanes.json"),
            p.ops_dir.join("sessions.json"),
            p.ops_dir.join("reviews"),
            p.ops_dir.join("runs"),
            project_path(p, &cfg.paths.questions),
            project_path(p, &cfg.paths.plan),
            join_rel(&integration_dir(p), &cfg.paths.briefs),
        ];
        if let Ok(rd) = std::fs::read_dir(p.ops_dir.join("runs")) {
            files.extend(rd.flatten().map(|e| e.path()));
        }
        if let Ok(rd) = std::fs::read_dir(p.ops_dir.join("reviews")) {
            files.extend(rd.flatten().map(|e| e.path()));
        }
        files.push(p.main_root.join(".git").join("caster").join("gate.log"));
        for f in &files {
            h.str(&f.to_string_lossy());
            let meta = std::fs::metadata(f).ok();
            h.time(meta.as_ref().and_then(|m| m.modified().ok()));
            h.u64(meta.map_or(0, |m| m.len()));
        }
    }
    format!("{:016x}", h.0)
}

/// FNV-1a, 64 bits: a stable hash for the cache key (not a security boundary).
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn bytes(&mut self, b: &[u8]) {
        for x in b {
            self.0 ^= u64::from(*x);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
        self.bytes(&[0]);
    }

    fn u64(&mut self, n: u64) {
        self.bytes(&n.to_le_bytes());
    }

    fn time(&mut self, t: Option<std::time::SystemTime>) {
        match t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
            Some(d) => {
                self.u64(d.as_secs());
                self.u64(u64::from(d.subsec_nanos()));
            }
            None => self.u64(u64::MAX),
        }
    }
}
