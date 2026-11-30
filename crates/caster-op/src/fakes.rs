//! Test doubles for every provider, a ready test context, and the hermetic git environment of architecture §17.
//!
//! Each fake records the calls it receives behind a mutex, so a test keeps an `Arc` to the fake, wires a clone
//! into `ctx.providers`, runs the op, and then inspects the calls.

use crate::ctx::Ctx;
use crate::env::EnvFacts;
use crate::providers::{
    CharterPath, CharterSlice, Clock, GateRunner, OpenedCharter, PluginSource, PolicySource, Providers, QuotaSource,
    SessionSource, TranscriptSource,
};
use caster_contracts::adopt::{PluginInfo, Scope};
use caster_contracts::config::UserConfig;
use caster_contracts::economy::Usage;
use caster_contracts::flow::{AcceptanceResult, GateMode, GateRecord, GateResult, PlannedSlice};
use caster_contracts::ids::SliceId;
use caster_contracts::ledger::OwnerAct;
use caster_contracts::measure::AgentCost;
use caster_contracts::session::{SessionInfo, SubagentInfo};
use caster_contracts::{CasterError, ErrorCode};
use caster_policy::{Actor, PolicySpec};
use chrono::{DateTime, Duration, TimeZone, Utc};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};

/// Locks a fake's state; a test that panicked while holding it does not poison the others.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The instant every fake context starts at: 2026-11-01T14:02:11Z.
pub fn epoch() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 1, 14, 2, 11)
        .single()
        .expect("a valid instant")
}

/// A clock that stays where it is set.
#[derive(Debug)]
pub struct FixedClock(Mutex<DateTime<Utc>>);

impl FixedClock {
    pub fn new(at: DateTime<Utc>) -> Self {
        Self(Mutex::new(at))
    }

    pub fn set(&self, at: DateTime<Utc>) {
        *lock(&self.0) = at;
    }

    pub fn advance(&self, by: Duration) {
        let mut t = lock(&self.0);
        *t += by;
    }
}

impl Default for FixedClock {
    fn default() -> Self {
        Self::new(epoch())
    }
}

impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        *lock(&self.0)
    }
}

/// Fixed sessions and subagents.
#[derive(Debug, Default)]
pub struct FakeSessions {
    pub sessions: Vec<SessionInfo>,
    /// Subagents by session ID.
    pub subagents: BTreeMap<String, Vec<SubagentInfo>>,
    /// When set, every call fails with it.
    pub error: Option<CasterError>,
}

impl FakeSessions {
    pub fn new(sessions: Vec<SessionInfo>) -> Self {
        Self {
            sessions,
            ..Self::default()
        }
    }

    pub fn with_subagents(mut self, session_id: &str, subagents: Vec<SubagentInfo>) -> Self {
        self.subagents.insert(session_id.to_string(), subagents);
        self
    }

    pub fn failing(error: CasterError) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }
}

impl SessionSource for FakeSessions {
    /// Live sessions only, unless `all`.
    fn sessions(&self, all: bool) -> Result<Vec<SessionInfo>, CasterError> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        Ok(self.sessions.iter().filter(|s| all || s.live).cloned().collect())
    }

    fn subagents(&self, session_id: &str) -> Result<Vec<SubagentInfo>, CasterError> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        Ok(self.subagents.get(session_id).cloned().unwrap_or_default())
    }
}

/// One provider's fixed quota reading, or a fixed failure.
#[derive(Debug)]
pub struct FakeQuota {
    pub name: String,
    pub result: Result<Usage, CasterError>,
    reads: Mutex<u32>,
}

impl FakeQuota {
    pub fn new(name: &str, usage: Usage) -> Self {
        Self {
            name: name.to_string(),
            result: Ok(usage),
            reads: Mutex::new(0),
        }
    }

    pub fn failing(name: &str, error: CasterError) -> Self {
        Self {
            name: name.to_string(),
            result: Err(error),
            reads: Mutex::new(0),
        }
    }

    /// How many times [`QuotaSource::read`] ran.
    pub fn reads(&self) -> u32 {
        *lock(&self.reads)
    }
}

impl QuotaSource for FakeQuota {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self) -> Result<Usage, CasterError> {
        *lock(&self.reads) += 1;
        self.result.clone()
    }
}

/// Fixed transcript costs and idle times, by path.
#[derive(Debug, Default)]
pub struct FakeTranscripts {
    pub costs: BTreeMap<PathBuf, AgentCost>,
    pub idle: BTreeMap<PathBuf, f64>,
    pub texts: BTreeMap<PathBuf, Vec<String>>,
}

impl FakeTranscripts {
    pub fn with_texts(mut self, path: impl Into<PathBuf>, texts: Vec<String>) -> Self {
        self.texts.insert(path.into(), texts);
        self
    }

    pub fn with_cost(mut self, path: impl Into<PathBuf>, cost: AgentCost) -> Self {
        self.costs.insert(path.into(), cost);
        self
    }

    pub fn with_idle(mut self, path: impl Into<PathBuf>, minutes: f64) -> Self {
        self.idle.insert(path.into(), minutes);
        self
    }
}

impl TranscriptSource for FakeTranscripts {
    /// A known path's cost; `NOT_FOUND` for another.
    fn cost(&self, path: &Path) -> Result<AgentCost, CasterError> {
        self.costs
            .get(path)
            .cloned()
            .ok_or_else(|| CasterError::new(ErrorCode::NotFound, "no such transcript"))
    }

    fn idle_minutes(&self, path: &Path) -> Option<f64> {
        self.idle.get(path).copied()
    }

    fn texts(&self, path: &Path) -> Vec<String> {
        self.texts.get(path).cloned().unwrap_or_default()
    }
}

/// One call [`FakePlugins`] received.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PluginCall {
    Installed,
    MarketplaceAdd { source: String, scope: Scope },
    MarketplaceRemove { name: String },
    Install { plugin: String, scope: Scope, cwd: PathBuf },
    Update { plugin: String },
    Uninstall { plugin: String, scope: Scope, cwd: PathBuf },
    Validate { dir: PathBuf },
}

#[derive(Debug, Default)]
struct PluginState {
    installed: Vec<PluginInfo>,
    calls: Vec<PluginCall>,
}

/// An in-memory plugin manager: `install` adds to the installed list, `uninstall` removes from it, and every
/// call is recorded.
#[derive(Debug, Default)]
pub struct FakePlugins {
    state: Mutex<PluginState>,
    /// What `validate` returns.
    pub findings: Vec<String>,
    /// When set, every mutating call fails with it (after being recorded).
    pub error: Option<CasterError>,
}

impl FakePlugins {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_installed(self, plugins: Vec<PluginInfo>) -> Self {
        lock(&self.state).installed = plugins;
        self
    }

    pub fn calls(&self) -> Vec<PluginCall> {
        lock(&self.state).calls.clone()
    }

    fn record(&self, call: PluginCall) -> Result<(), CasterError> {
        lock(&self.state).calls.push(call);
        match &self.error {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }
}

impl PluginSource for FakePlugins {
    fn installed(&self) -> Result<Vec<PluginInfo>, CasterError> {
        let mut st = lock(&self.state);
        st.calls.push(PluginCall::Installed);
        Ok(st.installed.clone())
    }

    fn marketplace_add(&self, source: &str, scope: Scope) -> Result<(), CasterError> {
        self.record(PluginCall::MarketplaceAdd {
            source: source.to_string(),
            scope,
        })
    }

    fn marketplace_remove(&self, name: &str) -> Result<(), CasterError> {
        self.record(PluginCall::MarketplaceRemove { name: name.to_string() })
    }

    fn install(&self, plugin: &str, scope: Scope, cwd: &Path) -> Result<(), CasterError> {
        self.record(PluginCall::Install {
            plugin: plugin.to_string(),
            scope,
            cwd: cwd.to_path_buf(),
        })?;
        let (name, marketplace) = plugin.split_once('@').unwrap_or((plugin, ""));
        let mut info = PluginInfo::default();
        info.name = name.to_string();
        info.marketplace = marketplace.to_string();
        info.scope = scope;
        info.enabled = true;
        let mut st = lock(&self.state);
        st.installed.retain(|p| p.name != info.name);
        st.installed.push(info);
        Ok(())
    }

    fn update(&self, plugin: &str) -> Result<(), CasterError> {
        self.record(PluginCall::Update {
            plugin: plugin.to_string(),
        })
    }

    fn uninstall(&self, plugin: &str, scope: Scope, cwd: &Path) -> Result<(), CasterError> {
        self.record(PluginCall::Uninstall {
            plugin: plugin.to_string(),
            scope,
            cwd: cwd.to_path_buf(),
        })?;
        let name = plugin.split_once('@').map_or(plugin, |(n, _)| n);
        lock(&self.state).installed.retain(|p| p.name != name);
        Ok(())
    }

    fn validate(&self, dir: &Path) -> Result<Vec<String>, CasterError> {
        self.record(PluginCall::Validate { dir: dir.to_path_buf() })?;
        Ok(self.findings.clone())
    }
}

/// One call [`FakeGate`] received.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GateCall {
    Run {
        dir: PathBuf,
        mode: GateMode,
        verify: String,
    },
    Accept {
        id: String,
        dir: PathBuf,
        brief_commit: String,
    },
}

/// A gate that answers with a configured record or error, and records its calls. By default every gate passes
/// and every acceptance succeeds.
#[derive(Debug, Default)]
pub struct FakeGate {
    calls: Mutex<Vec<GateCall>>,
    /// When set, `run` fails with it.
    pub run_error: Option<CasterError>,
    /// `run` answers with a fail record.
    pub fail: bool,
    /// When set, `accept` fails with it.
    pub accept_error: Option<CasterError>,
    /// `accept` answers with `ok = false`.
    pub reject: bool,
}

impl FakeGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn calls(&self) -> Vec<GateCall> {
        lock(&self.calls).clone()
    }
}

impl GateRunner for FakeGate {
    fn run(&self, ctx: &Ctx, dir: &Path, mode: GateMode, verify: &str) -> Result<GateRecord, CasterError> {
        lock(&self.calls).push(GateCall::Run {
            dir: dir.to_path_buf(),
            mode,
            verify: verify.to_string(),
        });
        if let Some(e) = &self.run_error {
            return Err(e.clone());
        }
        let mut r = GateRecord::default();
        r.result = if self.fail { GateResult::Fail } else { GateResult::Pass };
        r.mode = mode;
        r.ts = ctx.now();
        r.tree = "0".repeat(40);
        r.verify_sha8 = "00000000".into();
        Ok(r)
    }

    fn accept(
        &self,
        _ctx: &Ctx,
        id: &SliceId,
        dir: &Path,
        brief_commit: &str,
    ) -> Result<AcceptanceResult, CasterError> {
        lock(&self.calls).push(GateCall::Accept {
            id: id.raw.clone(),
            dir: dir.to_path_buf(),
            brief_commit: brief_commit.to_string(),
        });
        if let Some(e) = &self.accept_error {
            return Err(e.clone());
        }
        let mut a = AcceptanceResult::default();
        a.id = id.raw.clone();
        a.brief_commit = brief_commit.to_string();
        a.dir = dir.to_string_lossy().into_owned();
        a.ok = !self.reject;
        Ok(a)
    }
}

/// A policy source that answers with a fixed spec, setting the requested actor and worktree root.
#[derive(Debug, Default)]
pub struct FakePolicy {
    pub spec: PolicySpec,
    calls: Mutex<Vec<(Actor, Option<PathBuf>)>>,
}

impl FakePolicy {
    pub fn new(spec: PolicySpec) -> Self {
        Self {
            spec,
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn calls(&self) -> Vec<(Actor, Option<PathBuf>)> {
        lock(&self.calls).clone()
    }
}

impl PolicySource for FakePolicy {
    fn spec(&self, _ctx: &Ctx, actor: Actor, worktree: Option<&Path>) -> PolicySpec {
        lock(&self.calls).push((actor, worktree.map(Path::to_path_buf)));
        let mut s = self.spec.clone();
        s.actor = actor;
        s.roots.worktree = worktree.map(Path::to_path_buf);
        s
    }
}

/// One call of [`FakeCharter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharterCall {
    pub op: String,
    pub act: OwnerAct,
    pub slices: Vec<CharterSlice>,
    pub commit: bool,
    /// Whether the context was `--plan`.
    pub plan: bool,
}

/// A charter path that writes nothing and records its calls. It answers with the act and the slices as asked, the
/// `n`-th slice of a call (from 1) named `<specialist>#<n>` and its `after` entries resolved to those names, and with
/// `commit` a plan subject `plan <IDs>`; when `error` is set, a call outside `--plan` fails with it.
#[derive(Debug, Default)]
pub struct FakeCharter {
    calls: Mutex<Vec<CharterCall>>,
    pub error: Option<CasterError>,
}

impl FakeCharter {
    pub fn new() -> Self {
        Self::default()
    }

    /// A charter path whose calls outside `--plan` fail with `error`.
    pub fn failing(error: CasterError) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            error: Some(error),
        }
    }

    pub fn calls(&self) -> Vec<CharterCall> {
        lock(&self.calls).clone()
    }
}

impl CharterPath for FakeCharter {
    fn open(
        &self,
        ctx: &Ctx,
        op: &str,
        act: OwnerAct,
        slices: &[CharterSlice],
        commit: bool,
    ) -> Result<OpenedCharter, CasterError> {
        lock(&self.calls).push(CharterCall {
            op: op.to_string(),
            act: act.clone(),
            slices: slices.to_vec(),
            commit,
            plan: ctx.plan_only(),
        });
        if let Some(e) = self.error.as_ref().filter(|_| !ctx.plan_only()) {
            return Err(e.clone());
        }
        let mut out = OpenedCharter {
            act,
            recorded: !ctx.plan_only(),
            ..OpenedCharter::default()
        };
        let mut ids: Vec<String> = Vec::new();
        for (n, c) in slices.iter().enumerate() {
            let mut s = PlannedSlice::default();
            s.id = format!("{}#{}", c.specialist, n + 1);
            s.title = c.title.clone();
            s.goal = c.goal.clone();
            s.depends = c.depends.clone();
            s.depends.extend(c.after.iter().filter_map(|i| ids.get(*i).cloned()));
            ids.push(s.id.clone());
            out.slices.push(s);
        }
        if commit {
            out.subject = format!("plan {}", ids.join(", "));
        }
        Ok(out)
    }
}

/// Every provider as a default fake: no sessions, no quotas, no transcripts, no plugins, a passing gate, a default
/// policy spec and a charter path that writes nothing.
pub fn providers() -> Providers {
    Providers {
        sessions: Arc::new(FakeSessions::default()),
        quotas: Vec::new(),
        transcripts: Arc::new(FakeTranscripts::default()),
        plugins: Arc::new(FakePlugins::default()),
        gate: Arc::new(FakeGate::default()),
        policy: Arc::new(FakePolicy::default()),
        charter: Arc::new(FakeCharter::default()),
    }
}

/// A test context at `cwd`: fake providers, a [`FixedClock`] at [`epoch`], an empty environment with no
/// terminals (so no owner act), the default user config and no project.
pub fn ctx(cwd: &Path) -> Ctx {
    let mut ctx = Ctx::new(
        cwd.to_path_buf(),
        EnvFacts::from_vars(BTreeMap::new(), false, false),
        UserConfig::default(),
        providers(),
    );
    ctx.clock = Arc::new(FixedClock::default());
    ctx
}

/// The hermetic git environment of architecture §17, for every test that spawns git.
///
/// It points the global config at the null device and turns templates off (an empty `GIT_TEMPLATE_DIR`), the
/// file-free forms of "an empty file" and "an empty dir" in §17, so there is no shared file under the system temp
/// dir in which another user could plant config or hooks. It turns the system config
/// and system attributes off, sets `LC_ALL=C` and disables terminal prompts, and passes
/// `core.autocrlf=false`, `commit.gpgsign=false`, `tag.gpgsign=false`, `init.defaultBranch=main` and a test
/// identity as command-line config (through `GIT_CONFIG_COUNT`). `HOME` and `XDG_CONFIG_HOME` move under the
/// test's directory, so no user-level ignore or attributes file applies. It also removes the inherited variables
/// that would redirect git to another repository or inject config: a test run from inside a git hook inherits
/// `GIT_DIR`, `GIT_INDEX_FILE` and `GIT_CONFIG_PARAMETERS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitTestEnv {
    set: Vec<(String, OsString)>,
}

/// The inherited variables a hermetic git spawn removes.
pub const GIT_INHERITED: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_SYSTEM",
    "GIT_QUARANTINE_PATH",
    "GIT_REFLOG_ACTION",
    "GIT_EDITOR",
    "GIT_SEQUENCE_EDITOR",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_AUTHOR_DATE",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_DATE",
];

/// The config passed as command-line config.
const GIT_TEST_CONFIG: &[(&str, &str)] = &[
    ("core.autocrlf", "false"),
    ("commit.gpgsign", "false"),
    ("tag.gpgsign", "false"),
    ("init.defaultBranch", "main"),
    ("user.name", "caster test"),
    ("user.email", "test@example.invalid"),
];

impl GitTestEnv {
    /// The variables to set, in order.
    pub fn vars(&self) -> &[(String, OsString)] {
        &self.set
    }

    /// The inherited variables to remove.
    pub fn removed(&self) -> &'static [&'static str] {
        GIT_INHERITED
    }

    /// Applies the environment to a command: removes [`GIT_INHERITED`], then sets [`GitTestEnv::vars`] (which
    /// override any inherited value of the same names).
    pub fn apply<'a>(&self, cmd: &'a mut Command) -> &'a mut Command {
        for k in GIT_INHERITED {
            cmd.env_remove(k);
        }
        for (k, v) in &self.set {
            cmd.env(k, v);
        }
        cmd
    }

    /// `git` with this environment applied, run in `dir`.
    pub fn git(&self, dir: &Path) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir);
        self.apply(&mut cmd);
        cmd
    }
}

/// The global config git reads under [`git_test_env`]: the null device. Git for Windows maps `/dev/null` to
/// `NUL` itself, and Cygwin and MSYS2 builds of git understand it natively, so one spelling serves every OS.
pub const GIT_TEST_GLOBAL_CONFIG: &str = "/dev/null";

/// The hermetic git environment for a test whose scratch root is `dir`. `dir` becomes `HOME` for git. Building it
/// writes nothing: the global config is [`GIT_TEST_GLOBAL_CONFIG`] and templates are off, so no file is shared
/// between tests or users.
pub fn git_test_env(dir: &Path) -> GitTestEnv {
    let mut set: Vec<(String, OsString)> = vec![
        ("GIT_CONFIG_GLOBAL".into(), GIT_TEST_GLOBAL_CONFIG.into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_ATTR_NOSYSTEM".into(), "1".into()),
        // An empty template dir copies nothing into a new repository: no sample hooks, no `info/exclude`.
        ("GIT_TEMPLATE_DIR".into(), OsString::new()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("LC_ALL".into(), "C".into()),
        ("HOME".into(), dir.as_os_str().to_owned()),
        ("XDG_CONFIG_HOME".into(), dir.join(".config").into_os_string()),
        ("GIT_CONFIG_COUNT".into(), GIT_TEST_CONFIG.len().to_string().into()),
    ];
    for (i, (k, v)) in GIT_TEST_CONFIG.iter().enumerate() {
        set.push((format!("GIT_CONFIG_KEY_{i}"), (*k).into()));
        set.push((format!("GIT_CONFIG_VALUE_{i}"), (*v).into()));
    }
    GitTestEnv { set }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_ok(cmd: &mut Command) -> String {
        let out = cmd.output().expect("git runs");
        assert!(
            out.status.success(),
            "git failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn git_test_env_isolates_config() {
        let tmp = tempfile::tempdir().unwrap();
        let scratch = tmp.path();
        // The developer's own config, as a test would inherit it: autocrlf on, an identity, a hooks path.
        let fixture_home = scratch.join("dev-home");
        std::fs::create_dir_all(&fixture_home).unwrap();
        let fixture = fixture_home.join(".gitconfig");
        std::fs::write(
            &fixture,
            "[core]\n\tautocrlf = true\n\thooksPath = /nowhere\n[user]\n\tname = Fixture Dev\n[alias]\n\tst = status\n",
        )
        .unwrap();
        let repo = scratch.join("repo");
        std::fs::create_dir_all(&repo).unwrap();

        let env = git_test_env(scratch);
        let hermetic = |args: &[&str]| {
            let mut cmd = Command::new("git");
            cmd.current_dir(&repo)
                .env("GIT_CONFIG_GLOBAL", &fixture)
                .env("HOME", &fixture_home)
                .env("USERPROFILE", &fixture_home)
                .env("GIT_CONFIG_PARAMETERS", "'core.autocrlf'='true'");
            env.apply(&mut cmd);
            cmd.args(args);
            cmd
        };

        git_ok(&mut hermetic(&["init", "-q"]));
        // Templates are off: nothing (sample hooks included) is copied into the new repository.
        assert!(!repo.join(".git").join("hooks").exists(), "a template dir was used");
        assert_eq!(git_ok(&mut hermetic(&["config", "--get", "core.autocrlf"])), "false");
        assert_eq!(git_ok(&mut hermetic(&["config", "--get", "user.name"])), "caster test");
        assert_eq!(git_ok(&mut hermetic(&["symbolic-ref", "--short", "HEAD"])), "main");
        // Nothing of the fixture file reaches git: neither its hooks path nor its alias.
        let hooks = hermetic(&["config", "--get", "core.hooksPath"]).output().unwrap();
        assert!(!hooks.status.success(), "core.hooksPath leaked in");
        let alias = hermetic(&["config", "--get", "alias.st"]).output().unwrap();
        assert!(!alias.status.success(), "alias.st leaked in");
        let origins = git_ok(&mut hermetic(&["config", "--list", "--show-origin"]));
        assert!(
            !origins.contains("dev-home"),
            "the fixture global config was read:\n{origins}"
        );

        // Without the hermetic environment the same spawn does see the fixture.
        let mut plain = Command::new("git");
        for k in GIT_INHERITED.iter().chain(&["GIT_CONFIG_COUNT", "GIT_CONFIG_GLOBAL"]) {
            plain.env_remove(k);
        }
        plain
            .current_dir(&repo)
            .env("GIT_CONFIG_GLOBAL", &fixture)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["config", "--get", "core.autocrlf"]);
        assert_eq!(git_ok(&mut plain), "true");
    }

    #[test]
    fn git_test_env_drops_inherited_repository_redirects() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let env = git_test_env(tmp.path());
        git_ok(env.git(&repo).args(["init", "-q"]));

        let elsewhere = tmp.path().join("not-a-repo");
        let mut cmd = env.git(&repo);
        // A hook-like environment: these would point git elsewhere if they survived.
        cmd.env("GIT_DIR", &elsewhere)
            .env("GIT_INDEX_FILE", elsewhere.join("index"));
        env.apply(&mut cmd);
        let top = git_ok(cmd.args(["rev-parse", "--show-toplevel"]));
        let top = std::fs::canonicalize(top).unwrap();
        assert_eq!(top, std::fs::canonicalize(&repo).unwrap());
    }

    #[test]
    fn fakes_record_their_calls() {
        let ctx = ctx(Path::new("."));
        let plugins = FakePlugins::new();
        plugins.marketplace_add("/m", Scope::User).unwrap();
        plugins
            .install("caster@local", Scope::Project, Path::new("/r"))
            .unwrap();
        assert_eq!(plugins.installed().unwrap()[0].name, "caster");
        plugins
            .uninstall("caster@local", Scope::Project, Path::new("/r"))
            .unwrap();
        assert!(plugins.installed().unwrap().is_empty());
        assert_eq!(plugins.calls().len(), 5);

        let gate = FakeGate::new();
        let rec = gate.run(&ctx, Path::new("/w"), GateMode::Fast, "make").unwrap();
        assert_eq!(
            (rec.result, rec.mode, rec.ts),
            (GateResult::Pass, GateMode::Fast, epoch())
        );
        let id = SliceId::new("G1-S2", "G1", Some("S2".into()));
        assert!(gate.accept(&ctx, &id, Path::new("/w"), "abc").unwrap().ok);
        assert_eq!(gate.calls().len(), 2);

        let policy = FakePolicy::default();
        let spec = policy.spec(&ctx, Actor::Lane, Some(Path::new("/w")));
        assert_eq!(spec.actor, Actor::Lane);
        assert_eq!(spec.roots.worktree.as_deref(), Some(Path::new("/w")));

        let quota = FakeQuota::failing("claude", CasterError::new(ErrorCode::ProviderUnavailable, "http 503"));
        assert!(quota.read().is_err());
        assert_eq!(quota.reads(), 1);

        let clock = FixedClock::default();
        clock.advance(Duration::minutes(5));
        assert_eq!(clock.now(), epoch() + Duration::minutes(5));
        assert!(!ctx.caps.owner_act);
    }
}
