//! `caster engine start`, `stop` and `status` (docs/design/engine.md §2).
//!
//! - `engine start` is an owner act (`Effect::Owner`, gated exactly like `caster up`). It refuses while an engine
//!   holds the lock and on an integration branch with no commits, then finds the `caster-engine` binary the way
//!   `caster cockpit` finds its own (next to this executable, else on `PATH`), writes a one-time start token and
//!   starts `caster-engine run --project <id>` detached, in the main checkout, with the owner's environment plus
//!   `CASTER_ENGINE=1` and the token's nonce. It returns once the engine holds its lock; an engine that does not
//!   take it within [`START_WAIT`] is killed. The token is claimed under the ops lock, so a second start is
//!   refused while one is in progress. A usage limit an earlier engine left in `state.json` is lifted before the
//!   engine starts (E3): the owner's start is how a limit is cleared before its reset.
//! - `engine stop` is an owner act: it asks the engine to stop (`@ops/engine/stop.json`) and waits for the lock to
//!   go. The engine cancels its running agent steps, which stay resumable.
//! - `engine status` reads the lock, `state.json` and the step records.

use caster_contracts::engine::{EngineLock, EngineStartOutput, EngineStatus, EngineStopOutput, StepRecord};
use caster_contracts::input::{EngineStartInput, EngineStatusInput, EngineStopInput};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::proc::{EnvPolicy, RunOpts};
use caster_op::{Ctx, Effect, EnvFacts, Family, Op, Registry, RenderOpts, RenderText};
use caster_state::engine as files;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

caster_op::declare_output!(pub Out);

/// How long `engine start` waits for the engine to take its lock.
pub const START_WAIT: Duration = Duration::from_secs(20);

/// How long `engine stop` waits for the lock to go, by default.
pub const STOP_WAIT_SECS: u32 = 30;

/// The steps `engine status` lists by default.
pub const STATUS_LIMIT: u32 = 50;

/// The variable that marks the engine's process (an agent marker: no owner act from inside the engine).
pub const ENGINE_MARKER: &str = "CASTER_ENGINE";

/// The variable that carries the start token's nonce to the engine.
pub const ENGINE_TOKEN_VAR: &str = "CASTER_ENGINE_TOKEN";

/// Variables the engine never takes from the owner's environment: tokens and roles belong to one session or step.
const NOT_INHERITED: &[&str] = &[
    "CASTER_UP_TOKEN",
    "CASTER_STEP_TOKEN",
    "CASTER_ROLE",
    "CASTER_ENGINE_STEP",
    "CLAUDE_CODE_RESUME_INTERRUPTED_TURN",
    ENGINE_TOKEN_VAR,
];

/// The engine binary's file name on this platform.
pub fn engine_file() -> String {
    format!("caster-engine{}", std::env::consts::EXE_SUFFIX)
}

/// The engine binary: next to `exe` first, then the first match in the `path` list (`PATH`).
pub fn find_engine(exe: Option<&Path>, path: Option<&OsStr>) -> Option<PathBuf> {
    let file = engine_file();
    let beside = exe.and_then(Path::parent).map(|d| d.join(&file));
    beside
        .into_iter()
        .chain(path.into_iter().flat_map(std::env::split_paths).map(|d| d.join(&file)))
        .find(|p| p.is_file())
}

/// The environment of the engine `engine start` launches: the owner's (as captured in `env`), without the
/// per-session variables, plus `CASTER_ENGINE=1`, the start token's nonce, and `CASTER_CONFIG` when `--config`
/// named the user config.
pub fn engine_env(env: &EnvFacts, user_config: Option<&Path>, nonce: &str) -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = env
        .vars
        .iter()
        .filter(|(k, _)| !NOT_INHERITED.iter().any(|n| n.eq_ignore_ascii_case(k)))
        .filter(|(k, _)| !k.eq_ignore_ascii_case(ENGINE_MARKER))
        .filter(|(k, _)| !(user_config.is_some() && k.eq_ignore_ascii_case("CASTER_CONFIG")))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    vars.push((ENGINE_MARKER.into(), "1".into()));
    vars.push((ENGINE_TOKEN_VAR.into(), nonce.into()));
    if let Some(f) = user_config {
        vars.push(("CASTER_CONFIG".into(), f.to_string_lossy().into_owned()));
    }
    vars
}

/// Registers the engine ops.
pub(crate) fn register(r: &mut Registry) {
    r.add::<EngineStartOp>();
    r.add::<EngineStopOp>();
    r.add::<EngineStatusOp>();
}

/// `caster engine start` (owner act).
pub struct EngineStartOp;

impl Op for EngineStartOp {
    const NAME: &'static str = "engine.start";
    const CLI: &'static [&'static str] = &["engine", "start"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Start the project's engine as a detached process (owner act)";
    const DATA_CONTRACT: &'static str = "caster.engine.start/1";
    type Input = EngineStartInput;
    type Output = Out<EngineStartOutput>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        start(ctx).map(Out)
    }
}

/// `caster engine stop` (owner act).
pub struct EngineStopOp;

impl Op for EngineStopOp {
    const NAME: &'static str = "engine.stop";
    const CLI: &'static [&'static str] = &["engine", "stop"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Stop the project's engine; its running agent steps stay resumable (owner act)";
    const DATA_CONTRACT: &'static str = "caster.engine.stop/1";
    type Input = EngineStopInput;
    type Output = Out<EngineStopOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        stop(ctx, input.wait.unwrap_or(STOP_WAIT_SECS)).map(Out)
    }
}

/// `caster engine status` (reads).
pub struct EngineStatusOp;

impl Op for EngineStatusOp {
    const NAME: &'static str = "engine.status";
    const CLI: &'static [&'static str] = &["engine", "status"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The engine's state and its steps";
    const DATA_CONTRACT: &'static str = "caster.engine.status/1";
    type Input = EngineStatusInput;
    type Output = Out<EngineStatus>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let p = ctx.project()?;
        let limit = usize::try_from(input.limit.unwrap_or(STATUS_LIMIT)).unwrap_or(usize::MAX);
        Ok(Out(files::status(p, &ctx.env, limit)))
    }
}

fn start(ctx: &Ctx) -> Result<EngineStartOutput, CasterError> {
    let p = ctx.project()?;
    let ops = p.ops_dir.clone();
    if let Some(l) = files::live_lock(&ops, &ctx.env) {
        return Err(CasterError::new(
            ErrorCode::RunActive,
            format!("the engine of {} is already running (pid {})", p.id, l.pid),
        )
        .with_run("caster engine status"));
    }
    let branch = p.config.git.integration_branch.trim().to_string();
    let git = caster_io::gitx::Git::open_with(&p.main_root, caster_state::paths::git_env(&ctx.env))?;
    if git.rev_parse(&format!("refs/heads/{branch}")).is_err() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!(
                "{branch} has no commits yet; the engine starts on a branch with history: commit the adoption first"
            ),
        ));
    }
    let mut out = EngineStartOutput::default();
    out.project = p.id.clone();
    out.log = files::log_path(&ops).to_string_lossy().replace('\\', "/");
    if ctx.plan_only() {
        return Ok(out);
    }
    let nonce = caster_adopt::try_nonce()?;
    // Under the ops lock: no live engine, no other start in progress; then this start's token.
    files::claim_start(
        &ops,
        &ctx.env,
        &files::StartToken::new(nonce.clone(), ctx.now()),
        ctx.now(),
    )?;
    let exe = std::env::current_exe().ok();
    let path = ctx.env.get("PATH").map(std::ffi::OsString::from);
    let Some(bin) = find_engine(exe.as_deref(), path.as_deref()) else {
        files::drop_start_token(&ops);
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!(
                "{} not found next to caster or on PATH; install it with `cargo xtask install`",
                engine_file()
            ),
        ));
    };
    files::clear_stop(&ops);
    // The owner's start lifts a usage limit an earlier engine left in `state.json` (E3).
    if let Err(e) = files::clear_limit(&ops) {
        files::drop_start_token(&ops);
        return Err(e);
    }
    let opts = RunOpts {
        cwd: Some(p.main_root.clone()),
        timeout: None,
        env: EnvPolicy::Clear {
            keep: Vec::new(),
            set: engine_env(&ctx.env, ctx.opts.config.as_deref(), &nonce),
        },
        stdin: None,
    };
    let program = bin.to_string_lossy().into_owned();
    let spawned =
        caster_io::proc::spawn_detached(&program, &["run", "--project", &p.id], &opts, &files::log_path(&ops));
    let pid = match spawned {
        Ok(pid) => pid,
        Err(e) => {
            files::drop_start_token(&ops);
            return Err(e);
        }
    };
    let held = wait_for_lock(&ops, &ctx.env, pid, START_WAIT)?;
    out.pid = pid;
    out.started_at = held.started_at;
    Ok(out)
}

/// Waits up to `wait` for the engine `pid` to hold its lock; returns the lock. An engine that exits
/// first fails the start with its log's last lines; one that does not take its lock in time is killed (with the
/// processes it started) and fails it with `LOCK_TIMEOUT`. Either way the start token goes.
fn wait_for_lock(ops: &Path, env: &EnvFacts, pid: u32, wait: Duration) -> Result<EngineLock, CasterError> {
    let log = files::log_path(ops);
    let deadline = Instant::now() + wait;
    loop {
        if let Some(l) = files::read_lock(ops)
            && l.pid == pid
        {
            return Ok(l);
        }
        if !caster_io::proc::pid_alive(pid) {
            files::drop_start_token(ops);
            let tail = log_tail(&log, 6);
            return Err(CasterError::new(
                ErrorCode::Internal,
                format!("the engine (pid {pid}) exited before it took its lock{tail}"),
            ));
        }
        if Instant::now() >= deadline {
            kill_tree(env, pid);
            files::drop_start_token(ops);
            let state = if caster_io::proc::pid_alive(pid) {
                "it could not be stopped"
            } else {
                "it was stopped"
            };
            return Err(CasterError::new(
                ErrorCode::LockTimeout,
                format!(
                    "the engine (pid {pid}) did not take its lock within {} s, and {state}; see {}",
                    wait.as_secs(),
                    log.to_string_lossy().replace('\\', "/")
                ),
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Kills a process and, best effort, the processes it started: on Windows its tree (`taskkill /T /F`), on Unix
/// its process group, which a detached child leads (`caster_io::proc::spawn_detached`). Waits up to 5 s for it to
/// end.
fn kill_tree(env: &EnvFacts, pid: u32) {
    let pid_text = pid.to_string();
    let group = format!("-{pid}");
    let (program, args): (&str, Vec<&str>) = if cfg!(windows) {
        ("taskkill", vec!["/PID", &pid_text, "/T", "/F"])
    } else {
        ("kill", vec!["-KILL", "--", &group])
    };
    let opts = RunOpts {
        cwd: None,
        timeout: Some(Duration::from_secs(10)),
        env: EnvPolicy::Clear {
            keep: Vec::new(),
            set: env.vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        },
        stdin: None,
    };
    let _ = caster_io::proc::run(program, &args, &opts);
    if !cfg!(windows) && caster_io::proc::pid_alive(pid) {
        let _ = caster_io::proc::run("kill", &["-KILL", &pid_text], &opts);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while caster_io::proc::pid_alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn stop(ctx: &Ctx, wait_secs: u32) -> Result<EngineStopOutput, CasterError> {
    let p = ctx.project()?;
    let ops = p.ops_dir.clone();
    let mut out = EngineStopOutput::default();
    out.project = p.id.clone();
    let Some(held) = files::live_lock(&ops, &ctx.env) else {
        return Ok(out);
    };
    out.was_running = true;
    out.pid = Some(held.pid);
    if ctx.plan_only() {
        return Ok(out);
    }
    files::request_stop(&ops, ctx.now())?;
    let deadline = Instant::now() + Duration::from_secs(u64::from(wait_secs));
    loop {
        if files::live_lock(&ops, &ctx.env).map(|l| l.pid) != Some(held.pid) {
            out.stopped = true;
            return Ok(out);
        }
        if Instant::now() >= deadline {
            return Ok(out);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The last `n` lines of a log, as `: <lines>` for an error message; empty when there are none.
fn log_tail(path: &Path, n: usize) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(n)..].join(" | ");
    if tail.is_empty() {
        String::new()
    } else {
        format!(": {tail}")
    }
}

impl RenderText for Out<EngineStartOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.pid == 0 {
            let _ = writeln!(out, "The engine of {} would start.", self.project);
            return;
        }
        let _ = writeln!(out, "The engine of {} started (pid {}).", self.project, self.pid);
        let _ = writeln!(out, "Log: {}", self.log);
    }
}

impl RenderText for Out<EngineStopOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let pid = self.pid.unwrap_or_default();
        let line = if !self.was_running {
            format!("The engine of {} is not running.", self.project)
        } else if self.stopped {
            format!(
                "The engine of {} stopped (pid {pid}); its running agent steps were cancelled and stay resumable.",
                self.project
            )
        } else {
            format!(
                "Asked the engine of {} (pid {pid}) to stop; it stops after the step it is running.",
                self.project
            )
        };
        let _ = writeln!(out, "{line}");
    }
}

impl RenderText for Out<EngineStatus> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let s = &self.0;
        let mut head = format!("Engine of {}: {}", s.project, opts.strong(s.state.as_str()));
        if let Some(pid) = s.pid {
            head.push_str(&format!(" (pid {pid})"));
        }
        if let Some(t) = s.last_tick {
            head.push_str(&format!(", last tick {}", t.format("%Y-%m-%d %H:%M:%S UTC")));
        }
        let _ = writeln!(out, "{head}");
        if !s.reason.is_empty() {
            let _ = writeln!(out, "  {}", s.reason);
        }
        if let Some(t) = s.limited_until {
            let _ = writeln!(
                out,
                "  Limited until {}: the steps a usage limit cut resume then",
                t.format("%Y-%m-%d %H:%M:%S UTC")
            );
        }
        for w in &s.waiting {
            let slice = w.slice.as_deref().map(|x| format!(" {x}")).unwrap_or_default();
            let _ = writeln!(
                out,
                "  Waiting on the owner: {} ({}{slice}) on {}",
                w.step,
                w.kind.as_str(),
                if w.questions.is_empty() {
                    "its questions".to_string()
                } else {
                    w.questions.join(", ")
                }
            );
        }
        if s.steps.is_empty() {
            let _ = writeln!(out, "No steps.");
        }
        for r in &s.steps {
            let _ = writeln!(out, "  {}", step_line(r));
        }
        if s.more > 0 {
            let _ = writeln!(out, "  +{} older (caster engine status --limit <n>)", s.more);
        }
    }
}

/// One step as a line: ID, state, role, and its result or error.
fn step_line(r: &StepRecord) -> String {
    let role = r.agent.as_ref().map_or("-", |a| a.role.as_str());
    let what = r
        .error
        .as_deref()
        .filter(|e| !e.is_empty())
        .or_else(|| r.result.lines().next())
        .unwrap_or_default();
    format!("{} {} {role} {what}", r.step, r.state.as_str())
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_is_found_beside_the_executable_before_path() {
        let tmp = tempfile::tempdir().unwrap();
        let beside = tmp.path().join("bin");
        let on_path = tmp.path().join("path");
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::create_dir_all(&on_path).unwrap();
        let exe = beside.join(format!("caster{}", std::env::consts::EXE_SUFFIX));
        let path = std::env::join_paths([on_path.clone()]).unwrap();
        assert_eq!(find_engine(Some(&exe), Some(&path)), None);
        std::fs::write(on_path.join(engine_file()), b"").unwrap();
        assert_eq!(find_engine(Some(&exe), Some(&path)), Some(on_path.join(engine_file())));
        std::fs::write(beside.join(engine_file()), b"").unwrap();
        assert_eq!(find_engine(Some(&exe), Some(&path)), Some(beside.join(engine_file())));
    }

    #[test]
    fn engine_start_kills_an_engine_that_does_not_take_its_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path().join("ops");
        files::write_start_token(&ops, &files::StartToken::default()).unwrap();
        // A process that runs for 30 s and never takes the lock.
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("ping", &["-n", "30", "127.0.0.1"])
        } else {
            ("sleep", &["30"])
        };
        let vars: std::collections::BTreeMap<String, String> = caster_testkit::system_env()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string_lossy().into_owned()))
            .collect();
        let opts = RunOpts {
            cwd: None,
            timeout: None,
            env: EnvPolicy::Clear {
                keep: Vec::new(),
                set: vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            },
            stdin: None,
        };
        let pid = caster_io::proc::spawn_detached(program, args, &opts, &files::log_path(&ops)).unwrap();
        let env = EnvFacts::from_vars(vars, false, false);
        let err = wait_for_lock(&ops, &env, pid, Duration::from_millis(300)).unwrap_err();
        assert_eq!(err.code, ErrorCode::LockTimeout, "{}", err.message);
        assert!(err.message.contains("it was stopped"), "{}", err.message);
        assert!(!caster_io::proc::pid_alive(pid), "the process is killed");
        assert!(!files::start_token_path(&ops).exists(), "the token goes");
    }

    #[test]
    fn engine_env_marks_the_engine_and_drops_session_tokens() {
        let vars = [
            ("PATH", "/bin"),
            ("CASTER_UP_TOKEN", "x"),
            ("CASTER_ROLE", "lane"),
            ("CASTER_ENGINE_TOKEN", "old"),
            ("CASTER_CONFIG", "/a.toml"),
            ("CASTER_ENGINE_STEP", "20261121-0001-fix-G1-S1"),
            ("caster_step_token", "s1"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let env = EnvFacts::from_vars(vars, true, true);
        let got = engine_env(&env, None, "n1");
        let get = |k: &str| got.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("PATH"), Some("/bin"));
        assert_eq!(get("CASTER_ENGINE"), Some("1"));
        assert_eq!(get("CASTER_ENGINE_TOKEN"), Some("n1"));
        assert_eq!(get("CASTER_CONFIG"), Some("/a.toml"));
        // E3: the engine's in-process merges pass `merge.*`'s refusal of a step's variables only because the
        // engine never carries one, in any case (`caster_op::refuse_engine_step`).
        assert!(
            got.iter()
                .all(|(n, _)| !caster_op::STEP_MARKERS.iter().any(|m| m.eq_ignore_ascii_case(n))),
            "{got:?}"
        );
        assert_eq!((get("CASTER_UP_TOKEN"), get("CASTER_ROLE")), (None, None));
        let got = engine_env(&env, Some(Path::new("/b.toml")), "n1");
        let configs: Vec<&str> = got
            .iter()
            .filter(|(n, _)| n == "CASTER_CONFIG")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(configs, ["/b.toml"]);
    }
}
