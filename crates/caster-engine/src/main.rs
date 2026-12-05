//! `caster-engine`: the engine's binary (docs/design/engine.md §2). `caster engine start` launches
//! `caster-engine run --project <id>` detached, in the project's main checkout, with `CASTER_ENGINE=1` and the
//! nonce of its one-time start token; without that token `run` refuses, so the engine starts only through the
//! owner act. `caster-engine job --dir <dir>` is the worker of one engine job (docs/design/engine.md §3.4): the
//! engine starts it with the one-time token it wrote for that job, and without it the worker refuses. Neither is
//! an op of the registry.

use caster_contracts::CasterError;
use caster_engine::{Agents, ClaudeAgents, Engine, EngineOptions, ProcessJobs};
use caster_op::EnvFacts;
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "caster-engine - the engine of a caster project

usage:
  caster-engine run --project <id> [-C <dir>]
                       run the engine of the project in <dir> (default: here) until `caster engine stop`;
                       started by `caster engine start`, an owner act, and refused otherwise
  caster-engine job --dir <dir>
                       run the items of the engine job in <dir> that have no result yet; started by the
                       engine only, with the one-time token it wrote for that job, and refused otherwise
  caster-engine --help
  caster-engine --version

Use `caster engine start`, `caster engine stop` and `caster engine status`.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("run") => match run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("caster-engine: {}: {}", e.code.as_str(), e.message);
                ExitCode::from(1)
            }
        },
        Some("job") => match job(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("caster-engine job: {}: {}", e.code.as_str(), e.message);
                ExitCode::from(1)
            }
        },
        Some("--version" | "-V") => {
            println!("caster-engine {}", caster_engine::VERSION);
            ExitCode::SUCCESS
        }
        None | Some("--help" | "-h" | "help") => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("caster-engine: unknown command `{other}`\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}

/// The arguments of `run`.
fn parse(args: &[String]) -> Result<(String, Option<PathBuf>), CasterError> {
    let usage = |m: &str| CasterError::new(caster_contracts::ErrorCode::Usage, m.to_string());
    let (mut project, mut dir) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--project" => project = it.next().cloned(),
            "-C" => dir = it.next().map(PathBuf::from),
            other => return Err(usage(&format!("unknown argument `{other}`"))),
        }
    }
    let project = project
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| usage("give the project: --project <id>"))?;
    Ok((project, dir))
}

fn run(args: &[String]) -> Result<(), CasterError> {
    let (want, dir) = parse(args)?;
    let env = EnvFacts::detect();
    let dir = match dir {
        Some(d) => d,
        None => std::env::current_dir().map_err(|e| {
            CasterError::new(
                caster_contracts::ErrorCode::Io,
                format!("cannot read the current directory: {}", e.kind()),
            )
        })?,
    };
    let ctx = caster::context_in(&dir, env.clone())?;
    let p = ctx.project()?.clone();
    if p.id != want {
        return Err(caster_engine::wrong_project(&want, &p.id));
    }
    let token = env
        .get(caster::engine::ENGINE_TOKEN_VAR)
        .unwrap_or_default()
        .to_string();
    caster_state::engine::consume_start_token(&p.ops_dir, &token, ctx.now())?;
    let agents = agents(&ctx)?;
    let factory_env = env.clone();
    let factory: caster_engine::CtxFactory = Box::new(move |d| caster::context_in(d, factory_env.clone()));
    // The engine's jobs run this very binary's `job` command.
    let mut engine = Engine::new(
        p.main_root.clone(),
        p.ops_dir.clone(),
        factory,
        agents,
        EngineOptions::default(),
    )
    .with_jobs(Box::new(ProcessJobs::current()?));
    println!(
        "caster-engine {} runs {} (pid {})",
        caster_engine::VERSION,
        p.id,
        std::process::id()
    );
    engine.run()
}

/// `job --dir <dir>`: the worker of one engine job. Its output goes to the job's `worker.log`.
fn job(args: &[String]) -> Result<(), CasterError> {
    let usage = |m: &str| CasterError::new(caster_contracts::ErrorCode::Usage, m.to_string());
    let mut dir = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dir" => dir = it.next().map(PathBuf::from),
            other => return Err(usage(&format!("unknown argument `{other}`"))),
        }
    }
    let dir = dir
        .filter(|d| !d.as_os_str().is_empty())
        .ok_or_else(|| usage("give the job's directory: --dir <dir>"))?;
    let env = EnvFacts::detect();
    let report = caster_engine::jobs::work(&dir, &env, chrono::Utc::now())?;
    let list = |v: &[u32]| v.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
    println!(
        "caster-engine job (pid {}): ran [{}], had a result [{}], interrupted before [{}]{}",
        std::process::id(),
        list(&report.ran),
        list(&report.skipped),
        list(&report.interrupted),
        report
            .stopped_at
            .map(|n| format!(", stopped at item {n}, which failed"))
            .unwrap_or_default()
    );
    Ok(())
}

/// The agents of this build: `claude -p` sessions through the user config's `[claude] cli`, or the scripted fake
/// when a `fake-agents` build is given a script.
fn agents(ctx: &caster_op::Ctx) -> Result<Box<dyn Agents>, CasterError> {
    #[cfg(feature = "fake-agents")]
    if let Some(script) = ctx
        .env
        .get(caster_engine::scripted::FAKE_AGENTS_VAR)
        .filter(|s| !s.trim().is_empty())
    {
        return Ok(Box::new(caster_engine::scripted::ScriptedAgents::load(
            std::path::Path::new(script),
        )?));
    }
    Ok(Box::new(ClaudeAgents::from_ctx(ctx)))
}
