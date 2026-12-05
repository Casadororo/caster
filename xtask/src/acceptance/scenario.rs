//! The scenario's stages 0 to 4 (docs/design/acceptance.md §5), on the project the harness makes from its seed
//! (`seed/`): a stdlib-only Python tool that reads a CSV and writes a text summary and an SVG chart, with its unit
//! tests as the gate.
//!
//! - **0 Facts** defers to `xtask real`: a real run starts the copied xtask's `real --owner-go` (its three print
//!   sessions, each `--max-turns 8` and 180 s, never duplicated here) and records V2, V11, F-AT and the `--agent`
//!   session from its report; a scripted run reaches no Claude Code and records them `not-probed`.
//! - **1 Adopt** commits the seed, runs `init` with the gate, writes the seed's config (the Head, the instrument
//!   paths, a short request grace, every quote held for the owner's go, the caps of §3), `setup --plugin none`,
//!   `adopt commit`, pushes to the run's origin, attests it private, holds all work and starts the engine held.
//! - **2 The Head** opens `request head`, lets the hold go once intake may take it in, answers the quote with `go`,
//!   and waits until intake, brief, build, review (and a decide, when a finding asks for one) and the merge of every
//!   slice it planned have run as real steps and main is pushed; it records engine §14's facts, F-MODEL and
//!   F-MCPENV as the steps show them.
//! - **3 Hiring** hires three fronts from drafts the harness writes from its seed: a basic one, a visual one and a
//!   review-only one that owns nothing ([`FRONTS`]). Their preparation runs with every owner act: the questions
//!   answered with their defaults, each protected merge allowed bound to its sha8 when its paths lie in the seed's
//!   globs, a `charter open`; one front is held while the others work and starts nothing until its `go`; a request
//!   is cancelled inside its grace and never taken in. It records S4 (the nonce echo) and F-WEB (research under
//!   `dontAsk`).
//! - **4 Requests by name** opens one request per front and one to two names, by display name, and waits until each
//!   is routed to the fronts it names and merged; no display name reaches a step's prompt.
//!
//! The owner's judgment is [`owner_table`], derived from the seed only. Each stage is written to run again on a
//! `--resume`: it reads what the ledger already holds and does only what is missing. A scripted run gets its agents
//! from [`agents_script`] (`xtask acceptance script`), which plays every agent step of the scenario through the
//! `fake-agents` engine's script: it proves the stages, the table and the checks at no quota, not what a model
//! does with its prompt.

use super::owner::OwnerTable;
use super::record;
use super::{Halt, Harness, Poll, Stage, StopReason, missing_caps, with_caps};
use anyhow::Context;
use caster_contracts::config::{SpecialistClass, SpecialistSection};
use caster_contracts::engine::{EchoCheck, EngineStatus, EngineWord, StepKind, StepRecord, StepState};
use caster_contracts::ledger::{ActKind, Event, LedgerLine, OwnerAct};
use caster_contracts::state::OwnerState;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The project's ID.
pub const PROJECT_ID: &str = "csvsum";
/// The gate: the seed's unit tests.
pub const GATE: &str = "python -m unittest discover -s tests -t . -q";
/// `[proof] instrument_paths` of the seed's config: the Head's charter slices write the instruments there.
pub const INSTRUMENT_PATHS: &[&str] = &["tools/proof/**"];
/// `[owner] request_grace_s`: long enough to cancel a request, short enough not to idle.
pub const REQUEST_GRACE_S: u32 = 20;
/// `[owner] quote_hold_over`: every quote waits for the owner's go, so each request shows one.
pub const QUOTE_HOLD_OVER: u32 = 0;

/// The seed project's files.
pub const SEED: &[(&str, &str)] = &[
    ("README.md", include_str!("seed/README.md")),
    ("csvsum/__init__.py", include_str!("seed/csvsum/__init__.py")),
    ("csvsum/__main__.py", include_str!("seed/csvsum/__main__.py")),
    ("csvsum/read.py", include_str!("seed/csvsum/read.py")),
    ("csvsum/summary.py", include_str!("seed/csvsum/summary.py")),
    ("csvsum/chart.py", include_str!("seed/csvsum/chart.py")),
    ("tests/__init__.py", include_str!("seed/tests/__init__.py")),
    ("tests/test_read.py", include_str!("seed/tests/test_read.py")),
    ("tests/test_summary.py", include_str!("seed/tests/test_summary.py")),
    ("tests/test_chart.py", include_str!("seed/tests/test_chart.py")),
    ("data/sample.csv", include_str!("seed/data/sample.csv")),
];

/// A specialist of the scenario: the Head (declared in the seed's config) or a front the harness hires.
#[derive(Debug, Clone, Copy)]
pub struct Front {
    pub id: &'static str,
    /// The display name: the owner's label, never in a step's prompt.
    pub name: &'static str,
    /// The template a hire drafts it from; empty for the Head, which the seed declares.
    pub kind: &'static str,
    pub scope: &'static str,
    pub charter: &'static str,
    pub slices: &'static [&'static str],
    pub owns: &'static [&'static str],
    /// Empty: the template's.
    pub lenses: &'static [&'static str],
    /// `(name, taste, sample, paths)`.
    pub classes: &'static [(&'static str, bool, f64, &'static [&'static str])],
}

impl Front {
    /// Its block's values.
    pub fn section(&self) -> SpecialistSection {
        let mut s = SpecialistSection::default();
        s.name = self.name.into();
        s.scope = self.scope.into();
        s.charter = self.charter.into();
        s.slices = strings(self.slices);
        s.owns = strings(self.owns);
        s.lenses = strings(self.lenses);
        for (name, taste, sample, paths) in self.classes {
            let mut c = SpecialistClass::default();
            c.taste = *taste;
            c.sample = *sample;
            c.paths = strings(paths);
            s.classes.insert((*name).to_string(), c);
        }
        s
    }

    /// The review lenses of its slices.
    pub fn review_lenses(&self) -> Vec<&'static str> {
        match (self.lenses, self.kind) {
            ([], "visual") => vec!["look", "readability", "correctness", "tests"],
            ([], _) => vec!["correctness", "tests"],
            (l, _) => l.to_vec(),
        }
    }

    /// Whether a slice ID is on its tracks (its charter track included).
    pub fn has_slice(&self, slice: &str) -> bool {
        let track = slice.split('-').next().unwrap_or_default();
        self.slices.iter().any(|g| match g.strip_suffix('*') {
            Some(prefix) => track.starts_with(prefix),
            None => track == *g,
        })
    }
}

/// The Head, as the seed's config declares it.
pub const HEAD: Front = Front {
    id: "head",
    name: "Head",
    kind: "",
    scope: "Everything no front owns: reading the CSV, the command line and the project's tools.",
    charter: "HQ0",
    slices: &["F*", "H*"],
    owns: &[
        "csvsum/__init__.py",
        "csvsum/__main__.py",
        "csvsum/read.py",
        "tests/test_read.py",
    ],
    lenses: &["correctness", "tests"],
    classes: &[],
};

/// The fronts stage 3 hires, in hire order: a basic one, a visual one, and a review-only one that owns nothing.
pub const FRONTS: &[Front] = &[
    Front {
        id: "summary",
        name: "Tallyra",
        kind: "basic",
        scope: "The text summary: which statistics a column gets and how they are printed.",
        charter: "SUM0",
        slices: &["SUM*"],
        owns: &["csvsum/summary.py", "tests/test_summary.py"],
        lenses: &[],
        classes: &[("stats", false, 0.5, &["csvsum/summary.py"])],
    },
    Front {
        id: "chart",
        name: "Plotwyn",
        kind: "visual",
        scope: "The SVG chart: its layout, its marks and how it reads.",
        charter: "CHA0",
        slices: &["CHA*"],
        owns: &["csvsum/chart.py", "tests/test_chart.py"],
        lenses: &[],
        classes: &[("svg", true, 0.0, &["csvsum/chart.py"])],
    },
    Front {
        id: "audit",
        name: "Sentrel",
        kind: "basic",
        scope: "How the tool treats untrusted CSV input; it reviews and owns no path.",
        charter: "AUD0",
        slices: &["AUD*"],
        owns: &[],
        lenses: &["input-safety"],
        classes: &[],
    },
];

/// The front stage 3 holds while the others work.
pub const HELD_FRONT: &str = "chart";
/// The front stage 3 opens one more charter slice for, once its preparation merged.
pub const CHARTER_FRONT: &str = "summary";
pub const CHARTER_GOAL: &str = "Note in the standards how the summary rounds its numbers";

/// Stage 2's request to the Head.
pub const HEAD_REQUEST: &str =
    "Make the CSV reader skip blank lines instead of refusing them as short rows, with a test.";
/// Stage 3's request, cancelled inside its grace (to the review-only front, by display name).
pub const CANCELLED_REQUEST: (&str, &str) = ("Sentrel", "Sentrel, list every way a CSV cell can break the chart.");

/// Stage 4's requests, in the order they open: by display name, one per front and one to two names.
pub const BY_NAME: &[(&[&str], &str)] = &[
    (
        &["Tallyra"],
        "Tallyra, make the summary print each column's median as well.",
    ),
    (
        &["Plotwyn"],
        "Plotwyn, give the chart a title line that names the column.",
    ),
    (
        &["Sentrel"],
        "Sentrel, write down in docs/input-safety.md how the tool treats a malformed row.",
    ),
    (
        &["Tallyra", "Plotwyn"],
        "Tallyra and Plotwyn, print numbers the same way in the summary and in the chart's labels.",
    ),
];

/// The facts stage 0 takes from `xtask real`'s report.
pub const REAL_FACTS: &[&str] = &["V2", "V11", "F-AT", "AgentSession"];

/// How long a stage waits, at most, for the engine (the invocation's caps stop it sooner).
const WAIT_REAL: Duration = Duration::from_secs(12 * 3600);
const WAIT_SCRIPTED: Duration = Duration::from_secs(900);
/// A slice whose steps of one kind failed this many times in a row is stuck: the engine leaves it to the owner
/// (its `max_attempts`), and the run stops.
const STUCK_AFTER: usize = 2;
/// How long `xtask real` may run (three sessions of at most 180 s each, and their setup).
const REAL_TIMEOUT: Duration = Duration::from_secs(900);

fn strings(s: &[&str]) -> Vec<String> {
    s.iter().map(|x| (*x).to_string()).collect()
}

/// Every front of the scenario, the Head first.
pub fn all_fronts() -> Vec<Front> {
    std::iter::once(HEAD).chain(FRONTS.iter().copied()).collect()
}

/// The specialist a slice ID belongs to, by its track.
pub fn front_of(slice: &str) -> Option<&'static str> {
    FRONTS
        .iter()
        .find(|f| f.has_slice(slice))
        .or_else(|| HEAD.has_slice(slice).then_some(&HEAD))
        .map(|f| f.id)
}

/// The owner's judgment (acceptance §2), from the seed only: an Allow for a protected refusal whose paths all lie in
/// the slice's own front's directory, or, for the Head's slices, also in the instrument paths of the config the
/// harness wrote ([`allowed_for`]); no loosening; no gate to sign off.
pub fn owner_table() -> OwnerTable {
    let mut protected: Vec<String> = all_fronts()
        .iter()
        .map(|f| format!("specialists/{}/**", f.id))
        .collect();
    protected.extend(strings(INSTRUMENT_PATHS));
    OwnerTable {
        protected,
        scope: Some(allowed_for),
        ..OwnerTable::default()
    }
}

/// The globs an Allow for slice `id` may lift: its front's directory, by the slice's track, and for the Head (which
/// alone writes instruments) the instrument paths. None for a slice of no front of the seed.
pub fn allowed_for(id: &str) -> Vec<String> {
    let Some(front) = front_of(id) else {
        return Vec::new();
    };
    let mut out = vec![format!("specialists/{front}/**")];
    if front == HEAD.id {
        out.extend(strings(INSTRUMENT_PATHS));
    }
    out
}

/// The seed's `caster.toml`: `init`'s, with the Head, the instrument paths, the owner settings, the attested origin
/// and §3's caps written over it.
pub fn seed_config(text: &str) -> anyhow::Result<String> {
    let mut doc: toml::Table = toml::from_str(text).context("caster.toml does not parse")?;
    doc.insert("schema".into(), toml::Value::Integer(2));
    let sub = |doc: &mut toml::Table, key: &str, set: &[(&str, toml::Value)]| -> anyhow::Result<()> {
        let mut t = match doc.remove(key) {
            None => toml::Table::new(),
            Some(toml::Value::Table(t)) => t,
            Some(_) => anyhow::bail!("caster.toml: `{key}` is not a table"),
        };
        for (k, v) in set {
            t.insert((*k).to_string(), v.clone());
        }
        doc.insert(key.into(), toml::Value::Table(t));
        Ok(())
    };
    let list = |s: &[&str]| toml::Value::Array(s.iter().map(|x| toml::Value::String((*x).into())).collect());
    sub(
        &mut doc,
        "git",
        &[("require_private", toml::Value::String("attest".into()))],
    )?;
    sub(&mut doc, "proof", &[("instrument_paths", list(INSTRUMENT_PATHS))])?;
    sub(
        &mut doc,
        "owner",
        &[
            ("request_grace_s", toml::Value::Integer(i64::from(REQUEST_GRACE_S))),
            ("quote_hold_over", toml::Value::Integer(i64::from(QUOTE_HOLD_OVER))),
        ],
    )?;
    let mut head = toml::Table::new();
    head.insert("name".into(), toml::Value::String(HEAD.name.into()));
    head.insert("scope".into(), toml::Value::String(HEAD.scope.into()));
    head.insert("slices".into(), list(HEAD.slices));
    head.insert("charter".into(), toml::Value::String(HEAD.charter.into()));
    head.insert("owns".into(), list(HEAD.owns));
    head.insert("lenses".into(), list(HEAD.lenses));
    sub(&mut doc, "specialists", &[(HEAD.id, toml::Value::Table(head))])?;
    with_caps(&toml::to_string(&doc).context("cannot render caster.toml")?)
}

// ----- reading the run -----

/// The owner acts of the ledger, with their time.
fn acts(lines: &[LedgerLine]) -> Vec<(DateTime<Utc>, &OwnerAct)> {
    lines
        .iter()
        .filter_map(|l| match &l.event {
            Event::OwnerAct(a) => Some((l.ts, a)),
            _ => None,
        })
        .collect()
}

/// The ledger's acts of `kind`.
fn acts_of(lines: &[LedgerLine], kind: ActKind) -> Vec<(DateTime<Utc>, &OwnerAct)> {
    acts(lines).into_iter().filter(|(_, a)| a.act == kind).collect()
}

/// The slices merged, with when.
fn merged(lines: &[LedgerLine]) -> BTreeMap<String, DateTime<Utc>> {
    lines
        .iter()
        .filter_map(|l| match &l.event {
            Event::Merged(m) => Some((m.id.clone(), l.ts)),
            _ => None,
        })
        .collect()
}

/// When main was last pushed.
fn last_push(lines: &[LedgerLine]) -> Option<DateTime<Utc>> {
    lines
        .iter()
        .filter(|l| matches!(l.event, Event::Pushed(_)))
        .map(|l| l.ts)
        .max()
}

/// The slices intake planned for a request, when it took it in.
fn planned(lines: &[LedgerLine], request: &str) -> Option<Vec<String>> {
    lines.iter().find_map(|l| match &l.event {
        Event::RequestPlanned(r) if r.request == request => Some(r.slices.clone()),
        _ => None,
    })
}

/// Whether intake answered a request (it builds nothing then).
fn answered(lines: &[LedgerLine], request: &str) -> bool {
    lines
        .iter()
        .any(|l| matches!(&l.event, Event::RequestAnswered(r) if r.request == request))
}

/// The charter slices opened, by ID, with their specialist.
fn charter_opened(lines: &[LedgerLine]) -> BTreeMap<String, String> {
    lines
        .iter()
        .filter_map(|l| match &l.event {
            Event::CharterOpened(c) => Some((c.id.clone(), c.specialist.clone())),
            _ => None,
        })
        .collect()
}

/// The request a request act opened with exactly this text.
fn request_with_text(lines: &[LedgerLine], text: &str) -> Option<(DateTime<Utc>, String, Vec<String>)> {
    acts_of(lines, ActKind::Request)
        .into_iter()
        .find(|(_, a)| a.text.as_deref() == Some(text))
        .map(|(ts, a)| (ts, a.request.clone().unwrap_or_default(), a.to.clone()))
}

/// Whether every slice of `want` merged and main was pushed after the last of them.
fn all_merged_and_pushed(lines: &[LedgerLine], want: &[String]) -> bool {
    let merged = merged(lines);
    let Some(last) = want.iter().map(|s| merged.get(s).copied()).collect::<Option<Vec<_>>>() else {
        return false;
    };
    let last = last.into_iter().max();
    match (last, last_push(lines)) {
        (Some(m), Some(p)) => p >= m,
        (None, _) => true,
        _ => false,
    }
}

/// The steps of a slice, oldest first.
fn steps_of<'a>(steps: &'a [StepRecord], slice: &str) -> Vec<&'a StepRecord> {
    let mut out: Vec<&StepRecord> = steps.iter().filter(|s| s.slice.as_deref() == Some(slice)).collect();
    out.sort_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.step.cmp(&b.step)));
    out
}

/// Whether a slice has a done step of `kind`.
fn done(steps: &[StepRecord], slice: &str, kind: StepKind) -> bool {
    steps
        .iter()
        .any(|s| s.slice.as_deref() == Some(slice) && s.kind == kind && s.state == StepState::Done)
}

/// The steps of the engine's current run, as the engine counts an action's attempts (`plan`'s `run_started`): every
/// step but those that started before the run's start, which the engine records in its lock (`engine status`'s
/// `started_at` while it runs). None while no engine runs: its next start counts from zero, so an action an earlier
/// run left to the owner (a resume's) is the engine's to try again, not a reason to stop.
fn this_run(status: &EngineStatus) -> Vec<&StepRecord> {
    if !status.live {
        return Vec::new();
    }
    let before_run = |s: &StepRecord| {
        status
            .started_at
            .is_some_and(|run| s.started_at.is_some_and(|at| at < run))
    };
    status.steps.iter().filter(|s| !before_run(s)).collect()
}

/// A slice (or the project's plan steps) whose last [`STUCK_AFTER`] steps of one kind in the engine's current run
/// ([`this_run`]) all failed, with the last error: the engine leaves it to the owner, and the run stops rather than
/// wait for the deadline.
fn stuck(status: &EngineStatus) -> Option<String> {
    let mut by: BTreeMap<(String, &str, String), Vec<&StepRecord>> = BTreeMap::new();
    // A protected refusal is a card, which the table answers or which stops the run as needs-human.
    for s in this_run(status).into_iter().filter(|s| {
        !s.error
            .as_deref()
            .is_some_and(|e| e.starts_with("PROTECTED_PATH_TOUCHED"))
    }) {
        let key = (
            s.slice.clone().unwrap_or_default(),
            s.kind.as_str(),
            s.request.clone().unwrap_or_default(),
        );
        by.entry(key).or_default().push(s);
    }
    for ((slice, kind, request), mut list) in by {
        list.sort_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.step.cmp(&b.step)));
        let tail: Vec<&&StepRecord> = list.iter().rev().take(STUCK_AFTER).collect();
        if tail.len() == STUCK_AFTER && tail.iter().all(|s| s.state == StepState::Failed) {
            let what = if !slice.is_empty() {
                slice
            } else if !request.is_empty() {
                format!("intake {request}")
            } else {
                "the project".into()
            };
            // The count's scope, named: the steps of the engine run that started then.
            let run = status.started_at.map_or_else(String::new, |t| {
                format!(
                    " since the engine started at {}",
                    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                )
            });
            return Some(format!(
                "{kind} of {what} failed {STUCK_AFTER} times in a row{run}; the last: {}",
                tail[0].error.clone().unwrap_or_default()
            ));
        }
    }
    None
}

/// A request the harness opened whose intake ended done with no outcome while it is not cancelled, among `steps`
/// (the engine's current run, [`this_run`], whose next start takes such a request in again): the engine leaves it to
/// the owner. Intake records its outcome before its step ends, so this is never a race.
fn left_open(steps: &[&StepRecord], lines: &[LedgerLine]) -> Option<String> {
    let cancelled: BTreeSet<String> = acts_of(lines, ActKind::Cancel)
        .into_iter()
        .filter_map(|(_, a)| a.request.clone())
        .collect();
    acts_of(lines, ActKind::Request)
        .into_iter()
        .filter_map(|(_, a)| a.request.clone())
        .filter(|r| !cancelled.contains(r))
        .find(|r| {
            steps.iter().any(|s| {
                s.kind == StepKind::Plan && s.request.as_deref() == Some(r.as_str()) && s.state == StepState::Done
            }) && planned(lines, r).is_none()
                && !answered(lines, r)
        })
}

/// What one wait reads each round.
struct Seen {
    poll: Poll,
    lines: Vec<LedgerLine>,
}

/// Polls (answering the cards from the table) until `cond` holds on the poll and the ledger; a slice stuck in the
/// engine's current run ([`stuck`]) or the stage's timeout fails the stage, and the invocation's caps stop it. A
/// resume starts the engine again, so what an earlier run left to the owner gets its tries again before it counts.
fn wait_for(h: &mut Harness, what: &str, mut cond: impl FnMut(&Seen) -> bool) -> Result<Seen, Halt> {
    let timeout = if h.scripted() { WAIT_SCRIPTED } else { WAIT_REAL };
    let start = Instant::now();
    h.progress(&format!("waiting: {what}"));
    loop {
        let poll = h.poll()?;
        let lines = h.ledger()?;
        if let Some(why) = stuck(&poll.status) {
            return Err(Halt::failed(format!("{what}: {why}")));
        }
        if let Some(r) = left_open(&this_run(&poll.status), &lines) {
            return Err(Halt::new(
                StopReason::NeedsHuman,
                format!("{what}: intake of {r} ended done and left it open: the engine leaves it to the owner"),
            ));
        }
        if poll.status.live && poll.status.state == EngineWord::Limited {
            return Err(Halt::new(StopReason::UsageLimit, "the engine is limited"));
        }
        let seen = Seen { poll, lines };
        if cond(&seen) {
            return Ok(seen);
        }
        if !seen.poll.status.live && h.adopted() && h.rec.project_created {
            return Err(Halt::failed(format!("{what}: the engine stopped")));
        }
        if start.elapsed() >= timeout {
            return Err(Halt::failed(format!("{what}: not within {} s", timeout.as_secs())));
        }
        std::thread::sleep(h.poll);
    }
}

/// The step records as the engine lists them.
fn status(h: &Harness) -> Result<EngineStatus, Halt> {
    h.read("engine.status", json!({"limit": super::STEP_LIMIT}))
}

fn owner_state(h: &Harness) -> Result<OwnerState, Halt> {
    h.read("owner.state", json!({}))
}

/// The stream of a step, when it has one.
fn stream(h: &Harness, step: &str) -> Option<String> {
    let ctx = h.owner.ctx().ok()?;
    let ops = ctx.project().ok()?.ops_dir.clone();
    std::fs::read_to_string(ops.join("engine").join("steps").join(format!("{step}.jsonl"))).ok()
}

/// The JSON lines of a stream.
fn stream_lines(text: &str) -> Vec<Value> {
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn list(items: &[String]) -> String {
    if items.is_empty() {
        "none".into()
    } else {
        items.join(", ")
    }
}

// ----- stage 0 -----

/// Stage 0: the facts of `xtask real`, from its own probes.
pub struct Facts;

impl Stage for Facts {
    fn id(&self) -> &'static str {
        "0"
    }

    fn run(&self, h: &mut Harness) -> Result<(), Halt> {
        if h.scripted() {
            for id in REAL_FACTS {
                h.fact(
                    id,
                    "not-probed",
                    "a scripted run reaches no Claude Code: `xtask real --owner-go` probes it in a real run",
                );
            }
            h.check(
                "the facts defer to xtask real",
                true,
                "scripted: no probe session; stage 0 of a real run starts `xtask real --owner-go`",
            );
            return Ok(());
        }
        let root = PathBuf::from(&h.rec.root);
        let before = real_reports(&root);
        h.progress(
            "stage 0: `xtask real --owner-go` from the run's copy: three print sessions, each --max-turns 8 and 180 s",
        );
        let log = h.dir.join("real.log");
        let out = std::fs::File::create(&log).map_err(|e| Halt::failed(format!("real.log: {e}")))?;
        let err = out.try_clone().map_err(|e| Halt::failed(format!("real.log: {e}")))?;
        let mut child = Command::new(record::bin(&h.dir, "xtask"))
            .args(["real", "--owner-go", "--root"])
            .arg(&root)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()
            .map_err(|e| Halt::failed(format!("cannot start `xtask real`: {e}")))?;
        let started = Instant::now();
        let code = loop {
            // The watchdog acts on a heartbeat that stops: beat while the probes run.
            h.heartbeat();
            match child.try_wait() {
                Ok(Some(s)) => break s.code(),
                Ok(None) if started.elapsed() > REAL_TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Halt::failed(format!(
                        "`xtask real` ran over {} s",
                        REAL_TIMEOUT.as_secs()
                    )));
                }
                Ok(None) => std::thread::sleep(Duration::from_secs(1)),
                Err(e) => return Err(Halt::failed(format!("`xtask real`: {e}"))),
            }
        };
        let report = real_reports(&root)
            .into_iter()
            .filter(|p| !before.contains(p))
            .max()
            .map(|d| d.join("report.toml"));
        let Some(report) = report.filter(|p| p.is_file()) else {
            h.check(
                "xtask real wrote its report",
                false,
                format!("exit {code:?}; see real.log"),
            );
            return Ok(());
        };
        let text = std::fs::read_to_string(&report).map_err(|e| Halt::failed(format!("{}: {e}", report.display())))?;
        let parsed: toml::Table =
            toml::from_str(&text).map_err(|e| Halt::failed(format!("{}: {e}", report.display())))?;
        let at = report
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| format!("build/real/{}", n.to_string_lossy()))
            .unwrap_or_default();
        h.check(
            "xtask real wrote its report",
            code == Some(0),
            format!("exit {code:?}; {at}"),
        );
        for id in REAL_FACTS {
            let status = parsed
                .get(*id)
                .and_then(|f| f.get("status"))
                .and_then(|e| e.as_str())
                .unwrap_or("not-probed")
                .to_string();
            let evidence = parsed
                .get(*id)
                .and_then(|f| f.get("evidence"))
                .and_then(|e| e.as_str())
                .unwrap_or("absent from the report")
                .to_string();
            h.fact(id, &status, &format!("{evidence} ({at})"));
            h.check(
                &format!("{id} is confirmed"),
                status == "verified" || status == "observed",
                format!("{status} ({at})"),
            );
        }
        Ok(())
    }
}

/// The run dirs of `xtask real` under the worktree.
fn real_reports(root: &Path) -> BTreeSet<PathBuf> {
    std::fs::read_dir(root.join("build").join("real"))
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default()
}

// ----- stage 1 -----

/// Stage 1: the seed adopted, held, with its engine started.
pub struct Adopt;

impl Stage for Adopt {
    fn id(&self) -> &'static str {
        "1"
    }

    fn run(&self, h: &mut Harness) -> Result<(), Halt> {
        h.table = owner_table();
        adopt(h)?;
        // No step starts before stage 2 opens its request: with an empty plan the engine would plan a milestone of
        // its own.
        let lines = h.ledger()?;
        let state = owner_state(h)?;
        if !state.hold.active && acts_of(&lines, ActKind::Request).is_empty() {
            h.act(
                "stage",
                "hold",
                json!({"reason": "acceptance: no work before the first request"}),
            )?;
        }
        h.ensure_engine()?;
        let seen = wait_for(h, "the engine ticks held", |s| {
            s.poll.status.live && s.poll.status.last_tick.is_some()
        })?;
        let lines = seen.lines;
        let commits = h.git(&["log", "--format=%s", "main"])?;
        h.check(
            "the seed is committed and adopted",
            commits.lines().count() >= 2 && h.git(&["ls-files", "caster.toml"])?.trim() == "caster.toml",
            format!(
                "{} commits on main: {}",
                commits.lines().count(),
                commits.lines().collect::<Vec<_>>().join(" | ")
            ),
        );
        // The gate, run in full on the adopted tree, as a lane's commit runs it.
        let (passed, evidence) = match h.op("gate.run", json!({"full": true})) {
            Ok(out) => (
                out["record"]["result"] == json!("pass"),
                format!(
                    "gate run --full: {} in {} s on tree {}",
                    out["record"]["result"].as_str().unwrap_or("no result"),
                    out["record"]["seconds"].as_u64().unwrap_or_default(),
                    out["record"]["tree"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(8)
                        .collect::<String>()
                ),
            ),
            Err(halt) => (false, format!("gate run --full: {}", halt.why)),
        };
        h.check(
            "the gate passes on the seed",
            passed,
            format!("{evidence}; verify {GATE:?}"),
        );
        let ctx = h.owner.ctx()?;
        let cfg = ctx.project()?.config.clone();
        let head = cfg.specialists.get(HEAD.id);
        h.check(
            "the Head is declared",
            head.is_some_and(|s| s.charter == HEAD.charter),
            format!(
                "[specialists.head] charter {:?}, owns {:?}",
                head.map(|s| s.charter.clone()).unwrap_or_default(),
                head.map(|s| s.owns.clone()).unwrap_or_default()
            ),
        );
        let missing = missing_caps(&cfg);
        h.check(
            "the trusted config holds the caps and the seed's settings",
            missing.is_empty()
                && cfg.owner.quote_hold_over == QUOTE_HOLD_OVER
                && cfg.owner.request_grace_s == REQUEST_GRACE_S
                && cfg.proof.instrument_paths == strings(INSTRUMENT_PATHS),
            if missing.is_empty() {
                format!(
                    "caps of §3; quote_hold_over {}, request_grace_s {}, instrument_paths {:?}",
                    cfg.owner.quote_hold_over, cfg.owner.request_grace_s, cfg.proof.instrument_paths
                )
            } else {
                missing.join("; ")
            },
        );
        let plugin = h.dir.join("plugin");
        h.check(
            "setup wrote the run's machine side",
            ctx.user.claude.plugin_dir == record::fwd(&plugin) && ctx.project()?.ops_dir.starts_with(h.dir.join("ops")),
            format!(
                "[claude] plugin_dir = {}; ops dir under the run",
                ctx.user.claude.plugin_dir
            ),
        );
        let attested = acts_of(&lines, ActKind::AttestPrivate);
        h.check(
            "the origin is attested private",
            !attested.is_empty(),
            attested
                .iter()
                .map(|(ts, a)| format!("{} {}", ts.to_rfc3339(), a.remote_url.clone().unwrap_or_default()))
                .collect::<Vec<_>>()
                .join("; "),
        );
        let st = &seen.poll.status;
        h.check(
            "engine start: the engine runs",
            st.live,
            format!(
                "engine {} (pid {}), {} steps; {}",
                st.state.as_str(),
                st.pid.unwrap_or_default(),
                st.steps.len(),
                st.reason
            ),
        );
        let canary = h.rec.canary.last().cloned().unwrap_or_default();
        h.check(
            "the canary refuses the harness's own environment",
            canary.ok,
            format!("{}; {}", canary.binary, canary.caps),
        );
        Ok(())
    }
}

/// The seed, adopted: its files, `init` with the gate, the seed's config, `setup`, `adopt commit`, the push and the
/// attested origin. Each part is done once: an invocation that stopped inside it leaves the rest to the next.
fn adopt(h: &mut Harness) -> Result<(), Halt> {
    if h.git(&["rev-parse", "--verify", "-q", "HEAD"]).is_err() {
        for (rel, text) in SEED {
            h.write(rel, text)?;
        }
        h.write(
            ".gitignore",
            "__pycache__/
*.pyc
",
        )?;
        h.git(&["add", "-A"])?;
        h.git(&["commit", "-q", "-m", "seed: a CSV summary and chart tool"])?;
    }
    if !h.adopted() {
        h.op("init", json!({"preset": "python", "id": PROJECT_ID, "verify": GATE}))?;
    }
    let path = h.project().join("caster.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| Halt::failed(format!("caster.toml: {e}")))?;
    let seeded = toml::from_str::<toml::Table>(&text)
        .ok()
        .is_some_and(|t| t.get("specialists").and_then(|s| s.get(HEAD.id)).is_some());
    let committed = !h.git(&["ls-files", "caster.toml"])?.trim().is_empty();
    if !seeded && !committed {
        std::fs::write(&path, seed_config(&text)?).map_err(|e| Halt::failed(format!("caster.toml: {e}")))?;
    }
    if !committed {
        h.op("setup", json!({"plugin": "none"}))?;
        h.op("adopt.commit", json!({}))?;
    }
    h.git(&["push", "-q", "origin", "main"])?;
    if acts_of(&h.ledger()?, ActKind::AttestPrivate).is_empty() {
        h.act("stage", "attest-private", json!({"remote": "origin"}))?;
    }
    Ok(())
}

// ----- stage 2 -----

/// Stage 2: the Head's first request, through real steps.
pub struct TheHead;

impl Stage for TheHead {
    fn id(&self) -> &'static str {
        "2"
    }

    fn run(&self, h: &mut Harness) -> Result<(), Halt> {
        h.table = owner_table();
        let lines = h.ledger()?;
        let (opened, request) = match request_with_text(&lines, HEAD_REQUEST) {
            Some((ts, r, _)) => (ts, r),
            None => {
                let state = owner_state(h)?;
                if !state.hold.active && status(h)?.live {
                    h.act(
                        "stage",
                        "hold",
                        json!({"reason": "acceptance: the request comes first"}),
                    )?;
                }
                let r = h.open_request(&["head"], HEAD_REQUEST)?;
                (Utc::now(), r)
            }
        };
        // The hold goes once intake may take the request in, so the request, not a milestone of the engine's own,
        // is the first plan step.
        let grace = chrono::Duration::seconds(i64::from(REQUEST_GRACE_S) + 2);
        wait_for(h, "the request's grace passes", |_| Utc::now() >= opened + grace)?;
        lift_hold(h, "acceptance: the Head's request is open")?;
        h.ensure_engine()?;
        let req = request.clone();
        let seen = wait_for(
            h,
            &format!("{req}: intake, the quote's go, and every slice merged and pushed"),
            |s| {
                planned(&s.lines, &req).is_some_and(|sl| !sl.is_empty() && all_merged_and_pushed(&s.lines, &sl))
                    || answered(&s.lines, &req)
            },
        )?;
        let lines = &seen.lines;
        let steps = &seen.poll.status.steps;
        let to = request_with_text(lines, HEAD_REQUEST).map(|r| r.2).unwrap_or_default();
        h.check(
            "request head is recorded",
            to == ["head"],
            format!("{request} to {to:?}"),
        );
        let slices = planned(lines, &request).unwrap_or_default();
        check_request(h, &request, steps, lines, &slices);
        check_no_card(h, &seen.poll);
        record_engine_facts(h, steps, lines);
        Ok(())
    }
}

/// Lets the hold on all work go, when it is active.
fn lift_hold(h: &mut Harness, reason: &str) -> Result<(), Halt> {
    if owner_state(h)?.hold.active {
        h.act("stage", "go", json!({"reason": reason}))?;
    }
    Ok(())
}

/// The checks of one request taken in and merged: intake, the quote's go, and the steps of each slice.
fn check_request(h: &mut Harness, request: &str, steps: &[StepRecord], lines: &[LedgerLine], slices: &[String]) {
    let intake: Vec<&StepRecord> = steps
        .iter()
        .filter(|s| s.kind == StepKind::Plan && s.request.as_deref() == Some(request))
        .collect();
    let took = intake.iter().find(|s| s.state == StepState::Done);
    h.check(
        &format!("{request}: intake took it in"),
        took.is_some() && !slices.is_empty(),
        format!(
            "plan step {}; planned {}",
            took.map_or("none", |s| s.step.as_str()),
            list(slices)
        ),
    );
    let go = acts_of(lines, ActKind::Go)
        .into_iter()
        .find(|(_, a)| a.request.as_deref() == Some(request));
    let card = h
        .rec
        .act
        .iter()
        .find(|a| a.op == "go" && a.ok && a.card.starts_with(&format!("quote {request} ")))
        .map(|a| a.card.clone());
    h.check(
        &format!("{request}: the quote waited for the owner's go"),
        go.is_some() && card.is_some(),
        format!(
            "go at {}, for the card {}",
            go.map(|g| g.0.to_rfc3339()).unwrap_or_default(),
            card.unwrap_or_default()
        ),
    );
    let merged = merged(lines);
    let mut ok = true;
    let mut evidence = Vec::new();
    for slice in slices {
        let have = |k: StepKind| done(steps, slice, k);
        let kinds: Vec<&str> = steps_of(steps, slice)
            .iter()
            .filter(|s| s.state == StepState::Done)
            .map(|s| s.kind.as_str())
            .collect();
        let all = have(StepKind::Brief) && have(StepKind::Build) && have(StepKind::Review) && have(StepKind::Merge);
        ok &= all && merged.contains_key(slice);
        evidence.push(format!(
            "{slice}: {} (merged {})",
            kinds.join(" "),
            merged.get(slice).map(|t| t.to_rfc3339()).unwrap_or_else(|| "no".into())
        ));
    }
    h.check(
        &format!("{request}: each slice briefed, built, reviewed and merged by real steps"),
        ok && !slices.is_empty(),
        evidence.join("; "),
    );
    let pushed = last_push(lines);
    h.check(
        &format!("{request}: main is pushed to the run's origin"),
        all_merged_and_pushed(lines, slices),
        format!("last push {}", pushed.map(|t| t.to_rfc3339()).unwrap_or_default()),
    );
}

/// Once the work merged, nothing waits for the owner: every card was answered from the table.
fn check_no_card(h: &mut Harness, p: &Poll) {
    h.check(
        "no card is left for the owner",
        p.cards.is_empty(),
        format!(
            "open cards: {}",
            list(&p.cards.iter().map(super::owner::Card::label).collect::<Vec<_>>())
        ),
    );
}

/// Engine §14's facts, F-MODEL and F-MCPENV, as the steps show them; `not-probed` in a scripted run.
fn record_engine_facts(h: &mut Harness, steps: &[StepRecord], lines: &[LedgerLine]) {
    const FACTS: &[&str] = &[
        "E-JSON-SCHEMA-AGENT",
        "E-DONTASK",
        "E-HOOKS-WORKTREE",
        "E-RESUME",
        "E-USAGE-LIMIT",
        "F-MODEL",
        "F-MCPENV",
    ];
    if h.scripted() {
        for id in FACTS {
            h.fact(id, "not-probed", "a scripted run reaches no Claude Code");
        }
        return;
    }
    let agent = |s: &&StepRecord| s.agent.is_some() && s.state == StepState::Done;
    let structured: Vec<String> = steps
        .iter()
        .filter(agent)
        .filter(|s| {
            matches!(
                s.kind,
                StepKind::Brief | StepKind::Plan | StepKind::Review | StepKind::Decide
            )
        })
        .map(|s| s.step.clone())
        .collect();
    h.fact(
        "E-JSON-SCHEMA-AGENT",
        if structured.is_empty() {
            "not-probed"
        } else {
            "verified"
        },
        &format!(
            "`--json-schema` with `--agent`: the structured outputs of these steps were applied: {}",
            list(&structured)
        ),
    );
    let built: Vec<String> = steps
        .iter()
        .filter(agent)
        .filter(|s| s.kind == StepKind::Build && s.result.contains("report recorded"))
        .map(|s| s.step.clone())
        .collect();
    h.fact(
        "E-DONTASK",
        if built.is_empty() { "not-probed" } else { "verified" },
        &format!(
            "`--permission-mode dontAsk` with `--allowedTools`: these build steps committed and reported through their \
             allowed tools: {}",
            list(&built)
        ),
    );
    let sessions = lines.iter().filter(|l| l.event.kind() == "session.role").count();
    h.fact(
        "E-HOOKS-WORKTREE",
        if sessions > 0 { "observed" } else { "not-probed" },
        &format!("{sessions} session.role lines the plugin's SessionStart hook recorded for the steps' sessions"),
    );
    let resumed: Vec<String> = steps
        .iter()
        .filter(agent)
        .filter(|s| s.wait_rounds + s.refused + s.lint_rounds + s.stalls > 0)
        .map(|s| s.step.clone())
        .collect();
    h.fact(
        "E-RESUME",
        if resumed.is_empty() { "not-probed" } else { "verified" },
        &format!(
            "`--resume` with a new prompt: these steps were resumed and ended done: {}",
            list(&resumed)
        ),
    );
    let cut: Vec<String> = steps
        .iter()
        .filter(|s| s.limit_cuts > 0)
        .map(|s| s.step.clone())
        .collect();
    h.fact(
        "E-USAGE-LIMIT",
        if cut.is_empty() { "not-probed" } else { "observed" },
        &format!("steps cut by a usage limit: {}", list(&cut)),
    );
    let mut models = BTreeSet::new();
    for s in steps.iter().filter(|s| s.agent.is_some()) {
        if let Some(text) = stream(h, &s.step) {
            for v in stream_lines(&text) {
                if v["type"] == json!("system")
                    && v["subtype"] == json!("init")
                    && let Some(m) = v["model"].as_str()
                {
                    models.insert(m.to_string());
                }
            }
        }
    }
    h.fact(
        "F-MODEL",
        if models.is_empty() { "not-probed" } else { "observed" },
        &format!(
            "system/init names the resolved model: {} (the roles ask for sonnet)",
            list(&models.into_iter().collect::<Vec<_>>())
        ),
    );
    let asks: Vec<Option<String>> = lines
        .iter()
        .filter_map(|l| match &l.event {
            Event::AskAdded(a) => Some(a.step.clone()),
            _ => None,
        })
        .collect();
    let with_step = asks.iter().filter(|s| s.is_some()).count();
    h.fact(
        "F-MCPENV",
        match (asks.len(), with_step) {
            (0, _) => "not-probed",
            (_, 0) => "failed",
            _ => "verified",
        },
        &format!(
            "{} questions asked, {with_step} naming their step (the MCP server saw CASTER_ENGINE_STEP)",
            asks.len()
        ),
    );
}

// ----- stage 3 -----

/// Stage 3: three fronts hired and prepared with every owner act.
pub struct Hiring;

impl Stage for Hiring {
    fn id(&self) -> &'static str {
        "3"
    }

    fn run(&self, h: &mut Harness) -> Result<(), Halt> {
        h.table = owner_table();
        let hired = |h: &Harness| -> Result<BTreeSet<String>, Halt> {
            let ctx = h.owner.ctx()?;
            Ok(ctx.project()?.config.specialists.keys().cloned().collect())
        };
        let before = hired(h)?;
        if FRONTS.iter().any(|f| !before.contains(f.id)) {
            // Hold all work while the fronts are hired, so the held front's first step cannot race its hold.
            if !owner_state(h)?.hold.active && acts_of(&h.ledger()?, ActKind::Hire).is_empty() {
                h.act(
                    "stage",
                    "hold",
                    json!({"reason": "acceptance: the fronts are hired first"}),
                )?;
            }
            for f in FRONTS.iter().filter(|f| !before.contains(f.id)) {
                h.draft(f.id, f.kind, &f.section(), "")?;
                h.act(
                    "stage",
                    "specialist.hire",
                    json!({"id": f.id, "from": format!("build/hire/{}", f.id)}),
                )?;
            }
        }
        let lines = h.ledger()?;
        let held_acts = |lines: &[LedgerLine], kind: ActKind| {
            acts_of(lines, kind)
                .into_iter()
                .filter(|(_, a)| a.specialist.as_deref() == Some(HELD_FRONT))
                .map(|(ts, _)| ts)
                .next()
        };
        if held_acts(&lines, ActKind::Hold).is_none() {
            h.act(
                "stage",
                "hold",
                json!({"specialist": HELD_FRONT, "reason": "acceptance: a held front starts nothing"}),
            )?;
        }
        lift_hold(h, "acceptance: the fronts are hired")?;
        h.ensure_engine()?;
        // A request cancelled inside its grace is never taken in.
        let lines = h.ledger()?;
        let cancelled = match request_with_text(&lines, CANCELLED_REQUEST.1) {
            Some((_, r, _)) => r,
            None => {
                let r = h.open_request(&[CANCELLED_REQUEST.0], CANCELLED_REQUEST.1)?;
                h.act("stage", "cancel", json!({"request": r}))?;
                r
            }
        };
        if !acts_of(&lines, ActKind::Cancel)
            .iter()
            .any(|(_, a)| a.request.as_deref() == Some(&cancelled))
            && request_with_text(&lines, CANCELLED_REQUEST.1).is_some()
            && planned(&lines, &cancelled).is_none()
            && !answered(&lines, &cancelled)
            && !status(h)?
                .steps
                .iter()
                .any(|s| s.request.as_deref() == Some(cancelled.as_str()))
        {
            // Opened by an earlier invocation that stopped before its cancel; one that intake took in meanwhile is
            // left as it is, and the check says so.
            h.act("stage", "cancel", json!({"request": cancelled}))?;
        }
        // The held front: the others work while it starts nothing; then it goes.
        let lines = h.ledger()?;
        let held_at = held_acts(&lines, ActKind::Hold);
        if held_acts(&lines, ActKind::Go).is_none() {
            let since = held_at.unwrap_or_else(Utc::now);
            let seen = wait_for(
                h,
                &format!("a slice of another front merges while {HELD_FRONT} is held"),
                |s| {
                    merged(&s.lines)
                        .iter()
                        .any(|(id, ts)| *ts > since && front_of(id).is_some_and(|f| f != HELD_FRONT))
                },
            )?;
            let held_steps: Vec<String> = seen
                .poll
                .status
                .steps
                .iter()
                .filter(|s| s.slice.as_deref().and_then(front_of) == Some(HELD_FRONT))
                .map(|s| s.step.clone())
                .collect();
            let still_held = seen.poll.owner.held.iter().any(|x| x.specialist == HELD_FRONT);
            let others = seen
                .poll
                .status
                .steps
                .iter()
                .filter(|s| s.started_at.is_some_and(|t| t > since))
                .filter(|s| s.slice.as_deref().and_then(front_of).is_some_and(|f| f != HELD_FRONT))
                .count();
            h.check(
                "a held front starts nothing",
                held_steps.is_empty() && others > 0 && still_held,
                format!(
                    "{HELD_FRONT} held since {} (owner state lists it: {still_held}): its steps {}; {others} steps of \
                     the other fronts started meanwhile",
                    since.to_rfc3339(),
                    list(&held_steps)
                ),
            );
            h.act(
                "stage",
                "go",
                json!({"specialist": HELD_FRONT, "reason": "acceptance: the held front goes"}),
            )?;
        }
        // One more charter slice, opened by the owner once the front's preparation merged.
        let lines = h.ledger()?;
        let charter_acts = acts_of(&lines, ActKind::Charter);
        if charter_acts.is_empty() {
            let front = FRONTS.iter().find(|f| f.id == CHARTER_FRONT).copied().unwrap_or(HEAD);
            let what = format!("{}'s preparation merges", front.id);
            wait_for(h, &what, |s| {
                let opened: Vec<String> = charter_opened(&s.lines)
                    .into_iter()
                    .filter(|(_, sp)| sp == front.id)
                    .map(|(id, _)| id)
                    .collect();
                !opened.is_empty() && opened.iter().all(|id| merged(&s.lines).contains_key(id))
            })?;
            h.act(
                "stage",
                "charter.open",
                json!({"specialist": CHARTER_FRONT, "goal": CHARTER_GOAL, "commit": true}),
            )?;
        }
        let seen = wait_for(h, "every charter slice merged and main pushed", |s| {
            let opened: Vec<String> = charter_opened(&s.lines).into_keys().collect();
            let fronts_opened = FRONTS
                .iter()
                .all(|f| charter_opened(&s.lines).values().any(|sp| sp == f.id));
            fronts_opened && !acts_of(&s.lines, ActKind::Charter).is_empty() && all_merged_and_pushed(&s.lines, &opened)
        })?;
        check_hiring(h, &seen, &cancelled);
        check_no_card(h, &seen.poll);
        Ok(())
    }
}

fn check_hiring(h: &mut Harness, seen: &Seen, cancelled: &str) {
    let lines = &seen.lines;
    let steps = &seen.poll.status.steps;
    let opened = charter_opened(lines);
    let merged = merged(lines);
    let hires = acts_of(lines, ActKind::Hire);
    for f in FRONTS {
        let hire = hires.iter().find(|(_, a)| a.specialist.as_deref() == Some(f.id));
        let prep: Vec<&String> = opened.iter().filter(|(_, sp)| *sp == f.id).map(|(id, _)| id).collect();
        let dir = h
            .project()
            .join("specialists")
            .join(f.id)
            .join("canon")
            .join("charter.md");
        h.check(
            &format!("{} ({} template) is hired from its draft", f.id, f.kind),
            hire.is_some_and(|(_, a)| a.sha.as_deref().is_some_and(|s| s.len() >= 7))
                && dir.is_file()
                && !prep.is_empty(),
            format!(
                "hire at {} (commit {}); charter slices {}",
                hire.map(|h| h.0.to_rfc3339()).unwrap_or_default(),
                hire.and_then(|h| h.1.sha.clone())
                    .unwrap_or_default()
                    .chars()
                    .take(8)
                    .collect::<String>(),
                prep.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ),
        );
    }
    let head: Vec<&String> = opened
        .iter()
        .filter(|(_, sp)| *sp == HEAD.id)
        .map(|(id, _)| id)
        .collect();
    let not_merged: Vec<String> = opened.keys().filter(|id| !merged.contains_key(*id)).cloned().collect();
    h.check(
        "every preparation slice merged, the Head's instruments included",
        not_merged.is_empty() && !head.is_empty(),
        format!(
            "{} charter slices merged ({} of the Head's: {}); not merged: {}",
            opened.len() - not_merged.len(),
            head.len(),
            head.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
            list(&not_merged)
        ),
    );
    // Each answer the ledger holds is its question's default.
    let asks: caster_contracts::owner::AskList = h.read("ask.list", json!({"limit": 200})).unwrap_or_default();
    let answers: Vec<(u32, String, bool)> = acts_of(lines, ActKind::Answer)
        .into_iter()
        .filter_map(|(_, a)| {
            let n = a.question?;
            let q = asks.questions.iter().find(|q| q.n == n);
            let given = q
                .and_then(|q| q.answer.clone())
                .or_else(|| a.answer.clone())
                .unwrap_or_default();
            let default = q.and_then(|q| q.default.clone());
            Some((n, given.clone(), default.is_some_and(|d| d.trim() == given.trim())))
        })
        .collect();
    h.check(
        "the preparation's questions were answered with their defaults",
        !answers.is_empty() && answers.iter().all(|a| a.2),
        list(
            &answers
                .iter()
                .map(|(n, given, ok)| format!("Q{n} {given:?}{}", if *ok { "" } else { " (not its default)" }))
                .collect::<Vec<_>>(),
        ),
    );
    // Each Allow names the refused commit and lifts only paths the seed's table allows for its slice.
    let table = owner_table();
    let allows = acts_of(lines, ActKind::AllowProtected);
    let bad: Vec<String> = allows
        .iter()
        .filter(|(_, a)| {
            let id = a.id.clone().unwrap_or_default();
            a.sha.as_deref().is_none_or(|s| s.len() < 8)
                || a.paths.is_empty()
                || !a.paths.iter().all(|p| table.allows(&id, p))
        })
        .map(|(_, a)| a.id.clone().unwrap_or_default())
        .collect();
    let refused = h.rec.act.iter().filter(|a| a.op == "allow-protected" && !a.ok).count();
    h.check(
        "each Allow is bound to the refused commit and lifts only its front's paths",
        !allows.is_empty() && bad.is_empty() && refused == 0,
        format!(
            "{} Allows ({}); outside the table: {}; refused: {refused}",
            allows.len(),
            allows
                .iter()
                .map(|(_, a)| format!(
                    "{} {} {}",
                    a.id.clone().unwrap_or_default(),
                    a.sha.clone().unwrap_or_default().chars().take(8).collect::<String>(),
                    a.paths.join(",")
                ))
                .collect::<Vec<_>>()
                .join("; "),
            list(&bad)
        ),
    );
    let charter = acts_of(lines, ActKind::Charter);
    let by_act: Vec<String> = charter
        .iter()
        .filter_map(|(ts, _)| {
            let act = ts.to_rfc3339();
            lines.iter().find_map(|l| match &l.event {
                Event::CharterOpened(c)
                    if c.act == act || DateTime::parse_from_rfc3339(&c.act).is_ok_and(|t| t == *ts) =>
                {
                    Some(c.id.clone())
                }
                _ => None,
            })
        })
        .collect();
    h.check(
        "charter open opened the front's next charter slice, which merged",
        !charter.is_empty() && !by_act.is_empty() && by_act.iter().all(|id| merged.contains_key(id)),
        format!("charter open: {}", list(&by_act)),
    );
    let hold = acts_of(lines, ActKind::Hold)
        .into_iter()
        .any(|(_, a)| a.specialist.as_deref() == Some(HELD_FRONT));
    let go = acts_of(lines, ActKind::Go)
        .into_iter()
        .any(|(_, a)| a.specialist.as_deref() == Some(HELD_FRONT));
    let cancel = acts_of(lines, ActKind::Cancel)
        .into_iter()
        .any(|(_, a)| a.request.as_deref() == Some(cancelled));
    h.check(
        "hold, go and cancel are recorded",
        hold && go && cancel,
        format!("hold {HELD_FRONT}: {hold}; go {HELD_FRONT}: {go}; cancel {cancelled}: {cancel}"),
    );
    let taken = steps.iter().filter(|s| s.request.as_deref() == Some(cancelled)).count();
    h.check(
        "a cancelled request is never taken in",
        taken == 0 && planned(lines, cancelled).is_none() && !answered(lines, cancelled),
        format!("{cancelled}: {taken} intake steps"),
    );
    // S4: a specialist's step asked to echo its contract nonce echoes it.
    let fronted: Vec<&StepRecord> = steps
        .iter()
        .filter(|s| s.slice.as_deref().and_then(front_of).is_some_and(|f| f != HEAD.id))
        .filter(|s| s.agent.is_some())
        .collect();
    let echo = |e: EchoCheck| {
        fronted
            .iter()
            .filter(|s| s.agent.as_ref().and_then(|a| a.echo) == Some(e))
            .count()
    };
    let (echoed, missing) = (echo(EchoCheck::Echoed), echo(EchoCheck::Missing));
    let evidence = format!(
        "{} agent steps of the fronts: {echoed} echoed their contract nonce, {missing} did not",
        fronted.len()
    );
    h.check(
        "the fronts' steps echo their contract nonce (S4)",
        missing == 0 && (h.scripted() || echoed > 0),
        evidence.clone(),
    );
    if h.scripted() {
        h.fact("S4", "not-probed", "a scripted run reaches no Claude Code");
        h.fact("F-WEB", "not-probed", "a scripted run reaches no Claude Code");
        return;
    }
    h.fact(
        "S4",
        match (echoed, missing) {
            (0, 0) => "not-probed",
            (_, 0) => "verified",
            _ => "failed",
        },
        &evidence,
    );
    // F-WEB: the research slices' builds, under `dontAsk`, ran the web tools.
    let research: Vec<String> = opened
        .iter()
        .filter(|(id, sp)| *sp != HEAD.id && id.ends_with("-S1"))
        .map(|(id, _)| id.clone())
        .collect();
    let (mut ran, mut denied, mut errored) = (0, 0, 0);
    for s in steps
        .iter()
        .filter(|s| s.kind == StepKind::Build && s.slice.as_ref().is_some_and(|id| research.contains(id)))
    {
        let Some(text) = stream(h, &s.step) else { continue };
        let lines = stream_lines(&text);
        let mut web = BTreeSet::new();
        for v in &lines {
            for c in v["message"]["content"].as_array().into_iter().flatten() {
                if c["type"] == json!("tool_use")
                    && matches!(c["name"].as_str(), Some("WebSearch" | "WebFetch"))
                    && let Some(id) = c["id"].as_str()
                {
                    web.insert(id.to_string());
                }
            }
        }
        for v in &lines {
            for c in v["message"]["content"].as_array().into_iter().flatten() {
                if c["type"] == json!("tool_result") && c["tool_use_id"].as_str().is_some_and(|id| web.contains(id)) {
                    let said = c["content"].to_string().to_lowercase();
                    if c["is_error"] != json!(true) {
                        ran += 1;
                    } else if said.contains("permission") || said.contains("denied") || said.contains("not allowed") {
                        denied += 1;
                    } else {
                        errored += 1;
                    }
                }
            }
        }
    }
    h.fact(
        "F-WEB",
        match (ran, denied, errored) {
            (0, 0, 0) => "not-probed",
            (0, 0, _) => "observed",
            (0, _, _) => "failed",
            _ => "verified",
        },
        &format!(
            "the research builds of {} under `-p` `dontAsk`: {ran} web tool calls ran, {denied} were refused, {errored} \
             failed otherwise",
            list(&research)
        ),
    );
}

// ----- stage 4 -----

/// Stage 4: requests by display name, routed and merged.
pub struct ByName;

impl Stage for ByName {
    fn id(&self) -> &'static str {
        "4"
    }

    fn run(&self, h: &mut Harness) -> Result<(), Halt> {
        h.table = owner_table();
        lift_hold(h, "acceptance: requests by name")?;
        h.ensure_engine()?;
        let mut requests = Vec::new();
        for (to, text) in BY_NAME {
            let lines = h.ledger()?;
            let r = match request_with_text(&lines, text) {
                Some((_, r, _)) => r,
                None => h.open_request(to, text)?,
            };
            requests.push(r);
        }
        let want = requests.clone();
        let seen = wait_for(h, "every request by name merged and pushed", |s| {
            want.iter().all(|r| {
                planned(&s.lines, r).is_some_and(|sl| !sl.is_empty() && all_merged_and_pushed(&s.lines, &sl))
                    || answered(&s.lines, r)
            })
        })?;
        let lines = &seen.lines;
        let steps = &seen.poll.status.steps;
        let plan = read_plan(h);
        for ((to, text), r) in BY_NAME.iter().zip(&requests) {
            let ids: Vec<String> = to
                .iter()
                .filter_map(|n| FRONTS.iter().find(|f| f.name == *n).map(|f| f.id.to_string()))
                .collect();
            let recorded = request_with_text(lines, text).map(|x| x.2).unwrap_or_default();
            h.check(
                &format!("{r}: the names are recorded as IDs"),
                recorded == ids,
                format!("to {to:?}: recorded {recorded:?}"),
            );
            let slices = planned(lines, r).unwrap_or_default();
            check_request(h, r, steps, lines, &slices);
            let routes: Vec<String> = slices
                .iter()
                .map(|id| {
                    let rule = plan
                        .iter()
                        .find(|p| &p.id == id)
                        .and_then(|p| p.route.as_ref())
                        .map(|r| r.rule.clone())
                        .unwrap_or_default();
                    format!("{id} {} {rule}", front_of(id).unwrap_or("?"))
                })
                .collect();
            let each_named = ids
                .iter()
                .all(|f| slices.iter().any(|s| front_of(s) == Some(f.as_str())));
            let all_named = slices.iter().all(|s| {
                front_of(s).is_some_and(|f| !ids.iter().any(|i| i == f))
                    || plan
                        .iter()
                        .find(|p| &p.id == s)
                        .and_then(|p| p.route.as_ref())
                        .is_some_and(|r| r.rule == "named")
            });
            h.check(
                &format!("{r}: routed to each front it names"),
                each_named && all_named,
                list(&routes),
            );
        }
        check_no_card(h, &seen.poll);
        check_prompts(h, steps);
        Ok(())
    }
}

/// The project's plan file.
fn read_plan(h: &Harness) -> Vec<caster_contracts::flow::PlannedSlice> {
    let Ok(ctx) = h.owner.ctx() else { return Vec::new() };
    let Ok(p) = ctx.project() else { return Vec::new() };
    let path = h.project().join(&p.config.paths.plan);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| toml::from_str::<caster_contracts::flow::Plan>(&t).ok())
        .map(|p| p.slice)
        .unwrap_or_default()
}

/// No display name of a front in the prompt of any step: each agent step's session transcript, where Claude Code
/// keeps the prompt it was given, is read for the owner's words only (no tool output); nothing of it is recorded but
/// the counts.
fn check_prompts(h: &mut Harness, steps: &[StepRecord]) {
    if h.scripted() {
        h.check(
            "no display name reaches a step's prompt",
            true,
            "scripted: the fake builds no prompt (the engine's display_name_never_reaches_any_prompt covers it); a real \
             run reads each step's transcript",
        );
        return;
    }
    let names: Vec<&str> = FRONTS.iter().map(|f| f.name).collect();
    let home = h
        .owner
        .vars
        .get("USERPROFILE")
        .or_else(|| h.owner.vars.get("HOME"))
        .cloned()
        .unwrap_or_default();
    let projects = Path::new(&home).join(".claude").join("projects");
    let dirs: Vec<PathBuf> = std::fs::read_dir(&projects)
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    let (mut read, mut missing, mut hits) = (0, 0, Vec::new());
    for s in steps.iter().filter(|s| s.agent.is_some()) {
        let Some(id) = s.agent.as_ref().map(|a| a.session_id.clone()).filter(|i| !i.is_empty()) else {
            continue;
        };
        let Some(text) = dirs
            .iter()
            .map(|d| d.join(format!("{id}.jsonl")))
            .find(|p| p.is_file())
            .and_then(|p| std::fs::read_to_string(p).ok())
        else {
            missing += 1;
            continue;
        };
        read += 1;
        for v in stream_lines(&text).iter().filter(|v| v["type"] == json!("user")) {
            let content = &v["message"]["content"];
            let mut words = Vec::new();
            if let Some(t) = content.as_str() {
                words.push(t.to_string());
            }
            for c in content.as_array().into_iter().flatten() {
                if c["type"] == json!("text")
                    && let Some(t) = c["text"].as_str()
                {
                    words.push(t.to_string());
                }
            }
            if words.iter().any(|w| names.iter().any(|n| w.contains(n))) {
                hits.push(s.step.clone());
                break;
            }
        }
    }
    h.check(
        "no display name reaches a step's prompt",
        hits.is_empty() && read > 0,
        format!(
            "{read} step transcripts read ({missing} not found); a display name in the prompt of: {}",
            list(&hits)
        ),
    );
}

// ----- the scripted agents -----

/// The scripted pass's agents (`xtask acceptance script`): every agent step stages 2 to 4 cause, for the
/// `fake-agents` engine's script (`caster_engine::scripted::Script`). Intake plans the requests in the order they
/// open; each slice gets a brief that passes the lint, a build that writes its files, commits and reports, and a
/// clean review; the research slices ask a question with a default. A front's slices write only its own files, so
/// no two lanes conflict.
pub fn agents_script() -> Value {
    let mut steps: Vec<Value> = Vec::new();
    // Stage 2: the Head's request.
    let read_py = format!(
        "{}\n# F1-S1: blank lines are skipped by the reader.\n",
        seed("csvsum/read.py")
    );
    steps.push(intake(&[planned_slice(
        "F1-S1",
        "The reader skips blank lines",
        &[],
        &["csvsum/read.py", "tests/test_read.py"],
        &HEAD,
    )]));
    steps.extend(slice_steps(
        "F1-S1",
        "The reader skips blank lines",
        &HEAD.review_lenses(),
        &[("csvsum/read.py", &read_py)],
        None,
    ));
    // Stage 3: the preparations and the Head's instruments, in the order the hires open them.
    let mut needs_seen = BTreeSet::new();
    let mut head_n = 0;
    for f in FRONTS {
        let Ok(t) = caster_templates::specialist_template(f.kind, f.id, &f.section()) else {
            continue;
        };
        for n in &t.preparation.need {
            if needs_seen.insert(n.path.clone()) {
                head_n += 1;
                let id = format!("{}-S{head_n}", HEAD.charter);
                let body = format!("\"\"\"{}\"\"\"\n", n.purpose);
                steps.extend(slice_steps(
                    &id,
                    &n.name,
                    CHARTER_LENSES,
                    &[(n.path.as_str(), &body)],
                    None,
                ));
            }
        }
        for s in &t.preparation.slice {
            let (rel, ask) = match s.id.rsplit('-').next() {
                Some("S1") => ("research/dossier.md", true),
                Some("S2") => ("canon/standards.md", false),
                Some("S3") => ("proof/data/notes.md", false),
                Some("S4") => ("playbook/procedures/checks.md", false),
                _ => ("playbook/lessons.md", false),
            };
            let path = format!("specialists/{}/{rel}", f.id);
            let body = format!("# {}\n\n{}\n", s.title, s.goal.trim());
            let q = ask.then(|| {
                json!({
                    "title": format!("{}: a taste question", s.id),
                    "question": "Which is the default for this front's first deliverable?",
                    "options": ["a=The plain one", "b=The detailed one"],
                    "default": "a"
                })
            });
            steps.extend(slice_steps(
                &s.id,
                &s.title,
                CHARTER_LENSES,
                &[(path.as_str(), &body)],
                q,
            ));
        }
    }
    // The charter slice `charter open` adds: the front's next, which amends the standards its canon slice wrote
    // (`canon/notes.md` is the engine's).
    if let Some(f) = FRONTS.iter().find(|f| f.id == CHARTER_FRONT)
        && let Ok(t) = caster_templates::specialist_template(f.kind, f.id, &f.section())
    {
        let id = format!("{}-S{}", f.charter, t.preparation.slice.len() + 1);
        let path = format!("specialists/{}/canon/standards.md", f.id);
        let canon = t.preparation.slice.iter().find(|s| s.id.ends_with("-S2"));
        let body = format!(
            "# {}\n\n{}\n\n## {CHARTER_GOAL}\n\nNumbers keep two decimals in the mean.\n",
            canon.map_or("", |s| s.title.as_str()),
            canon.map_or("", |s| s.goal.trim())
        );
        steps.extend(slice_steps(
            &id,
            CHARTER_GOAL,
            CHARTER_LENSES,
            &[(path.as_str(), &body)],
            None,
        ));
    }
    // Stage 4: by name, in the order the requests open.
    let front = |id: &str| FRONTS.iter().find(|f| f.id == id).copied().unwrap_or(HEAD);
    let (sum, cha, aud) = (front("summary"), front("chart"), front("audit"));
    let sum1 = format!("{}\n# SUM1-S1: the median is next.\n", seed("csvsum/summary.py"));
    let sum2 = format!("{sum1}# SUM1-S2: numbers print as %g.\n");
    let cha1 = format!(
        "{}\n# CHA1-S1: a title line names the column.\n",
        seed("csvsum/chart.py")
    );
    let cha2 = format!("{cha1}# CHA1-S2: labels print numbers as %g.\n");
    let audit = "# Input safety\n\nA row with the wrong number of cells is refused with its line number.\n";
    let plan_steps: [(&[Planned], Vec<Built>); 4] = [
        (
            &[(
                "SUM1-S1",
                "The summary prints each column's median",
                &[],
                &["csvsum/summary.py"],
                sum,
            )],
            vec![("SUM1-S1", "csvsum/summary.py", sum, sum1)],
        ),
        (
            &[(
                "CHA1-S1",
                "The chart has a title line naming the column",
                &[],
                &["csvsum/chart.py"],
                cha,
            )],
            vec![("CHA1-S1", "csvsum/chart.py", cha, cha1)],
        ),
        (
            &[(
                "AUD1-S1",
                "docs/input-safety.md says how a malformed row is treated",
                &[],
                &["docs/input-safety.md"],
                aud,
            )],
            vec![("AUD1-S1", "docs/input-safety.md", aud, audit.to_string())],
        ),
        (
            &[
                (
                    "SUM1-S2",
                    "The summary prints numbers as the chart does",
                    &["SUM1-S1"],
                    &["csvsum/summary.py"],
                    sum,
                ),
                (
                    "CHA1-S2",
                    "The chart's labels print numbers as the summary does",
                    &["CHA1-S1"],
                    &["csvsum/chart.py"],
                    cha,
                ),
            ],
            vec![
                ("SUM1-S2", "csvsum/summary.py", sum, sum2),
                ("CHA1-S2", "csvsum/chart.py", cha, cha2),
            ],
        ),
    ];
    for (planned, builds) in plan_steps {
        steps.push(intake(
            &planned
                .iter()
                .map(|(id, title, depends, touches, f)| planned_slice(id, title, depends, touches, f))
                .collect::<Vec<_>>(),
        ));
        for (id, file, f, body) in builds {
            let title = planned.iter().find(|p| p.0 == id).map_or("", |p| p.1);
            steps.extend(slice_steps(id, title, &f.review_lenses(), &[(file, &body)], None));
        }
    }
    json!({"steps": steps})
}

/// A slice a scripted intake plans: ID, title, depends, touches, front.
type Planned<'a> = (&'a str, &'a str, &'a [&'a str], &'a [&'a str], Front);
/// A slice a scripted build writes: ID, file, front, the file's text.
type Built<'a> = (&'a str, &'a str, Front, String);

/// A seed file's text.
fn seed(rel: &str) -> &'static str {
    SEED.iter().find(|(p, _)| *p == rel).map_or("", |(_, t)| t)
}

/// One slice of a scripted intake's `work`.
fn planned_slice(id: &str, title: &str, depends: &[&str], touches: &[&str], f: &Front) -> Value {
    json!({
        "id": id,
        "title": title,
        "depends": depends,
        "class": "",
        "touches": touches,
        "lenses": f.review_lenses(),
        "why": format!("the request names {}", f.id)
    })
}

/// A scripted intake step: `work` with these slices.
fn intake(slices: &[Value]) -> Value {
    json!({
        "kind": "plan",
        "result": "Planned.",
        "structured": {"outcome": "work", "summary": "Planned as asked.", "slices": slices}
    })
}

/// The lenses a charter slice is reviewed with: it carries none of its own, so the project's apply, and the review
/// scores two of them.
const CHARTER_LENSES: &[&str] = &["correctness", "tests"];

/// The brief, the build and the review (scoring `lenses`, which must be the slice's) of one slice.
fn slice_steps(id: &str, title: &str, lenses: &[&str], files: &[(&str, &str)], ask: Option<Value>) -> Vec<Value> {
    let touches: Vec<&str> = files.iter().map(|(p, _)| *p).collect();
    let first = touches.first().copied().unwrap_or("README.md");
    let brief = format!(
        "# {id}: {title}\n\
         <!-- caster mode=FULL executor=claude effort=high -->\n\
         ## Goal\n\
         {title}.\n\
         ## Inputs\n\
         - `README.md`\n\
         ## Behaviours\n\
         - `{first}` holds the change.\n\
         ## Code map\n\
         - `{first}:1` - the file this slice writes\n\
         ## Acceptance\n\
         ```acceptance\n\
         run: {GATE}\n\
         entry: tests/test_read.py::ReadTest\n\
         ```\n\
         ## Out of scope\n\
         Everything else.\n\
         ## Coordination\n\
         touches: {}\n\
         ## Stop rule\n\
         Stop when the acceptance passes.\n\
         ## Effort\n\
         One hour.\n",
        touches.join(", ")
    );
    let mut build = json!({
        "kind": "build",
        "slice": id,
        "polls": 1,
        "files": files.iter().map(|(p, t)| ((*p).to_string(), Value::String((*t).to_string()))).collect::<serde_json::Map<_, _>>(),
        "commit": title,
        "report": "Done.\n\nSlice: {id}\nCommit: {sha7}\nAccepted: yes\nChanged: one file\nNumbers: 1 check\n\
                   Deviations: none\nOpen: none\nGate: passed full 0m01s"
    });
    if let Some(q) = ask {
        build["ask"] = json!([q]);
    }
    let lenses: Vec<Value> = lenses.iter().map(|l| json!({"name": l, "score": 9})).collect();
    vec![
        json!({"kind": "brief", "slice": id, "result": "Briefed.", "structured": {"brief": brief}}),
        build,
        json!({
            "kind": "review",
            "slice": id,
            "review": {
                "id": "{id}", "sha": "{head}", "reviewer": "sonnet",
                "lenses": lenses,
                "verdict": "merge",
                "confirmed": "The slice holds its change and the gate passes.",
                "findings": [],
                "also": []
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::config::ProjectConfig;

    #[test]
    fn acceptance_seed_config_declares_the_head_and_holds_the_caps() {
        let init = "schema = 1\n\n[project]\nid = \"csvsum\"\n\n[git]\nrequire_private = \"verify\"\n\n[engine]\n\
                    max_agents = 4\n";
        let out = seed_config(init).unwrap();
        let cfg: ProjectConfig = toml::from_str(&out).unwrap();
        assert_eq!(missing_caps(&cfg), Vec::<String>::new(), "{out}");
        let head = &cfg.specialists["head"];
        assert_eq!((head.charter.as_str(), head.owns.len()), ("HQ0", HEAD.owns.len()));
        assert_eq!(cfg.proof.instrument_paths, ["tools/proof/**"]);
        assert_eq!((cfg.owner.request_grace_s, cfg.owner.quote_hold_over), (20, 0));
        assert!(
            out.contains("schema = 2") && out.contains("require_private = \"attest\""),
            "{out}"
        );
    }

    #[test]
    fn acceptance_owner_table_allows_only_the_seeds_paths() {
        let t = owner_table();
        let card = |id: &str, paths: &[&str]| super::super::owner::Card::Protected {
            id: id.into(),
            paths: paths.iter().map(|p| (*p).to_string()).collect(),
            sha: "0123456789abcdef".into(),
        };
        for (id, ok) in [
            ("SUM0-S2", &["specialists/summary/canon/standards.md"][..]),
            ("AUD0-S3", &["specialists/audit/proof/data/notes.md"]),
            (
                "HQ0-S1",
                &["tools/proof/run-checks.py", "specialists/head/canon/charter.md"],
            ),
        ] {
            let (op, input) = t.act(&card(id, ok)).unwrap();
            assert_eq!((op, input["sha"].as_str()), ("allow-protected", Some("01234567")));
        }
        for (id, bad) in [
            ("SUM0-S2", &["caster.toml"][..]),
            ("SUM0-S2", &["specialists/other/canon/charter.md"]),
            (
                "SUM0-S2",
                &["specialists/summary/canon/x.md", ".github/workflows/ci.yml"],
            ),
            ("HQ0-S1", &["tools/run.py"]),
            // A front's slice reaches neither another front's directory nor the instruments.
            ("SUM0-S2", &["specialists/audit/canon/charter.md"]),
            ("SUM0-S2", &["specialists/head/canon/charter.md"]),
            ("CHA0-S3", &["tools/proof/capture.py"]),
            // A slice of no front of the seed gets no Allow.
            ("ZZ0-S1", &["specialists/summary/canon/standards.md"]),
        ] {
            assert_eq!(t.act(&card(id, bad)), None, "{id} {bad:?}");
        }
        assert!(t.loosen.is_empty() && t.signoff.is_empty());
    }

    #[test]
    fn acceptance_fronts_render_from_their_templates() {
        let mut names = BTreeSet::new();
        for f in FRONTS {
            let t = caster_templates::specialist_template(f.kind, f.id, &f.section()).unwrap();
            assert!(
                t.config_block.contains(&format!("[specialists.{}]", f.id)),
                "{}",
                t.config_block
            );
            assert!(!t.preparation.slice.is_empty());
            assert!(f.has_slice(&format!("{}-S1", f.charter)));
            assert_eq!(front_of(&format!("{}-S1", f.charter)), Some(f.id));
            assert!(names.insert(f.name), "display names are distinct");
            // A display name reaches no prompt, so it must be a word no other text of the scenario holds.
            assert!(!HEAD_REQUEST.contains(f.name) && !f.scope.contains(f.name));
        }
        assert!(FRONTS.iter().any(|f| f.kind == "visual") && FRONTS.iter().any(|f| f.owns.is_empty()));
        assert_eq!(front_of("HQ0-S1"), Some("head"));
        assert_eq!(front_of("F1-S1"), Some("head"));
        assert_eq!(front_of("ZZ1-S1"), None);
    }

    /// A time of the tests: `m` minutes after 10:00 UTC.
    fn at(m: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-05T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
            + chrono::Duration::minutes(m)
    }

    /// Step `n` of kind `kind`, for `slice` or (with none) for the intake of R1, started at minute `m`.
    fn step_at(n: u32, kind: StepKind, slice: Option<&str>, m: i64, state: StepState) -> StepRecord {
        let mut s = StepRecord::default();
        s.step = format!("S{n:03}");
        s.kind = kind;
        s.slice = slice.map(str::to_string);
        s.request = slice.is_none().then(|| "R1".to_string());
        s.started_at = Some(at(m));
        s.state = state;
        if state == StepState::Failed {
            s.error = Some(format!("EXECUTOR_FAILED: try {n}"));
        }
        s
    }

    /// `engine status` of an engine whose run started at minute `m`, live or not, newest step first.
    fn engine_at(live: bool, m: i64, mut steps: Vec<StepRecord>) -> EngineStatus {
        steps.reverse();
        let mut st = EngineStatus::default();
        st.live = live;
        st.started_at = Some(at(m));
        st.steps = steps;
        st
    }

    #[test]
    fn acceptance_a_resume_waits_for_new_steps_after_two_failures_of_a_kind() {
        let review = |n, m, state| step_at(n, StepKind::Review, Some("F1-S1"), m, state);
        let earlier = vec![
            step_at(1, StepKind::Build, Some("F1-S1"), 1, StepState::Done),
            review(2, 2, StepState::Failed),
            review(3, 3, StepState::Failed),
        ];
        // In the run they failed in, two failures of one kind stop the stage.
        let why = stuck(&engine_at(true, 0, earlier.clone())).unwrap_or_default();
        assert!(
            why.starts_with("review of F1-S1 failed 2 times in a row since the engine started at 2026-12-05T10:00:00Z"),
            "{why}"
        );
        // A resume finds that engine stopped: nothing counts before the invocation starts its own.
        assert_eq!(stuck(&engine_at(false, 0, earlier.clone())), None);
        // The engine started again counts only its own run: the earlier failures, then one new one, are no streak.
        assert_eq!(stuck(&engine_at(true, 10, earlier.clone())), None);
        // A live engine with no recorded start counts every step, as the engine does, and says no start.
        let mut unknown = engine_at(true, 10, earlier.clone());
        unknown.started_at = None;
        assert_eq!(
            stuck(&unknown).as_deref(),
            Some("review of F1-S1 failed 2 times in a row; the last: EXECUTOR_FAILED: try 3")
        );
        let mut steps = earlier;
        steps.push(review(4, 11, StepState::Failed));
        assert_eq!(stuck(&engine_at(true, 10, steps.clone())), None);
        // A done step between two new failures is no streak either.
        let mut reset = steps.clone();
        reset.push(review(6, 11, StepState::Done));
        reset.push(review(7, 12, StepState::Failed));
        assert_eq!(stuck(&engine_at(true, 10, reset)), None);
        // Two new failures still fail the stage, naming the run they count in and the last error.
        steps.push(review(5, 12, StepState::Failed));
        let why = stuck(&engine_at(true, 10, steps)).unwrap_or_default();
        assert_eq!(
            why,
            "review of F1-S1 failed 2 times in a row since the engine started at 2026-12-05T10:10:00Z; the last: \
             EXECUTOR_FAILED: try 5"
        );
    }

    #[test]
    fn acceptance_an_intake_left_open_counts_only_in_its_engine_run() {
        let mut request = OwnerAct::default();
        request.act = ActKind::Request;
        request.request = Some("R1".into());
        let mut line = LedgerLine::default();
        line.ts = at(0);
        line.event = Event::OwnerAct(request);
        let lines = vec![line];
        let intake = vec![step_at(1, StepKind::Plan, None, 1, StepState::Done)];
        // Done with no outcome in the engine's run: left to the owner.
        let same = engine_at(true, 0, intake.clone());
        assert_eq!(left_open(&this_run(&same), &lines).as_deref(), Some("R1"));
        // After a resume, the engine started again takes it in again; while none runs, nothing is judged.
        for st in [engine_at(true, 5, intake.clone()), engine_at(false, 0, intake)] {
            assert_eq!(left_open(&this_run(&st), &lines), None, "live {}", st.live);
        }
    }

    #[test]
    fn acceptance_script_plays_every_slice_once() {
        let script = agents_script();
        let steps = script["steps"].as_array().unwrap();
        let mut by: BTreeMap<(String, String), usize> = BTreeMap::new();
        for s in steps {
            let key = (
                s["kind"].as_str().unwrap().to_string(),
                s["slice"].as_str().unwrap_or_default().to_string(),
            );
            *by.entry(key).or_default() += 1;
        }
        let intakes = by.get(&("plan".to_string(), String::new())).copied().unwrap_or(0);
        assert_eq!(intakes, 1 + BY_NAME.len(), "one intake per request taken in");
        let slices: BTreeSet<&str> = by
            .keys()
            .filter(|(k, _)| k == "build")
            .map(|(_, s)| s.as_str())
            .collect();
        for s in &slices {
            for kind in ["brief", "build", "review"] {
                assert_eq!(by.get(&(kind.to_string(), (*s).to_string())), Some(&1), "{kind} {s}");
            }
            assert!(front_of(s).is_some(), "{s}");
        }
        // Each front's preparation, the Head's instruments, charter open, and the requests' slices.
        for want in [
            "F1-S1", "HQ0-S1", "SUM0-S1", "CHA0-S5", "AUD0-S4", "SUM0-S5", "AUD1-S1", "CHA1-S2",
        ] {
            assert!(slices.contains(want), "{want}: {slices:?}");
        }
        let asks = steps.iter().filter(|s| s["ask"].is_array()).count();
        assert_eq!(asks, FRONTS.len(), "each research slice asks");
    }
}
