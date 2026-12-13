//! `xtask acceptance`: the agent-run 0.3 acceptance harness (docs/design/acceptance.md). A test harness, plainly
//! named, never shipped: `dist` builds `caster` and `caster-engine` only.
//!
//! - `plan` prints the stages, the caps and the cut items each stage waits for; it starts nothing.
//! - `run --go [--stages 0-5] [--hours 3] [--max-steps 60] [--budget-usd 30] [--resume <stamp>]` runs them;
//!   `--scripted <file>` runs them against an engine built with `fake-agents`, at no quota. Without `--go` it
//!   prints the plan and exits 2. `--resume <stamp> --rebin` copies the invoking build into the run first
//!   ([`rebin`]), so a fix reaches a resumed run.
//! - `stop <stamp>` holds the project and stops its engine; `report <stamp>` writes the report again.
//!
//! A new run makes its record in `build/acceptance/<stamp>/` of the worktree ([`record`]), copies `xtask`,
//! `caster` and `caster-engine` into its `bin/`, writes its user config and materialises the plugin against the
//! copied `caster`, then re-executes the copied xtask with `--resume <stamp>`: `engine start` looks beside the
//! running executable first, so it launches the copied engine whatever a parallel lane rebuilds. Every invocation
//! runs from that copy. The copy makes the project in `<temp>/caster-acceptance/<stamp>/project` on its first
//! invocation, spawns the watchdog, runs the canary, then the stages, each through a [`Harness`]: owner acts
//! in-process ([`owner`]), a poll of `engine status`, `next`, `owner state` and the open questions every 10 s that
//! answers the cards from the [`owner::OwnerTable`], and the caps of §3. At the end it stops the engine (and holds
//! the project when the invocation stopped short), runs the canary again and writes the report ([`report`]).
//!
//! The stages are [`Stage`]s: the harness's own `smoke` ([`smoke`]), which proves it end to end at no quota, and
//! the scenario's stages 0 to 5 ([`scenario`]: the seed project in `seed/`, the drafts, the card table, the
//! checks); [`built_stages`] lists them. `script` writes the agents script of a scripted pass of the scenario.

mod owner;
mod record;
mod report;
mod scenario;
mod smoke;

pub use owner::{Card, OwnerTable};
pub use record::{Check, StopReason};

use crate::util::{EXIT_ERROR, EXIT_FINDINGS, fail, root_or_default};
use anyhow::{Context, Result, bail};
use caster_contracts::CasterError;
use caster_contracts::config::{ProjectConfig, RoleModel};
use caster_contracts::engine::{EngineStatus, EngineWord, StepRecord};
use caster_contracts::ledger::LedgerLine;
use caster_contracts::owner::{AskList, Question};
use caster_contracts::state::{OwnerState, StatusSnapshot};
use chrono::{DateTime, Utc};
use owner::{Owner, owner_vars, process_env};
use record::{Heartbeat, Invocation, Record, StageRecord};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

/// The stages a run takes when `--stages` is not given.
pub const DEFAULT_STAGES: &str = "0-5";

/// How often the harness polls a real run (acceptance §1), and a scripted one.
const POLL: Duration = Duration::from_secs(10);
const POLL_SCRIPTED: Duration = Duration::from_secs(1);

/// How often the watchdog looks, and when it acts (acceptance §3).
const WATCHDOG_EVERY_SECS: u64 = 15;
const WATCHDOG_EVERY_SCRIPTED_SECS: u64 = 1;
const WATCHDOG_STALE_SECS: u64 = 300;
/// The watchdog leaves the deadline to the harness for this long before it acts on it.
const WATCHDOG_DEADLINE_GRACE_SECS: i64 = 120;
/// The watchdog ends by itself this long after the deadline.
const WATCHDOG_OUTLIVE_SECS: i64 = 1800;

/// The longest invocation `--hours` takes.
const MAX_HOURS: f64 = 168.0;

/// How long a card may stay after the harness acted on it before the run stops for a human: the engine takes an
/// owner act in at its next tick.
const CARD_GRACE: Duration = Duration::from_secs(60);

/// The share of a cap at which the harness opens no new request (acceptance §3).
pub const REQUEST_SHARE: f64 = 0.8;

/// The step records `engine status` lists per poll: all of them.
const STEP_LIMIT: u32 = 100_000;

/// The marker string of a `fake-agents` engine: the variable that names its script, compiled in only with the
/// feature.
const FAKE_AGENTS_MARKER: &[u8] = b"CASTER_ENGINE_FAKE_AGENTS";

/// The `[claude] cli` of a scripted run: a program that does not exist, so no step of it can reach Claude Code.
const NO_CLAUDE: &str = "no-claude";

/// One stage of the acceptance (acceptance §5).
#[derive(Debug, Clone, Copy)]
pub struct StageInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub shows: &'static str,
    /// The cut items the stage waits for, beyond what is pushed.
    pub waits_for: &'static [&'static str],
    /// The change that builds the stage into this harness.
    pub built_by: &'static str,
}

/// The stages, in run order (acceptance §5).
pub const STAGES: &[StageInfo] = &[
    StageInfo {
        id: "smoke",
        name: "Harness smoke",
        shows: "the harness end to end at no quota: its project, owner acts in-process, a card answered from the \
                table, the engine started held and stopped, the caps, the canary and the report",
        waits_for: &[],
        built_by: "A1",
    },
    StageInfo {
        id: "0",
        name: "Facts",
        shows: "V2, V11, F-AT, an `--agent` from `--plugin-dir` (A4)",
        waits_for: &[],
        built_by: "A2",
    },
    StageInfo {
        id: "1",
        name: "Adopt",
        shows: "`init`, the gate, `setup`, `adopt commit`, the Head, `attest-private`, `engine start`, the canary",
        waits_for: &[],
        built_by: "A2",
    },
    StageInfo {
        id: "2",
        name: "The Head",
        shows: "`request head`, intake, quote, `go`, then plan, brief, build, review, decide and merge by real \
                steps; engine §14, F-MODEL, F-MCPENV (when a step asks)",
        waits_for: &[],
        built_by: "A2",
    },
    StageInfo {
        id: "3",
        name: "Hiring",
        shows: "a basic, a visual and a review-only front; `specialist hire`; preparation with every owner act; the \
                nonce echo (S4); research under `dontAsk` (F-WEB); `hold`, `go`, `cancel`; a held front starts \
                nothing",
        waits_for: &["SP18.a"],
        built_by: "A2",
    },
    StageInfo {
        id: "4",
        name: "Requests by name",
        shows: "one request per front and one to two names, each routed and merged; no display name in a step's \
                prompt",
        waits_for: &[],
        built_by: "A2",
    },
    StageInfo {
        id: "5",
        name: "Proof",
        shows: "armed exams, proof jobs, receipts, a failing item as a MUST finding and its fix, the reviewer's \
                evidence copy, `proof show` withheld; the harness's own lanes refused EXAM_INVALID, RATCHET and \
                PROOF_MISSING; one `--loosen`",
        waits_for: &[
            "SP10.b-d", "SP11.b", "SP12.b-c", "SP13.a-b", "SP13.d", "SP14.a", "SP15.a", "SP15.d", "SP16.a",
        ],
        built_by: "A5",
    },
    StageInfo {
        id: "6",
        name: "Correction, certification",
        shows: "cut B",
        waits_for: &["cut B"],
        built_by: "cut B",
    },
];

/// A stage the harness runs. Its checks go through [`Harness::check`]; it passes when it returns `Ok` and every
/// check holds. A [`Halt`] ends the invocation.
pub trait Stage {
    fn id(&self) -> &'static str;
    fn run(&self, h: &mut Harness) -> Result<(), Halt>;
}

/// The stages this harness has code for.
pub fn built_stages() -> Vec<Box<dyn Stage>> {
    vec![
        Box::new(smoke::Smoke),
        Box::new(scenario::Facts),
        Box::new(scenario::Adopt),
        Box::new(scenario::TheHead),
        Box::new(scenario::Hiring),
        Box::new(scenario::ByName),
        Box::new(scenario::Proof),
    ]
}

/// The caps of the project's `caster.toml` (acceptance §3): each role's `(max_turns, timeout_min)`, every role on
/// sonnet.
pub const ROLE_CAPS: &[(&str, u32, u32)] = &[
    ("orchestrator", 20, 10),
    ("lane", 60, 25),
    ("fixer", 40, 10),
    ("reviewer", 20, 10),
    ("brief_writer", 20, 10),
    ("merger", 20, 10),
    ("scribe", 20, 10),
    ("digest", 20, 10),
    ("planner", 20, 10),
    ("decider", 20, 10),
];
pub const CAP_MODEL: &str = "sonnet";
pub const CAP_MAX_AGENTS: u32 = 2;
pub const CAP_STALL_MIN: u32 = 5;

/// What ends an invocation short of `done`.
#[derive(Debug, Clone, PartialEq)]
pub struct Halt {
    pub reason: StopReason,
    pub why: String,
}

impl Halt {
    pub fn new(reason: StopReason, why: impl Into<String>) -> Self {
        Self {
            reason,
            why: record::redact(&why.into()),
        }
    }

    pub fn failed(why: impl Into<String>) -> Self {
        Self::new(StopReason::Failed, why)
    }
}

impl From<anyhow::Error> for Halt {
    fn from(e: anyhow::Error) -> Self {
        Self::failed(format!("{e:#}"))
    }
}

impl From<CasterError> for Halt {
    fn from(e: CasterError) -> Self {
        Self::failed(format!("{}: {}", e.code.as_str(), e.message))
    }
}

#[derive(Debug, Clone, clap::Args)]
pub struct AcceptanceArgs {
    #[command(subcommand)]
    pub command: AcceptanceCmd,
}

#[derive(Debug, Clone, clap::Subcommand)]
pub enum AcceptanceCmd {
    /// Print the stages, the caps and the cut items each stage waits for; starts nothing.
    Plan,
    /// Run the stages: agent-run, local only; spends quota unless --scripted, and starts only with --go.
    Run(RunArgs),
    /// Hold a run's project and stop its engine; a running invocation ends at its next poll.
    Stop(StampArgs),
    /// Write a run's report again from its record and its project's ledger.
    Report(StampArgs),
    /// Write the agents script of a scripted pass of stages 0 to 5 (for `run --scripted`).
    Script(ScriptArgs),
    /// The watchdog of an invocation (`run` starts it).
    #[command(hide = true)]
    Watchdog(WatchdogArgs),
}

#[derive(Debug, Clone, clap::Args)]
pub struct RunArgs {
    /// Start the run. Without it, only the plan prints.
    #[arg(long)]
    pub go: bool,
    /// The stages, as IDs and ranges: `0-5`, `1,2`, `smoke` (default 0-5; on --resume, the run's).
    #[arg(long, value_name = "LIST")]
    pub stages: Option<String>,
    /// The wall clock of this invocation, in hours.
    #[arg(long, value_name = "H", default_value_t = 3.0)]
    pub hours: f64,
    /// The agent runs of this invocation (resumes and retries count).
    #[arg(long, value_name = "N", default_value_t = 60)]
    pub max_steps: u32,
    /// The cost of this invocation, from the step records' `total_cost_usd` (a proxy under a subscription).
    #[arg(long, value_name = "USD", default_value_t = 30.0)]
    pub budget_usd: f64,
    /// Continue the run of this stamp: the stages that passed are not run again.
    #[arg(long, value_name = "STAMP")]
    pub resume: Option<String>,
    /// The fake agents' script: the engine must be a `fake-agents` build, and no step reaches Claude Code.
    #[arg(long, value_name = "FILE", conflicts_with = "resume")]
    pub scripted: Option<PathBuf>,
    /// With --resume: copy this build's xtask, caster and caster-engine (and the plugin) into the run again
    /// before it goes on, recorded as a new build. Refused while the run's engine or another invocation runs,
    /// and for an engine that does not fit the run (a `fake-agents` one for a real run).
    #[arg(long, requires = "resume")]
    pub rebin: bool,
    /// The worktree whose `build/` holds the record; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
    /// A real run beside other sessions of the same account: caster's economy does not hold the run's steps on the
    /// account's usage window, which those sessions fill (`[quota] claude = false` in the run's user config, as a
    /// scripted run has). Recorded in the run; with --resume it applies to the run from then on. A usage-limit cut
    /// still stops the run.
    #[arg(long, conflicts_with = "scripted")]
    pub no_quota_hold: bool,
}

#[derive(Debug, Clone, clap::Args)]
pub struct StampArgs {
    /// The run's stamp (its dir under `build/acceptance/`).
    #[arg(value_name = "STAMP")]
    pub stamp: String,
    /// The worktree whose `build/` holds the record; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

#[derive(Debug, Clone, clap::Args)]
pub struct ScriptArgs {
    /// The file to write; without it, the script prints.
    #[arg(long, value_name = "FILE")]
    pub out: Option<PathBuf>,
}

#[derive(Debug, Clone, clap::Args)]
pub struct WatchdogArgs {
    #[arg(long, value_name = "DIR")]
    pub record: PathBuf,
    #[arg(long, value_name = "N")]
    pub invocation: u32,
    #[arg(long, value_name = "RFC3339")]
    pub deadline: String,
    #[arg(long, value_name = "USD")]
    pub budget_usd: f64,
    #[arg(long, value_name = "USD", default_value_t = 0.0)]
    pub base_usd: f64,
    #[arg(long, value_name = "S", default_value_t = WATCHDOG_EVERY_SECS)]
    pub every_secs: u64,
    #[arg(long, value_name = "S", default_value_t = WATCHDOG_STALE_SECS)]
    pub stale_secs: u64,
}

pub fn run(args: &AcceptanceArgs) -> ExitCode {
    match &args.command {
        AcceptanceCmd::Plan => {
            print!("{}", plan());
            ExitCode::SUCCESS
        }
        AcceptanceCmd::Run(a) => run_cmd(a),
        AcceptanceCmd::Stop(a) => stop_cmd(a),
        AcceptanceCmd::Report(a) => report_cmd(a),
        AcceptanceCmd::Script(a) => script_cmd(a),
        AcceptanceCmd::Watchdog(a) => watchdog_cmd(a),
    }
}

/// The plan: the stages, what each shows, what it waits for and whether this harness has it; the caps.
pub fn plan() -> String {
    let built: BTreeSet<&str> = built_stages().iter().map(|s| s.id()).collect();
    let mut s = String::from("acceptance plan (docs/design/acceptance.md); starts nothing\n\nstages:\n");
    for st in STAGES {
        let state = if built.contains(st.id) {
            "built".to_string()
        } else {
            format!("not built: {}", st.built_by)
        };
        s.push_str(&format!(
            "  {:>5}  {} ({state})\n         shows: {}\n",
            st.id, st.name, st.shows
        ));
        if !st.waits_for.is_empty() {
            s.push_str(&format!("         waits for: {}\n", st.waits_for.join(", ")));
        }
    }
    s.push_str(&format!("\ndefault stages: {DEFAULT_STAGES}\n\ncaps:\n"));
    s.push_str(&format!(
        "  the project's caster.toml: [engine] max_agents = {CAP_MAX_AGENTS}; every role on {CAP_MODEL}; \
         max_turns 60 for the lane, 40 for the fixer, 20 for the rest; timeout_min 25 for the lane, 10 for the \
         rest; [lane] stall_min = {CAP_STALL_MIN}\n"
    ));
    s.push_str(
        "  each invocation: --hours of wall clock (3), --max-steps agent runs (60; resumes and retries count), \
         --budget-usd from the step records' total_cost_usd (30); at 80% no new request, at a cap the project is \
         held and the engine stopped\n  a watchdog: the deadline, the budget, and a heartbeat that stops for 5 \
         minutes hold the project and stop the engine\n  quota: a usage-limit cut stops the run at once; --resume \
         continues\n",
    );
    s.push_str(
        "\nrecord: build/acceptance/<stamp>/ (run.toml, progress.log, report.toml); project: \
         <temp>/caster-acceptance/<stamp>/project\n",
    );
    s
}

/// The stage IDs of a `--stages` list, in run order: IDs and ranges of numbered stages, comma-separated.
pub fn parse_stages(list: &str) -> Result<Vec<String>> {
    let mut want = BTreeSet::new();
    for tok in list.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if let Some((a, b)) = tok.split_once('-') {
            let (a, b): (u32, u32) = (
                a.trim()
                    .parse()
                    .with_context(|| format!("{tok:?} is not a range of stages"))?,
                b.trim()
                    .parse()
                    .with_context(|| format!("{tok:?} is not a range of stages"))?,
            );
            if a > b {
                bail!("{tok:?} is not a range of stages");
            }
            for n in a..=b {
                want.insert(n.to_string());
            }
        } else {
            want.insert(tok.to_string());
        }
    }
    if want.is_empty() {
        bail!("no stage given");
    }
    if want.contains("smoke") && want.len() > 1 {
        bail!("the smoke stage adopts the project its own way and leaves it held: it runs alone");
    }
    if let Some(unknown) = want.iter().find(|id| !STAGES.iter().any(|s| s.id == id.as_str())) {
        bail!(
            "no stage {unknown:?}: the stages are {}",
            STAGES.iter().map(|s| s.id).collect::<Vec<_>>().join(", ")
        );
    }
    Ok(STAGES
        .iter()
        .filter(|s| want.contains(s.id))
        .map(|s| s.id.to_string())
        .collect())
}

/// The agent runs of a step record: its first run and every resume (a recovery, a stall, a usage-limit cut, an
/// answer, a refused output or a lint round sent back). A retry is a record of its own. Mechanical steps run no
/// agent.
pub fn agent_runs(s: &StepRecord) -> u32 {
    if s.agent.is_none() {
        return 0;
    }
    1 + s.recoveries + s.stalls + s.limit_cuts + s.wait_rounds + s.refused + s.lint_rounds
}

/// The agent runs and the cost of the step records.
pub fn usage(steps: &[StepRecord]) -> (u32, f64) {
    steps.iter().fold((0, 0.0), |(r, c), s| {
        (r + agent_runs(s), c + s.cost.as_ref().map_or(0.0, |c| c.usd_estimate))
    })
}

/// The cap an invocation reached, at `share` of each (1.0 for the caps, [`REQUEST_SHARE`] for a new request).
pub fn cap_reached(inv: &Invocation, elapsed: Duration, share: f64) -> Option<(StopReason, String)> {
    let hours = elapsed.as_secs_f64() / 3600.0;
    if hours >= inv.hours * share {
        return Some((
            StopReason::Deadline,
            format!("{:.2} h of the {} h of this invocation", hours, inv.hours),
        ));
    }
    if f64::from(inv.runs) >= f64::from(inv.max_steps) * share {
        return Some((
            StopReason::Budget,
            format!("{} agent runs of the {} of this invocation", inv.runs, inv.max_steps),
        ));
    }
    if inv.usd >= inv.budget_usd * share {
        return Some((
            StopReason::Budget,
            format!("{:.2} USD of the {} USD of this invocation", inv.usd, inv.budget_usd),
        ));
    }
    None
}

/// What the project's config lacks of §3's caps; empty when it holds them all.
pub fn missing_caps(cfg: &ProjectConfig) -> Vec<String> {
    let mut out = Vec::new();
    if cfg.engine.max_agents != CAP_MAX_AGENTS {
        out.push(format!("[engine] max_agents = {}", cfg.engine.max_agents));
    }
    if cfg.lane.stall_min != CAP_STALL_MIN {
        out.push(format!("[lane] stall_min = {}", cfg.lane.stall_min));
    }
    for (name, turns, timeout) in ROLE_CAPS {
        let Some(r) = role(cfg, name) else {
            out.push(format!("[roles.{name}] unknown"));
            continue;
        };
        if r.model != CAP_MODEL || r.max_turns != *turns || r.timeout_min != *timeout {
            out.push(format!(
                "[roles.{name}] model {:?}, max_turns {}, timeout_min {}",
                r.model, r.max_turns, r.timeout_min
            ));
        }
    }
    out
}

fn role<'a>(cfg: &'a ProjectConfig, name: &str) -> Option<&'a RoleModel> {
    let r = &cfg.roles;
    Some(match name {
        "orchestrator" => &r.orchestrator,
        "lane" => &r.lane,
        "fixer" => &r.fixer,
        "reviewer" => &r.reviewer,
        "brief_writer" => &r.brief_writer,
        "merger" => &r.merger,
        "scribe" => &r.scribe,
        "digest" => &r.digest,
        "planner" => &r.planner,
        "decider" => &r.decider,
        _ => return None,
    })
}

/// `caster.toml` with §3's caps written over it (its comments do not survive).
pub fn with_caps(text: &str) -> Result<String> {
    let mut doc: toml::Table = toml::from_str(text).context("caster.toml does not parse")?;
    let table = |doc: &mut toml::Table, key: &str| -> Result<toml::Table> {
        match doc.remove(key) {
            None => Ok(toml::Table::new()),
            Some(toml::Value::Table(t)) => Ok(t),
            Some(_) => bail!("caster.toml: `{key}` is not a table"),
        }
    };
    let mut engine = table(&mut doc, "engine")?;
    engine.insert("max_agents".into(), toml::Value::Integer(i64::from(CAP_MAX_AGENTS)));
    doc.insert("engine".into(), toml::Value::Table(engine));
    let mut lane = table(&mut doc, "lane")?;
    lane.insert("stall_min".into(), toml::Value::Integer(i64::from(CAP_STALL_MIN)));
    doc.insert("lane".into(), toml::Value::Table(lane));
    let mut roles = table(&mut doc, "roles")?;
    for (name, turns, timeout) in ROLE_CAPS {
        let mut r = toml::Table::new();
        r.insert("model".into(), toml::Value::String(CAP_MODEL.into()));
        r.insert("max_turns".into(), toml::Value::Integer(i64::from(*turns)));
        r.insert("timeout_min".into(), toml::Value::Integer(i64::from(*timeout)));
        roles.insert((*name).into(), toml::Value::Table(r));
    }
    doc.insert("roles".into(), toml::Value::Table(roles));
    toml::to_string(&doc).context("cannot render caster.toml")
}

/// Whether the binary at `path` is a `fake-agents` engine.
pub fn is_fake_engine(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|b| b.windows(FAKE_AGENTS_MARKER.len()).any(|w| w == FAKE_AGENTS_MARKER))
}

/// The process guards of acceptance §2.2: no marker but the agent session's, and neither the worktree nor the
/// current directory in a caster project.
fn guards(root: &Path, env: &BTreeMap<String, String>) -> Result<()> {
    let found = owner::forbidden_markers(env);
    if !found.is_empty() {
        bail!(
            "refusing to run with {} set: no engine step, lane, sandbox or plugin session runs the harness",
            found.join(", ")
        );
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| root.to_path_buf());
    for dir in [root, cwd.as_path()] {
        if let Some(cfg) = owner::project_above(dir) {
            bail!(
                "refusing to run from {}: {} makes it a caster project",
                dir.display(),
                cfg.display()
            );
        }
    }
    Ok(())
}

fn run_cmd(args: &RunArgs) -> ExitCode {
    if !args.go {
        print!("{}", plan());
        eprintln!("acceptance: --go starts the run; it spends quota unless --scripted");
        return ExitCode::from(EXIT_ERROR);
    }
    let root = root_or_default(args.root.as_deref());
    let env = process_env();
    let checked = (|| {
        if !(args.hours.is_finite()
            && (0.0..=MAX_HOURS).contains(&args.hours)
            && args.budget_usd.is_finite()
            && args.budget_usd >= 0.0)
        {
            bail!("--hours takes 0 to {MAX_HOURS}, and --budget-usd a number of zero or more");
        }
        guards(&root, &env)
    })();
    if let Err(e) = checked {
        return fail("acceptance", &e);
    }
    let stamp = match &args.resume {
        Some(stamp) => stamp.clone(),
        None => match create_run(&root, args, &env) {
            Ok(stamp) => stamp,
            Err(e) => return fail("acceptance", &e),
        },
    };
    if let Err(e) = record::valid_stamp(&stamp) {
        return fail("acceptance", &e);
    }
    let dir = record::record_dir(&root, &stamp);
    if args.no_quota_hold
        && args.resume.is_some()
        && let Err(e) = quota_off_run(&dir)
    {
        return fail("acceptance", &e);
    }
    let copy = record::bin(&dir, "xtask");
    let me = std::env::current_exe().ok();
    if me.as_deref().is_some_and(|m| caster_op::same_path(m, &copy)) {
        if args.rebin {
            return fail(
                "acceptance",
                &anyhow::anyhow!(
                    "--rebin copies a build into the run: run it from that build's xtask (`cargo run -p xtask \
                     --locked -- acceptance run --go --resume {stamp} --rebin`), not from the run's own copy"
                ),
            );
        }
        return match invocation(&root, &stamp, args) {
            Ok(StopReason::Done) => ExitCode::SUCCESS,
            Ok(_) => ExitCode::from(EXIT_FINDINGS),
            Err(e) => fail("acceptance", &e),
        };
    }
    if args.rebin
        && let Err(e) = rebin_run(&root, &dir, &env)
    {
        return fail("acceptance", &e);
    }
    exec_copy(&root, &dir, &stamp, args)
}

/// `--rebin` from this build: the run's record, its owner, the build's binaries and the worktree it was built
/// from, handed to [`rebin`]. The three binaries must sit together, beside this xtask: one build, whose
/// worktree's HEAD the record names.
fn rebin_run(root: &Path, dir: &Path, env: &BTreeMap<String, String>) -> Result<()> {
    let mut rec = Record::load(dir)?;
    guards(Path::new(&rec.root), env)?;
    record::install_redactor(dir);
    let sources = source_bins(root)?;
    let home = sources
        .iter()
        .find(|(n, _)| *n == "xtask")
        .and_then(|(_, p)| p.parent())
        .context("cannot locate the xtask binary")?;
    for (name, path) in &sources {
        if !path.parent().is_some_and(|p| caster_op::same_path(p, home)) {
            bail!(
                "refusing --rebin: {} is not beside this xtask in {}: build the binaries with `cargo build \
                 --workspace --bins --locked` where this xtask was built",
                name,
                home.display()
            );
        }
    }
    let owner = owner_of(dir, &rec, env);
    let built_from = worktree_commit(&crate::util::workspace_root());
    rebin(dir, &mut rec, &sources, || engine_live(&owner), built_from)?;
    Ok(())
}

/// Whether the run's engine runs, from `engine status` on its project, once that is the run's own project (its
/// nonce and its origin); a project not adopted has none.
fn engine_live(owner: &Owner) -> Result<bool> {
    if !owner.project.join("caster.toml").is_file() {
        return Ok(false);
    }
    let ctx = owner
        .ctx()
        .map_err(|e| anyhow::anyhow!("{}: {}", e.code.as_str(), e.message))?;
    owner.verify(Some(&ctx))?;
    let out = caster::registry()
        .run_json(&ctx, "engine.status", json!({"limit": 1}))
        .map_err(|e| anyhow::anyhow!("{}: {}", e.code.as_str(), e.message))?;
    let status: EngineStatus = serde_json::from_value(out.json).context("engine status: unexpected output")?;
    Ok(status.live)
}

/// Another invocation of the run that beat within the watchdog's window, `(n, when)`: it still runs.
fn live_invocation(dir: &Path) -> Option<(u32, DateTime<Utc>)> {
    match record::read_heartbeat(dir) {
        Some(Heartbeat::Beat(n, at))
            if (Utc::now() - at).num_seconds() < i64::try_from(WATCHDOG_STALE_SECS).unwrap_or(i64::MAX) =>
        {
            Some((n, at))
        }
        _ => None,
    }
}

/// Refuses an engine that does not fit the run: a scripted run's no-quota guarantee rests on a `fake-agents`
/// engine, and a real run must not take the one a test build leaves.
fn check_engine_fits(engine: &Path, scripted: bool) -> Result<()> {
    let fake = is_fake_engine(engine);
    if scripted && !fake {
        bail!(
            "--scripted needs a `fake-agents` engine, and {} is not one: build it with `cargo build -p \
             caster-engine --features fake-agents --locked` (or `cargo test -p caster-engine --no-run --locked`)",
            engine.display()
        );
    }
    if !scripted && fake {
        bail!(
            "{} is a `fake-agents` engine (a test build leaves one), and this run is real: build it plain with \
             `cargo build --workspace --bins --locked` first",
            engine.display()
        );
    }
    Ok(())
}

/// What `--rebin` stages and sets aside, beside `bin/` and `plugin/` in the record dir.
const REBIN_STAGED: &str = "rebin.new";
const REBIN_ASIDE: &str = "rebin.old-";

/// Copies a build into the run (acceptance §1, `--rebin`): `sources` (xtask, caster, caster-engine) go into
/// `bin/` again and the plugin is materialised again (its files from this xtask's build, its paths naming
/// `bin/caster`), the way the run was made; then the record keeps the new hashes as `bins` and as a new
/// [`record::BinariesRecord`] after the earlier ones (the first build's is written from the record when it has
/// none), and `progress.log` says so. `built_from` is the HEAD of the worktree the build came from, and whether
/// it had changes.
///
/// Refused, with nothing changed, while another invocation's heartbeat is fresh, when the engine does not fit
/// the run ([`check_engine_fits`]) or while `engine_live` says the run's engine runs (or cannot tell). The new
/// files are staged first and swapped in with the old ones moved aside ([`swap_in`]); a swap or a save of the
/// record that fails moves the old ones back. Only when that fails too does `bin/` stay unlike the record, and the
/// next invocation refuses to start until a `--rebin` goes through.
pub fn rebin(
    dir: &Path,
    rec: &mut Record,
    sources: &[(&str, PathBuf)],
    engine_live: impl FnOnce() -> Result<bool>,
    built_from: (String, bool),
) -> Result<record::BinariesRecord> {
    let stamp = rec.stamp.clone();
    if let Some((n, at)) = live_invocation(dir) {
        bail!(
            "refusing --rebin: invocation {n} of run {stamp} beat at {} (a fresh heartbeat): wait for it to end, \
             or `xtask acceptance stop {stamp}`",
            at.to_rfc3339()
        );
    }
    let source = |name: &str| sources.iter().find(|(n, _)| *n == name).map(|(_, p)| p);
    if let Some(name) = record::BINS.iter().find(|name| source(name).is_none()) {
        bail!("refusing --rebin: no {name} to copy");
    }
    let engine = source("caster-engine").expect("checked above");
    check_engine_fits(engine, rec.scripted).context("refusing --rebin")?;
    match engine_live() {
        Ok(false) => {}
        Ok(true) => bail!(
            "refusing --rebin: the engine of run {stamp} is running: stop it with `xtask acceptance stop {stamp}` \
             first"
        ),
        Err(e) => bail!(
            "refusing --rebin: cannot tell whether the engine of run {stamp} runs ({e:#}): stop it with `xtask \
             acceptance stop {stamp}` first"
        ),
    }

    // Stage the build and its plugin beside the run's, so a copy that fails changes nothing. What an earlier
    // `--rebin` staged or set aside (an old binary still running on Windows) goes first, as far as it can.
    let staged = dir.join(REBIN_STAGED);
    let aside = dir.join(format!("{REBIN_ASIDE}{}", Utc::now().format("%Y%m%dT%H%M%S%.3fZ")));
    // `every_aside`: every dir an earlier `--rebin` set aside too, not only this one's.
    let sweep = |every_aside: bool| {
        let _ = std::fs::remove_dir_all(&staged);
        let _ = std::fs::remove_dir_all(&aside);
        if every_aside {
            let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
            for old in entries.filter(|e| e.file_name().to_string_lossy().starts_with(REBIN_ASIDE)) {
                let _ = std::fs::remove_dir_all(old.path());
            }
        }
    };
    sweep(true);
    // A failure drops what it staged, and the aside dir only once it is empty: old files that could not be moved
    // back stay there.
    let drop_staged = || {
        let _ = std::fs::remove_dir_all(&staged);
        let _ = std::fs::remove_dir(&aside);
    };
    let exe = std::env::consts::EXE_SUFFIX;
    let copied = (|| -> Result<BTreeMap<String, String>> {
        std::fs::create_dir_all(staged.join("bin"))?;
        let mut bins = BTreeMap::new();
        for name in record::BINS {
            let from = source(name).expect("checked above");
            let to = staged.join("bin").join(format!("{name}{exe}"));
            std::fs::copy(from, &to).with_context(|| format!("cannot copy {} to {}", from.display(), to.display()))?;
            bins.insert((*name).to_string(), record::file_sha256(&to)?);
        }
        materialise_plugin(dir, &staged.join("plugin"))?;
        Ok(bins)
    })();
    let bins = match copied {
        Ok(b) => b,
        Err(e) => {
            drop_staged();
            return Err(e.context("--rebin: the run is unchanged"));
        }
    };

    // Swap them in, xtask first; then the record.
    let mut pairs: Vec<(PathBuf, PathBuf)> = record::BINS
        .iter()
        .map(|name| (staged.join("bin").join(format!("{name}{exe}")), record::bin(dir, name)))
        .collect();
    pairs.push((staged.join("plugin"), dir.join("plugin")));
    let moved = match swap_in(&pairs, &aside) {
        Ok(m) => m,
        Err(e) => {
            drop_staged();
            return Err(e.context("--rebin"));
        }
    };
    let mut next = rec.clone();
    if next.binaries.is_empty() {
        next.binaries.push(record::BinariesRecord {
            n: 1,
            at: next.invocation.first().and_then(|i| i.started),
            from_invocation: 1,
            commit: next.commit.clone(),
            dirty: next.dirty,
            bins: next.bins.clone(),
        });
    }
    let entry = record::BinariesRecord {
        n: u32::try_from(next.binaries.len() + 1).unwrap_or(u32::MAX),
        at: Some(Utc::now()),
        from_invocation: u32::try_from(next.invocation.len() + 1).unwrap_or(u32::MAX),
        commit: built_from.0,
        dirty: built_from.1,
        bins: bins.clone(),
    };
    next.binaries.push(entry.clone());
    next.bins = bins;
    if let Err(e) = next.save(dir) {
        let state = restore(&moved).map_or_else(|r| unrestored(&r), |()| UNCHANGED.to_string());
        drop_staged();
        return Err(e.context(format!("--rebin: cannot save run.toml; {state}")));
    }
    sweep(false);
    *rec = next;
    let short = |name: &str| entry.bins.get(name).map_or("?", |s| &s[..s.len().min(8)]).to_string();
    record::progress(
        dir,
        &format!(
            "rebin: bin/ holds build {} from {}{} (xtask {}, caster {}, caster-engine {}); invocation {} runs on it",
            entry.n,
            entry.commit,
            if entry.dirty { ", with changes" } else { "" },
            short("xtask"),
            short("caster"),
            short("caster-engine"),
            entry.from_invocation
        ),
    );
    Ok(entry)
}

const UNCHANGED: &str = "the run is unchanged";

/// What a `--rebin` that could not move the old files back leaves.
fn unrestored(e: &anyhow::Error) -> String {
    format!(
        "{e:#}: bin/ and plugin/ no longer match run.toml, and the next invocation refuses to start until a \
         `--rebin` goes through"
    )
}

/// A file or dir of the run that [`swap_in`] replaced, and where its old one went (none when it had none).
#[derive(Debug)]
struct Moved {
    at: PathBuf,
    old: Option<PathBuf>,
}

/// Moves each `(new, target)` pair in, the old target moved aside into `aside` first: Windows renames a running
/// exe (the last invocation's watchdog runs `bin/xtask` for a few seconds after it ends) but neither replaces
/// nor deletes it. On a failure it moves back what it moved, and its error says whether the run is unchanged.
fn swap_in(pairs: &[(PathBuf, PathBuf)], aside: &Path) -> Result<Vec<Moved>> {
    let mut moved: Vec<Moved> = Vec::new();
    for (new, target) in pairs {
        let step = (|| -> Result<Moved> {
            let name = target.file_name().context("a target with no name")?;
            let old = if std::fs::symlink_metadata(target).is_ok() {
                std::fs::create_dir_all(aside)?;
                let old = aside.join(name);
                std::fs::rename(target, &old).with_context(|| format!("cannot move {} aside", target.display()))?;
                Some(old)
            } else {
                None
            };
            if let Err(e) = std::fs::rename(new, target) {
                let back = old.as_ref().map_or(Ok(()), |o| std::fs::rename(o, target));
                let e = anyhow::Error::from(e).context(format!("cannot move the new {} in", target.display()));
                return Err(match back {
                    Ok(()) => e,
                    Err(b) => e.context(format!("and cannot move the old one back ({b})")),
                });
            }
            Ok(Moved {
                at: target.clone(),
                old,
            })
        })();
        match step {
            Ok(m) => moved.push(m),
            Err(e) => {
                let state = restore(&moved).map_or_else(|r| unrestored(&r), |()| UNCHANGED.to_string());
                return Err(e.context(state));
            }
        }
    }
    Ok(moved)
}

/// Moves back what [`swap_in`] moved, last first.
fn restore(moved: &[Moved]) -> Result<()> {
    let mut failed = Vec::new();
    for m in moved.iter().rev() {
        let back = (|| -> std::io::Result<()> {
            match std::fs::symlink_metadata(&m.at) {
                Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&m.at)?,
                Ok(_) => std::fs::remove_file(&m.at)?,
                Err(_) => {}
            }
            match &m.old {
                Some(old) => std::fs::rename(old, &m.at),
                None => Ok(()),
            }
        })();
        if let Err(e) = back {
            failed.push(format!("{} ({e})", m.at.display()));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        bail!("cannot move back {}", failed.join(", "))
    }
}

/// Sets `[quota] claude = false` in a run's user config table.
fn set_quota_off(config: &mut toml::Table) {
    let quota = config
        .entry("quota")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if let toml::Value::Table(t) = quota {
        t.insert("claude".into(), toml::Value::Boolean(false));
    } else {
        let mut t = toml::Table::new();
        t.insert("claude".into(), toml::Value::Boolean(false));
        *quota = toml::Value::Table(t);
    }
}

/// `--no-quota-hold` on a resumed run: its user config gets `[quota] claude = false` and its record says so. It runs
/// in the invoking build, before the run's copy takes over, so a copy that predates the flag still runs under it.
pub fn quota_off_run(dir: &Path) -> Result<()> {
    let path = dir.join("config.toml");
    let text = std::fs::read_to_string(&path).with_context(|| format!("no run config at {}", path.display()))?;
    let mut config: toml::Table = toml::from_str(&text).with_context(|| format!("{} is not TOML", path.display()))?;
    set_quota_off(&mut config);
    std::fs::write(&path, toml::to_string(&config)?).with_context(|| format!("cannot write {}", path.display()))?;
    let mut rec = Record::load(dir)?;
    if !rec.quota_off {
        rec.quota_off = true;
        rec.save(dir)?;
    }
    Ok(())
}

/// Runs the copied xtask with `--resume <stamp>` and this invocation's caps, and exits with its code.
fn exec_copy(root: &Path, dir: &Path, stamp: &str, args: &RunArgs) -> ExitCode {
    let copy = record::bin(dir, "xtask");
    if !copy.is_file() {
        return fail(
            "acceptance",
            &anyhow::anyhow!("no run {stamp}: {} is missing", copy.display()),
        );
    }
    let mut cmd = Command::new(&copy);
    cmd.args(["acceptance", "run", "--go", "--resume", stamp])
        .arg("--root")
        .arg(root)
        .args(["--hours", &args.hours.to_string()])
        .args(["--max-steps", &args.max_steps.to_string()])
        .args(["--budget-usd", &args.budget_usd.to_string()]);
    if let Some(s) = &args.stages {
        cmd.args(["--stages", s]);
    }
    match cmd.status() {
        Ok(s) => ExitCode::from(s.code().map_or(EXIT_ERROR, |c| u8::try_from(c).unwrap_or(EXIT_ERROR))),
        Err(e) => fail("acceptance", &anyhow::anyhow!("cannot run {}: {e}", copy.display())),
    }
}

/// A fresh nonce: `bytes` of digest over a seed with the OS's randomness (`RandomState`), the time and the pid.
fn nonce(seed: &str, bytes: usize) -> String {
    use sha2::Digest;
    let salt = std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), seed);
    let text = format!(
        "{seed}|{salt:x}|{}|{:?}",
        std::process::id(),
        std::time::SystemTime::now()
    );
    hex::encode(&sha2::Sha256::digest(text.as_bytes())[..bytes.min(32)])
}

/// Makes a new run's record: the dir, the copied binaries, the user config, the plugin, the script and
/// `run.toml`. Returns its stamp. The project is made by the copy's first invocation.
fn create_run(root: &Path, args: &RunArgs, env: &BTreeMap<String, String>) -> Result<String> {
    let stages = parse_stages(args.stages.as_deref().unwrap_or(DEFAULT_STAGES))?;
    let script = match &args.scripted {
        Some(f) => {
            let text = std::fs::read_to_string(f).with_context(|| format!("cannot read {}", f.display()))?;
            serde_json::from_str::<Value>(&text).with_context(|| format!("{} is not JSON", f.display()))?;
            Some(text)
        }
        None => None,
    };
    let bins = source_bins(root)?;
    if script.is_some() {
        let engine = &bins.iter().find(|(n, _)| *n == "caster-engine").expect("listed").1;
        check_engine_fits(engine, true)?;
    }
    let parent = root.join("build").join("acceptance");
    std::fs::create_dir_all(&parent).with_context(|| format!("cannot create {}", parent.display()))?;
    let base = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let mut stamp = base.clone();
    let mut k = 1;
    let dir = loop {
        let dir = record::record_dir(root, &stamp);
        match std::fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && k < 100 => {
                k += 1;
                stamp = format!("{base}-{k}");
            }
            Err(e) => return Err(e).with_context(|| format!("cannot create {}", dir.display())),
        }
    };
    let made = fill_run(root, &dir, &stamp, stages, script.as_deref(), &bins, env).and_then(|()| {
        if args.no_quota_hold {
            quota_off_run(&dir)?;
            record::progress(
                &dir,
                &format!("run {stamp}: the economy does not hold its steps (--no-quota-hold)"),
            );
        }
        Ok(())
    });
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    made.map(|()| stamp)
}

/// The invoking build's binaries, which a run copies into its `bin/`: this xtask, and `caster` and
/// `caster-engine` beside it (else in the root's target dir).
fn source_bins(root: &Path) -> Result<Vec<(&'static str, PathBuf)>> {
    record::BINS
        .iter()
        .map(|name| {
            let path = if *name == "xtask" {
                std::env::current_exe().context("cannot locate the xtask binary")
            } else {
                crate::util::workspace_bin(root, name)
                    .with_context(|| format!("{name} is not built: run `cargo build --workspace --bins --locked`"))
            };
            path.map(|p| (*name, p))
        })
        .collect()
}

/// Writes the plugin into `into`, materialised against the run's copied `caster` (`<dir>/bin/caster`).
fn materialise_plugin(dir: &Path, into: &Path) -> Result<()> {
    let files = caster_adopt::materialise(&record::bin(dir, "caster")).map_err(|e| anyhow::anyhow!("{}", e.message))?;
    for (rel, bytes) in files {
        let Some(rel) = rel.strip_prefix("plugin/") else {
            continue;
        };
        let path = rel.split('/').fold(into.to_path_buf(), |p, s| p.join(s));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, bytes).with_context(|| format!("cannot write {}", path.display()))?;
    }
    Ok(())
}

fn fill_run(
    root: &Path,
    dir: &Path,
    stamp: &str,
    stages: Vec<String>,
    script: Option<&str>,
    bins: &[(&str, PathBuf)],
    env: &BTreeMap<String, String>,
) -> Result<()> {
    let mut rec = Record {
        stamp: stamp.to_string(),
        nonce: nonce(&format!("{}|{stamp}", dir.display()), 16),
        root: record::fwd(root),
        scripted: script.is_some(),
        quota_off: script.is_some(),
        stages,
        entrypoint: owner::get_var(env, "CLAUDE_CODE_ENTRYPOINT")
            .unwrap_or_default()
            .to_string(),
        ..Record::default()
    };
    let (commit, dirty) = worktree_commit(root);
    rec.commit = commit;
    rec.dirty = dirty;
    std::fs::create_dir_all(dir.join("bin"))?;
    for (name, from) in bins {
        let to = record::bin(dir, name);
        std::fs::copy(from, &to).with_context(|| format!("cannot copy {} to {}", from.display(), to.display()))?;
        rec.bins.insert((*name).to_string(), record::file_sha256(&to)?);
    }
    // The project goes to the system temp dir: Claude Code hands every CLAUDE.md above a session's directory to it.
    let temp_root = std::env::temp_dir().join("caster-acceptance");
    if let Some(marker) = crate::real::marker_above(&temp_root) {
        bail!(
            "refusing the project dir under {}: {} sits above it, and Claude Code would hand it to every step",
            temp_root.display(),
            marker.display()
        );
    }
    let project = temp_root.join(stamp).join("project");
    if project.exists() {
        bail!("{} exists already: the run's project must be new", project.display());
    }
    rec.project = record::fwd(&project);
    rec.origin = record::fwd(&dir.join("origin.git"));
    // The run's user config: its ops root inside the run, the plugin from `--plugin-dir` (A3); a scripted run's
    // steps name a `claude` that does not exist.
    let mut claude = toml::Table::new();
    claude.insert("plugin_dir".into(), record::fwd(&dir.join("plugin")).into());
    if script.is_some() {
        claude.insert("cli".into(), record::fwd(&record::bin(dir, NO_CLAUDE)).into());
    }
    let mut ops = toml::Table::new();
    ops.insert("root".into(), record::fwd(&dir.join("ops")).into());
    let mut config = toml::Table::new();
    config.insert("schema".into(), toml::Value::Integer(1));
    config.insert("ops".into(), toml::Value::Table(ops));
    config.insert("claude".into(), toml::Value::Table(claude));
    if rec.quota_off {
        // A scripted run spends no quota: the account's real window, which other sessions burn, must not hold its
        // engine (the economy's `hold` verdict starts no step). A real run gets the same from --no-quota-hold.
        set_quota_off(&mut config);
    }
    std::fs::write(dir.join("config.toml"), toml::to_string(&config)?)?;
    // The plugin, materialised against the copied caster.
    materialise_plugin(dir, &dir.join("plugin"))?;
    if let Some(text) = script {
        std::fs::write(dir.join("agents.json"), text)?;
    }
    rec.save(dir)?;
    record::progress(
        dir,
        &format!(
            "run {stamp} made: stages {}; {}; project {}",
            rec.stages.join(","),
            if rec.scripted {
                "scripted (fake agents, no quota)"
            } else {
                "real (spends quota)"
            },
            rec.project
        ),
    );
    Ok(())
}

/// The worktree's HEAD and whether it has changes; `unknown` outside a repository.
fn worktree_commit(root: &Path) -> (String, bool) {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    match git(&["rev-parse", "HEAD"]) {
        Some(head) if !head.is_empty() => (
            head,
            git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty()),
        ),
        _ => ("unknown".into(), false),
    }
}

/// One invocation, run from the copied xtask.
fn invocation(root: &Path, stamp: &str, args: &RunArgs) -> Result<StopReason> {
    let dir = record::record_dir(root, stamp);
    let rec = Record::load(&dir)?;
    let stages = parse_stages(&args.stages.clone().unwrap_or_else(|| rec.stages.join(",")))?;
    let mut h = Harness::open(dir, rec, &process_env(), args)?;
    let (reason, why) = match h.spawn_watchdog().and_then(|()| h.run_stages(&stages)) {
        Ok(()) => (StopReason::Done, String::new()),
        Err(halt) => (halt.reason, halt.why),
    };
    h.finish(reason, &why)
}

/// What one poll read.
#[derive(Debug, Clone, Default)]
pub struct Poll {
    pub status: EngineStatus,
    pub owner: OwnerState,
    pub questions: Vec<Question>,
    pub cards: Vec<Card>,
}

/// A running invocation: the record, the owner, the caps and the stage under way. Stages drive the run through
/// it.
pub struct Harness {
    pub dir: PathBuf,
    pub rec: Record,
    pub owner: Owner,
    /// The owner's judgment of the cards; a stage fills it from its own seed.
    pub table: OwnerTable,
    inv: usize,
    started: Instant,
    poll: Duration,
    checks: Vec<Check>,
    /// The cards acted on, with when: one still there after [`CARD_GRACE`] stops the run.
    acted: BTreeMap<String, Instant>,
    /// The `cant_tell` cards left to the owner, each written to the progress log once.
    left: BTreeSet<String>,
    last_next: String,
    /// The last failure to save `run.toml`: an invocation that lost its record does not end `done`.
    save_error: Option<String>,
}

impl Harness {
    fn open(dir: PathBuf, mut rec: Record, env: &BTreeMap<String, String>, args: &RunArgs) -> Result<Self> {
        guards(Path::new(&rec.root), env)?;
        record::install_redactor(&dir);
        // One invocation at a time: another one that beat within the watchdog's window still runs.
        if let Some((n, at)) = live_invocation(&dir) {
            bail!(
                "invocation {n} of this run beat at {}: wait for it to end, or `xtask acceptance stop {}`",
                at.to_rfc3339(),
                rec.stamp
            );
        }
        // The run's binaries are the ones it copied: a scripted run's no-quota guarantee rests on its engine.
        for (name, sha) in &rec.bins {
            let now = record::file_sha256(&record::bin(&dir, name))?;
            if &now != sha {
                bail!("bin/{name} changed since the run was made (sha256 {now}, recorded {sha})");
            }
        }
        let agents = rec.scripted.then(|| dir.join("agents.json"));
        let owner = Owner {
            project: rec.project_dir(),
            nonce: rec.nonce.clone(),
            origin: PathBuf::from(&rec.origin),
            vars: owner_vars(env, &dir.join("bin"), &dir.join("config.toml"), agents.as_deref()),
        };
        let n = u32::try_from(rec.invocation.len() + 1).unwrap_or(u32::MAX);
        rec.invocation.push(Invocation {
            n,
            started: Some(Utc::now()),
            hours: args.hours,
            max_steps: args.max_steps,
            budget_usd: args.budget_usd,
            ..Invocation::default()
        });
        let poll = if rec.scripted { POLL_SCRIPTED } else { POLL };
        let mut h = Self {
            inv: rec.invocation.len() - 1,
            dir,
            rec,
            owner,
            table: OwnerTable::default(),
            started: Instant::now(),
            poll,
            checks: Vec::new(),
            acted: BTreeMap::new(),
            left: BTreeSet::new(),
            last_next: String::new(),
            save_error: None,
        };
        if h.adopted() && h.rec.project_created {
            h.owner.verify(None)?;
            let steps = h.steps().unwrap_or_default();
            let (runs, usd) = usage(&steps);
            let inv = h.invocation_mut();
            inv.base_runs = runs;
            inv.base_usd = usd;
        }
        h.save();
        h.heartbeat();
        let inv = h.invocation().clone();
        h.progress(&format!(
            "invocation {} of run {}: {} h, {} agent runs, {} USD",
            inv.n, h.rec.stamp, inv.hours, inv.max_steps, inv.budget_usd
        ));
        Ok(h)
    }

    fn invocation(&self) -> &Invocation {
        &self.rec.invocation[self.inv]
    }

    fn invocation_mut(&mut self) -> &mut Invocation {
        &mut self.rec.invocation[self.inv]
    }

    fn n(&self) -> u32 {
        self.invocation().n
    }

    fn save(&mut self) {
        if let Err(e) = self.rec.save(&self.dir) {
            eprintln!("acceptance: cannot save run.toml: {e:#}");
            self.save_error = Some(format!("{e:#}"));
        }
    }

    fn heartbeat(&self) {
        record::write_heartbeat(&self.dir, &Heartbeat::Beat(self.n(), Utc::now()));
    }

    /// Appends a line to `progress.log`, which the agent reads while the run goes on.
    pub fn progress(&self, line: &str) {
        record::progress(&self.dir, line);
    }

    pub fn project(&self) -> &Path {
        &self.owner.project
    }

    /// Whether the project has a `caster.toml`.
    pub fn adopted(&self) -> bool {
        self.project().join("caster.toml").is_file()
    }

    pub fn scripted(&self) -> bool {
        self.rec.scripted
    }

    /// Writes a file of the project, by path relative to it.
    pub fn write(&self, rel: &str, text: &str) -> Result<(), Halt> {
        if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') || rel.contains(':') {
            return Err(Halt::failed(format!("{rel:?} is not a path relative to the project")));
        }
        if rel.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
            return Err(Halt::failed(format!("{rel:?} is not a plain path inside the project")));
        }
        let path = rel.split('/').fold(self.project().to_path_buf(), |p, s| p.join(s));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Halt::failed(format!("cannot create {rel}: {e}")))?;
        }
        std::fs::write(&path, text).map_err(|e| Halt::failed(format!("cannot write {rel}: {e}")))
    }

    /// `git <args>` in the project, with the owner context's variables.
    pub fn git(&self, args: &[&str]) -> Result<String, Halt> {
        Ok(self.owner.git(args)?)
    }

    /// Writes a hire draft for the front `id` from caster's template `kind` into the project's `build/hire/<id>/`
    /// (`specialist.toml` with the template's config block and `extra` after it, and `hire.toml`).
    pub fn draft(
        &self,
        id: &str,
        kind: &str,
        section: &caster_contracts::config::SpecialistSection,
        extra: &str,
    ) -> Result<(), Halt> {
        let block = caster_templates::specialist_template(kind, id, section)
            .map_err(|e| Halt::failed(format!("the {kind} template: {}", e.message)))?
            .config_block;
        self.write(&format!("build/hire/{id}/specialist.toml"), &format!("{block}{extra}"))?;
        self.write(
            &format!("build/hire/{id}/hire.toml"),
            &format!("template = \"{kind}\"\n"),
        )
    }

    /// A read op on the project, parsed as `T`.
    pub fn read<T: DeserializeOwned>(&self, name: &str, input: Value) -> Result<T, Halt> {
        let ctx = self.owner.ctx()?;
        let out = caster::registry().run_json(&ctx, name, input)?;
        serde_json::from_value(out.json).map_err(|e| Halt::failed(format!("{name}: unexpected output: {e}")))
    }

    /// An op that is not an owner act (`init`, `setup`, `adopt commit`, `ask add`, ...), on the run's own project
    /// only.
    pub fn op(&mut self, name: &str, input: Value) -> Result<Value, Halt> {
        let effect = caster::registry()
            .get(name)
            .map(|e| e.effect)
            .ok_or_else(|| Halt::failed(format!("no op {name}")))?;
        if effect == caster_op::Effect::Owner {
            return Err(Halt::failed(format!(
                "{name} is an owner act: make it with Harness::act"
            )));
        }
        let ctx = self.owner.ctx()?;
        if effect != caster_op::Effect::Read {
            self.owner.verify(Some(&ctx))?;
        }
        let out = caster::registry().run_json(&ctx, name, input)?;
        self.progress(&format!("op {name}: ok"));
        Ok(out.json)
    }

    /// An owner act, in-process on the owner context, for `card` (`stage` when the stage itself makes it):
    /// checked against the run's project first, recorded with its card either way. A refused act fails the stage.
    pub fn act(&mut self, card: &str, name: &str, input: Value) -> Result<Value, Halt> {
        let effect = caster::registry().get(name).map(|e| e.effect);
        if effect != Some(caster_op::Effect::Owner) {
            return Err(Halt::failed(format!("{name} is not an owner act")));
        }
        let ctx = self.owner.ctx()?;
        self.owner.verify(Some(&ctx))?;
        let result = caster::registry().run_json(&ctx, name, input.clone());
        let mut args = record::redact(&input.to_string());
        if args.len() > 240 {
            let cut = (0..=240).rev().find(|i| args.is_char_boundary(*i)).unwrap_or(0);
            args.truncate(cut);
            args.push_str("...");
        }
        let mut rec = record::ActRecord {
            at: Some(Utc::now()),
            invocation: self.n(),
            card: card.to_string(),
            op: name.to_string(),
            args,
            ..record::ActRecord::default()
        };
        let out = match result {
            Ok(r) => {
                rec.ok = true;
                Ok(r.json)
            }
            Err(e) => {
                rec.code = e.code.as_str().to_string();
                Err(Halt::failed(format!(
                    "the owner act {name} for {card} was refused: {}: {}",
                    rec.code, e.message
                )))
            }
        };
        self.progress(&format!(
            "owner act {name} for {card}: {}",
            if rec.ok { "ok".to_string() } else { rec.code.clone() }
        ));
        self.rec.act.push(rec);
        self.save();
        out
    }

    /// Opens a request to `to` (`head` or specialists' names), unless 80% of a cap is used (acceptance §3).
    pub fn open_request(&mut self, to: &[&str], text: &str) -> Result<String, Halt> {
        self.account()?;
        if let Some((reason, why)) = cap_reached(self.invocation(), self.started.elapsed(), REQUEST_SHARE) {
            return Err(Halt::new(reason, format!("80% of a cap: no new request ({why})")));
        }
        let out = self.act("stage", "request", json!({"to": to, "text": text}))?;
        Ok(out["act"]["request"].as_str().unwrap_or_default().to_string())
    }

    /// The project's config with §3's caps written over it.
    pub fn apply_caps(&self) -> Result<(), Halt> {
        let path = self.project().join("caster.toml");
        let text = std::fs::read_to_string(&path).map_err(|e| Halt::failed(format!("caster.toml: {e}")))?;
        std::fs::write(&path, with_caps(&text)?).map_err(|e| Halt::failed(format!("caster.toml: {e}")))
    }

    /// Starts the engine unless it runs, after checking that the trusted config holds §3's caps.
    pub fn ensure_engine(&mut self) -> Result<(), Halt> {
        let status: EngineStatus = self.read("engine.status", json!({"limit": 1}))?;
        if status.live {
            return Ok(());
        }
        let ctx = self.owner.ctx()?;
        let missing = missing_caps(&ctx.project()?.config);
        if !missing.is_empty() {
            return Err(Halt::failed(format!(
                "the project's config lacks the caps of acceptance §3: {}",
                missing.join("; ")
            )));
        }
        self.act("harness", "engine.start", json!({}))?;
        Ok(())
    }

    /// Stops an engine that runs as the invocation starts, which an earlier invocation left (its end and the
    /// watchdog stop it, so this is rare), so that the stages' [`Self::ensure_engine`] starts this invocation's own.
    /// The engine counts an action's failures from its own start, so only a new start retries what an earlier run
    /// left to the owner, as the owner's `engine start` does; the stages' waits count from that start too.
    fn stop_earlier_engine(&mut self) -> Result<(), Halt> {
        if !self.adopted() {
            return Ok(());
        }
        let status: EngineStatus = self.read("engine.status", json!({"limit": 1}))?;
        if !status.live {
            return Ok(());
        }
        self.progress(&format!(
            "the engine an earlier invocation left running (pid {}) stops: this invocation starts its own",
            status.pid.unwrap_or_default()
        ));
        self.act("resume", "engine.stop", json!({"wait": 30}))?;
        if self.read::<EngineStatus>("engine.status", json!({"limit": 1}))?.live {
            return Err(Halt::failed(format!(
                "the engine an earlier invocation left running did not stop: stop it with `xtask acceptance stop {}`",
                self.rec.stamp
            )));
        }
        Ok(())
    }

    fn steps(&self) -> Result<Vec<StepRecord>, Halt> {
        Ok(self
            .read::<EngineStatus>("engine.status", json!({"limit": STEP_LIMIT}))?
            .steps)
    }

    /// The invocation's agent runs and cost, from the step records.
    fn account(&mut self) -> Result<(), Halt> {
        if !self.adopted() {
            return Ok(());
        }
        let (runs, usd) = usage(&self.steps()?);
        let inv = self.invocation_mut();
        inv.runs = runs.saturating_sub(inv.base_runs);
        inv.usd = (usd - inv.base_usd).max(0.0);
        Ok(())
    }

    /// The caps, now: the deadline, the agent runs, the budget.
    fn caps_now(&mut self) -> Result<(), Halt> {
        self.account()?;
        match cap_reached(self.invocation(), self.started.elapsed(), 1.0) {
            Some((reason, why)) => Err(Halt::new(reason, why)),
            None => Ok(()),
        }
    }

    /// The ledger of the project.
    pub fn ledger(&self) -> Result<Vec<LedgerLine>, Halt> {
        let ctx = self.owner.ctx()?;
        let ops = ctx.project()?.ops_dir.clone();
        let ledger = caster_io::ledger::Ledger::open(&ops)?;
        Ok(ledger.read(&caster_io::ledger::Filter::default())?)
    }

    /// One poll (acceptance §1): the heartbeat, a stop request, `engine status` (the usage limit and the caps),
    /// `next`, `owner state` and the open questions; each card answered from the table, an unknown one ending the
    /// invocation as `needs-human`.
    pub fn poll(&mut self) -> Result<Poll, Halt> {
        self.heartbeat();
        let stop_file = self.dir.join(record::STOP_FILE);
        if stop_file.exists() {
            let by = std::fs::read_to_string(&stop_file).unwrap_or_default();
            let by = by.trim();
            return Err(Halt::failed(format!(
                "stopped by {}",
                if by.is_empty() { "`xtask acceptance stop`" } else { by }
            )));
        }
        let status: EngineStatus = self.read("engine.status", json!({"limit": STEP_LIMIT}))?;
        let (runs, usd) = usage(&status.steps);
        {
            let inv = self.invocation_mut();
            inv.runs = runs.saturating_sub(inv.base_runs);
            inv.usd = (usd - inv.base_usd).max(0.0);
        }
        if status.state == EngineWord::Limited {
            return Err(Halt::new(
                StopReason::UsageLimit,
                format!("the engine is limited: {}", status.reason),
            ));
        }
        let since = self.invocation().started;
        let lines = self.ledger()?;
        if let Some(cut) = lines
            .iter()
            .rev()
            .find(|l| l.event.kind() == "cut" && since.is_some_and(|s| l.ts >= s))
        {
            return Err(Halt::new(
                StopReason::UsageLimit,
                format!("a usage cut at {}", cut.ts.to_rfc3339()),
            ));
        }
        if let Some((reason, why)) = cap_reached(self.invocation(), self.started.elapsed(), 1.0) {
            return Err(Halt::new(reason, why));
        }
        let next: Value = self.read("next", json!({"limit": 3}))?;
        let line = format!(
            "next: {} {}",
            next["verdict"].as_str().unwrap_or("?"),
            next["actions"][0]["kind"].as_str().unwrap_or("-")
        );
        if line != self.last_next {
            self.progress(&format!("{line}; engine {}", status.state.as_str()));
            self.last_next = line;
        }
        let owner: OwnerState = self.read("owner.state", json!({}))?;
        let asks: AskList = self.read("ask.list", json!({"open": true, "limit": 100}))?;
        // The machine card (specialists §8): `next` above computed the state afresh and stored it, so this read of
        // the full snapshot is that state, the engine's machine queue included.
        let full: StatusSnapshot = self.read("status", json!({"full": true}))?;
        let cards = owner::cards(
            &owner,
            &asks.questions,
            &owner::cant_tell_questions(&lines, &status.steps),
            full.machine.as_ref(),
        );
        for card in &cards {
            let label = card.label();
            // A review's cant_tell card asks the owner's own reading of the evidence, which the table never fakes;
            // nothing waits on it, so the run goes on and the record names it (specialists §7.8).
            if let Card::CantTell { .. } = card {
                if self.left.insert(label.clone()) {
                    self.progress(&format!(
                        "left to the owner: {label}: a review's cant_tell card, which nothing waits on"
                    ));
                }
                continue;
            }
            let Some((op, input)) = self.table.act(card) else {
                return Err(Halt::new(
                    StopReason::NeedsHuman,
                    format!("a card the table does not know: {label}"),
                ));
            };
            // A card acted on may stay until the engine's next tick takes the act in; past the grace it is stuck.
            // The machine card stays until its jobs start, which may wait for a lease another lane holds: the act
            // let its jobs go once, and a job the engine queues later is another card.
            if let Some(at) = self.acted.get(&label) {
                if at.elapsed() < CARD_GRACE || matches!(card, Card::Machine { .. }) {
                    continue;
                }
                return Err(Halt::new(
                    StopReason::NeedsHuman,
                    format!("the card stayed {} s after its act: {label}", at.elapsed().as_secs()),
                ));
            }
            // A quote's go lets new work in: not past 80% of a cap (acceptance §3).
            if matches!(card, Card::Quote { .. })
                && let Some((reason, why)) = cap_reached(self.invocation(), self.started.elapsed(), REQUEST_SHARE)
            {
                return Err(Halt::new(
                    reason,
                    format!("80% of a cap: the quote is not let in ({why}): {label}"),
                ));
            }
            self.acted.insert(label.clone(), Instant::now());
            self.act(&label, op, input)?;
        }
        self.save();
        Ok(Poll {
            status,
            owner,
            questions: asks.questions,
            cards,
        })
    }

    /// Polls until `cond` holds or `timeout` passes (a failure).
    pub fn wait_until(
        &mut self,
        what: &str,
        timeout: Duration,
        mut cond: impl FnMut(&Poll) -> bool,
    ) -> Result<Poll, Halt> {
        let start = Instant::now();
        self.progress(&format!("waiting: {what}"));
        loop {
            let p = self.poll()?;
            if cond(&p) {
                return Ok(p);
            }
            if start.elapsed() >= timeout {
                return Err(Halt::failed(format!("{what}: not within {} s", timeout.as_secs())));
            }
            std::thread::sleep(self.poll);
        }
    }

    /// Records a check of the stage under way.
    pub fn check(&mut self, name: &str, ok: bool, evidence: impl Into<String>) {
        let evidence = record::redact(&evidence.into());
        self.progress(&format!("check {name}: {}", if ok { "ok" } else { "FAILED" }));
        self.checks.push(Check {
            name: name.to_string(),
            ok,
            evidence,
        });
    }

    /// Records a fact in `xtask real`'s shape (`verified`, `failed`, `observed`, `not-probed`).
    pub fn fact(&mut self, id: &str, status: &str, evidence: &str) {
        self.rec.facts.insert(
            id.to_string(),
            record::Fact {
                status: status.to_string(),
                evidence: record::redact(evidence),
            },
        );
        self.save();
    }

    /// Makes the project (acceptance §1, §2.3): a new dir in the temp dir, a git repository whose git dir holds
    /// the run's nonce, its own identity, and the run's bare repository as its only remote.
    fn make_project(&mut self) -> Result<()> {
        let project = self.project().to_path_buf();
        let parent = project.parent().context("the project has no parent dir")?;
        std::fs::create_dir_all(parent)?;
        if let Some(marker) = crate::real::marker_above(parent) {
            bail!("refusing the project dir: {} sits above it", marker.display());
        }
        std::fs::create_dir(&project)
            .with_context(|| format!("cannot make {}: the run's project must be new", project.display()))?;
        self.rec.project_created = true;
        self.save();
        let vars = &self.owner.vars;
        owner::git_in(vars, &project, &["-c", "init.defaultBranch=main", "init", "-q"])?;
        owner::git_in(vars, &project, &["config", "user.name", owner::OWNER_USER])?;
        owner::git_in(vars, &project, &["config", "user.email", "caster-acceptance@localhost"])?;
        std::fs::write(project.join(".git").join(record::NONCE_FILE), &self.rec.nonce)?;
        let origin = self.owner.origin.clone();
        owner::git_in(
            vars,
            &self.dir,
            &[
                "-c",
                "init.defaultBranch=main",
                "init",
                "-q",
                "--bare",
                &record::fwd(&origin),
            ],
        )?;
        owner::git_in(vars, &project, &["remote", "add", "origin", &record::fwd(&origin)])?;
        self.owner.verify(None)?;
        self.progress(&format!("project made: {}", record::fwd(&project)));
        Ok(())
    }

    fn canary(&mut self, when: &str) -> Result<(), Halt> {
        let dir = if self.adopted() {
            self.project().to_path_buf()
        } else {
            self.dir.clone()
        };
        let out = owner::canary(
            &record::bin(&self.dir, "caster"),
            &dir,
            &self.dir.join("config.toml"),
            &process_env(),
            caster_io::proc::agent_ancestor,
        );
        self.rec.canary.push(record::CanaryRecord {
            at: Some(Utc::now()),
            invocation: self.n(),
            when: when.to_string(),
            ok: out.ok,
            binary: out.binary.clone(),
            caps: out.caps.clone(),
        });
        self.save();
        self.progress(&format!(
            "canary ({when}): {}; {}; {}",
            if out.ok { "ok" } else { "FAILED" },
            out.binary,
            out.caps
        ));
        if out.ok {
            Ok(())
        } else {
            Err(Halt::failed(format!(
                "the canary failed ({when}): {}; {}",
                out.binary, out.caps
            )))
        }
    }

    /// The project as an invocation finds it, the canary, then the stages.
    fn run_stages(&mut self, stages: &[String]) -> Result<(), Halt> {
        if self.rec.project_created {
            self.owner.verify(None)?;
        } else {
            self.make_project()?;
        }
        self.canary("start")?;
        // Before the hold goes: an engine left running would otherwise start work before this invocation's own.
        self.stop_earlier_engine()?;
        let stop_file = self.dir.join(record::STOP_FILE);
        if self.rec.held_by_harness || stop_file.exists() {
            let _ = std::fs::remove_file(&stop_file);
            if self.adopted() {
                let state: OwnerState = self.read("owner.state", json!({}))?;
                if state.hold.active {
                    self.act("resume", "go", json!({"reason": "acceptance: the run resumes"}))?;
                }
            }
            self.rec.held_by_harness = false;
            self.save();
        }
        let built = built_stages();
        for id in stages {
            let info = STAGES.iter().find(|s| s.id == id.as_str());
            if self.rec.stage(id).is_some_and(|s| s.status == "passed") {
                self.progress(&format!("stage {id}: passed in an earlier invocation"));
                continue;
            }
            let Some(stage) = built.iter().find(|s| s.id() == id.as_str()) else {
                let why = info.map_or_else(String::new, |i| {
                    let mut w = format!("not built in this harness yet ({})", i.built_by);
                    if !i.waits_for.is_empty() {
                        w.push_str(&format!("; waits for {}", i.waits_for.join(", ")));
                    }
                    w
                });
                self.progress(&format!("stage {id}: skipped: {why}"));
                self.set_stage(id, "skipped", &why);
                continue;
            };
            self.caps_now()?;
            self.progress(&format!("stage {id} ({}): starts", info.map_or("", |i| i.name)));
            self.checks.clear();
            let result = stage.run(self);
            let failed: Vec<String> = self.checks.iter().filter(|c| !c.ok).map(|c| c.name.clone()).collect();
            match result {
                Ok(()) if failed.is_empty() => {
                    self.set_stage(id, "passed", "");
                    self.progress(&format!("stage {id}: passed"));
                }
                Ok(()) => {
                    let why = format!("failed checks: {}", failed.join(", "));
                    self.set_stage(id, "failed", &why);
                    return Err(Halt::failed(format!("stage {id}: {why}")));
                }
                Err(halt) => {
                    let status = if halt.reason == StopReason::Failed {
                        "failed"
                    } else {
                        "stopped"
                    };
                    self.set_stage(id, status, &halt.why);
                    return Err(halt);
                }
            }
        }
        Ok(())
    }

    fn set_stage(&mut self, id: &str, status: &str, why: &str) {
        let rec = StageRecord {
            id: id.to_string(),
            status: status.to_string(),
            invocation: self.n(),
            at: Some(Utc::now()),
            why: record::redact(why),
            check: std::mem::take(&mut self.checks),
        };
        self.rec.set_stage(rec);
        self.save();
    }

    /// Spawns the copied xtask, detached, as this invocation's watchdog (acceptance §3). No stage runs without it.
    fn spawn_watchdog(&mut self) -> Result<(), Halt> {
        let inv = self.invocation().clone();
        let started = inv.started.unwrap_or_else(Utc::now);
        let deadline =
            started + chrono::Duration::milliseconds((inv.hours * 3_600_000.0).min(i64::MAX as f64 / 2.0) as i64);
        let every = if self.scripted() {
            WATCHDOG_EVERY_SCRIPTED_SECS
        } else {
            WATCHDOG_EVERY_SECS
        };
        let record = self.dir.to_string_lossy().into_owned();
        let args = [
            "acceptance".to_string(),
            "watchdog".into(),
            "--record".into(),
            record,
            "--invocation".into(),
            inv.n.to_string(),
            "--deadline".into(),
            deadline.to_rfc3339(),
            "--budget-usd".into(),
            inv.budget_usd.to_string(),
            "--base-usd".into(),
            inv.base_usd.to_string(),
            "--every-secs".into(),
            every.to_string(),
        ];
        let argv: Vec<&str> = args.iter().map(String::as_str).collect();
        let opts = caster_io::proc::RunOpts {
            cwd: Some(self.dir.clone()),
            timeout: None,
            env: caster_io::proc::EnvPolicy::Inherit,
            stdin: None,
        };
        let program = record::bin(&self.dir, "xtask").to_string_lossy().into_owned();
        match caster_io::proc::spawn_detached(&program, &argv, &opts, &self.dir.join(record::WATCHDOG_LOG)) {
            Ok(pid) => {
                self.invocation_mut().watchdog_pid = Some(pid);
                self.save();
                self.progress(&format!("watchdog started (pid {pid})"));
                Ok(())
            }
            Err(e) => Err(Halt::failed(format!("the watchdog did not start: {}", e.message))),
        }
    }

    /// Ends the invocation: holds the project when it stopped short, stops the engine, runs the canary again,
    /// records the end and writes the report.
    fn finish(mut self, mut reason: StopReason, why: &str) -> Result<StopReason> {
        let mut why = why.to_string();
        if self.adopted() {
            if reason != StopReason::Done {
                let hold = self.act(
                    "harness",
                    "hold",
                    json!({"reason": format!("acceptance stopped: {}", reason.as_str())}),
                );
                if hold.is_ok() {
                    self.rec.held_by_harness = true;
                }
            }
            if let Ok(status) = self.read::<EngineStatus>("engine.status", json!({"limit": 1}))
                && status.live
            {
                let _ = self.act("harness", "engine.stop", json!({"wait": 30}));
            }
            // An engine still running after the stop (or one the harness could not see) is said, never left
            // silently: the run did not end clean.
            match self.read::<EngineStatus>("engine.status", json!({"limit": 1})) {
                Ok(status) if status.live => {
                    let still = format!(
                        "the engine is still running{}: stop it with `xtask acceptance stop {}`",
                        status.pid.map(|p| format!(" (pid {p})")).unwrap_or_default(),
                        self.rec.stamp
                    );
                    self.progress(&still);
                    if reason == StopReason::Done {
                        reason = StopReason::Failed;
                    }
                    why = if why.is_empty() {
                        still
                    } else {
                        format!("{why}; {still}")
                    };
                }
                Ok(_) => {}
                Err(halt) => {
                    let unseen = format!("the engine's state could not be read at the end: {}", halt.why);
                    self.progress(&unseen);
                    if reason == StopReason::Done {
                        reason = StopReason::Failed;
                        why = unseen;
                    }
                }
            }
        }
        let _ = self.account();
        if let Err(halt) = self.canary("end")
            && reason == StopReason::Done
        {
            reason = StopReason::Failed;
            why = halt.why;
        }
        if let Some(e) = self.save_error.clone()
            && reason == StopReason::Done
        {
            reason = StopReason::Failed;
            why = format!("the record could not be saved: {e}");
        }
        let inv = self.invocation_mut();
        inv.ended = Some(Utc::now());
        inv.stop = Some(reason);
        inv.why = record::redact(&why);
        self.save();
        record::write_heartbeat(&self.dir, &Heartbeat::Done(self.n()));
        let report = report::write(&self.dir, &self.rec, Some(&self.owner))?;
        self.progress(&format!(
            "invocation {} ended: {}{}; report {}",
            self.n(),
            reason.as_str(),
            if why.is_empty() {
                String::new()
            } else {
                format!(" ({why})")
            },
            record::fwd(&report)
        ));
        Ok(reason)
    }
}

/// The record dir of a stamp, checked.
fn stamp_dir(args: &StampArgs) -> Result<(PathBuf, Record)> {
    record::valid_stamp(&args.stamp)?;
    let root = root_or_default(args.root.as_deref());
    let dir = record::record_dir(&root, &args.stamp);
    let rec = Record::load(&dir)?;
    Ok((dir, rec))
}

/// The owner of a recorded run, from this process's environment.
fn owner_of(dir: &Path, rec: &Record, env: &BTreeMap<String, String>) -> Owner {
    let agents = rec.scripted.then(|| dir.join("agents.json"));
    Owner {
        project: rec.project_dir(),
        nonce: rec.nonce.clone(),
        origin: PathBuf::from(&rec.origin),
        vars: owner_vars(env, &dir.join("bin"), &dir.join("config.toml"), agents.as_deref()),
    }
}

/// Holds the project and stops its engine, as an owner act on the run's own project.
fn hold_and_stop(dir: &Path, owner: &Owner, card: &str, reason: &str) -> Result<Vec<String>> {
    let mut done = Vec::new();
    if !owner.project.join("caster.toml").is_file() {
        return Ok(done);
    }
    let reg = caster::registry();
    let ctx = owner.ctx().map_err(|e| anyhow::anyhow!("{}", e.message))?;
    owner.verify(Some(&ctx))?;
    for (op, input) in [
        ("hold", json!({"reason": reason})),
        ("engine.stop", json!({"wait": 30})),
    ] {
        let line = match reg.run_json(&ctx, op, input) {
            Ok(_) => format!("owner act {op} for {card}: ok"),
            Err(e) => format!("owner act {op} for {card}: {}", e.code.as_str()),
        };
        record::progress(dir, &line);
        done.push(line);
    }
    Ok(done)
}

fn stop_cmd(args: &StampArgs) -> ExitCode {
    let result = (|| {
        let env = process_env();
        let (dir, rec) = stamp_dir(args)?;
        guards(Path::new(&rec.root), &env)?;
        std::fs::write(dir.join(record::STOP_FILE), "`xtask acceptance stop`")?;
        let owner = owner_of(&dir, &rec, &env);
        hold_and_stop(&dir, &owner, "acceptance stop", "acceptance stop")?;
        record::progress(&dir, "stop requested: a running invocation ends at its next poll");
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail("acceptance stop", &e),
    }
}

fn script_cmd(args: &ScriptArgs) -> ExitCode {
    let text = match serde_json::to_string_pretty(&scenario::agents_script()) {
        Ok(t) => t + "\n",
        Err(e) => return fail("acceptance script", &anyhow::anyhow!("{e}")),
    };
    match &args.out {
        Some(path) => match std::fs::write(path, text) {
            Ok(()) => {
                println!("acceptance: the agents script is in {}", record::fwd(path));
                ExitCode::SUCCESS
            }
            Err(e) => fail(
                "acceptance script",
                &anyhow::anyhow!("cannot write {}: {e}", path.display()),
            ),
        },
        None => {
            print!("{text}");
            ExitCode::SUCCESS
        }
    }
}

fn report_cmd(args: &StampArgs) -> ExitCode {
    let result = (|| {
        let (dir, rec) = stamp_dir(args)?;
        let owner = owner_of(&dir, &rec, &process_env());
        let path = report::write(&dir, &rec, Some(&owner))?;
        println!("acceptance: report in {}", record::fwd(&path));
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail("acceptance report", &e),
    }
}

/// Why the watchdog acts, or `None` (acceptance §3): the harness's heartbeat stopped for `stale`, the deadline
/// passed by more than the harness's grace, or the budget is spent.
pub fn watchdog_verdict(
    now: DateTime<Utc>,
    beat: DateTime<Utc>,
    deadline: DateTime<Utc>,
    spent_usd: f64,
    budget_usd: f64,
    stale: Duration,
) -> Option<String> {
    let age = (now - beat).num_seconds();
    if age >= i64::try_from(stale.as_secs()).unwrap_or(i64::MAX) {
        return Some(format!("the harness's heartbeat stopped {age} s ago"));
    }
    if now > deadline + chrono::Duration::seconds(WATCHDOG_DEADLINE_GRACE_SECS) {
        return Some(format!("past the deadline {}", deadline.to_rfc3339()));
    }
    if spent_usd >= budget_usd {
        return Some(format!("{spent_usd:.2} USD spent of {budget_usd} USD"));
    }
    None
}

fn watchdog_cmd(args: &WatchdogArgs) -> ExitCode {
    let dir = &args.record;
    let started = Utc::now();
    let log = |line: &str| println!("{} {line}", Utc::now().format("%Y-%m-%dT%H:%M:%SZ"));
    let Ok(deadline) = DateTime::parse_from_rfc3339(&args.deadline).map(|d| d.with_timezone(&Utc)) else {
        log("watchdog: the deadline is not RFC 3339");
        return ExitCode::from(EXIT_ERROR);
    };
    let env = process_env();
    let rec = match Record::load(dir) {
        Ok(r) => r,
        Err(e) => return fail("acceptance watchdog", &e),
    };
    if let Err(e) = guards(Path::new(&rec.root), &env) {
        return fail("acceptance watchdog", &e);
    }
    let owner = owner_of(dir, &rec, &env);
    log(&format!("watchdog of invocation {} started", args.invocation));
    loop {
        std::thread::sleep(Duration::from_secs(args.every_secs.max(1)));
        let now = Utc::now();
        let beat = match record::read_heartbeat(dir) {
            Some(Heartbeat::Done(n)) if n >= args.invocation => {
                log(&format!("watchdog: invocation {n} ended; done"));
                return ExitCode::SUCCESS;
            }
            Some(Heartbeat::Beat(n, _)) if n > args.invocation => {
                log(&format!("watchdog: invocation {n} took over; done"));
                return ExitCode::SUCCESS;
            }
            Some(Heartbeat::Beat(n, at)) if n == args.invocation => at,
            _ => started,
        };
        let spent = owner
            .ctx()
            .ok()
            .filter(|ctx| owner.project.join("caster.toml").is_file() && owner.verify(Some(ctx)).is_ok())
            .and_then(|ctx| {
                caster::registry()
                    .run_json(&ctx, "engine.status", json!({"limit": STEP_LIMIT}))
                    .ok()
            })
            .and_then(|r| serde_json::from_value::<EngineStatus>(r.json).ok())
            .map_or(0.0, |s| (usage(&s.steps).1 - args.base_usd).max(0.0));
        if let Some(why) = watchdog_verdict(
            now,
            beat,
            deadline,
            spent,
            args.budget_usd,
            Duration::from_secs(args.stale_secs),
        ) {
            record::progress(dir, &format!("watchdog: {why}: holds the project and stops the engine"));
            log(&format!("watchdog: {why}"));
            // The stop file first: a harness still polling ends at its next poll, and `--resume` lets the run go
            // again only by its own act.
            if let Err(e) = std::fs::write(dir.join(record::STOP_FILE), format!("the watchdog: {why}")) {
                log(&format!("watchdog: cannot write the stop file: {e}"));
            }
            match hold_and_stop(dir, &owner, "watchdog", &format!("acceptance watchdog: {why}")) {
                Ok(lines) => lines.iter().for_each(|l| log(l)),
                Err(e) => log(&format!("watchdog: cannot hold and stop: {e:#}")),
            }
            return ExitCode::SUCCESS;
        }
        if now > deadline + chrono::Duration::seconds(WATCHDOG_OUTLIVE_SECS) {
            log("watchdog: long past the deadline; done");
            return ExitCode::SUCCESS;
        }
    }
}

#[cfg(test)]
mod tests;
