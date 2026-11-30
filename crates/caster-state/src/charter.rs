//! Charter slices (docs/design/specialists.md §6.2, §9.3): a specialist's `<TRACK>0-S<n>`, the only slices whose
//! lanes may change its canon and exam, open only by an owner act.
//!
//! `slice new` and a plan step refuse every charter ID ([`caster_core::config::is_charter_slice`]); a
//! [`CharterOpening`] is the one path that adds one: `charter open`, and the hire's preparation slices (§6.1), which
//! caster-adopt reaches through the `CharterPath` provider ([`StateCharter`]), as tier-3 crates never depend on
//! each other. It is no registry op, so no input of an op an agent may run reaches it, and it refuses without the owner
//! capability itself, so only the process of an owner act (the owner's terminal, or the desktop app's owner check)
//! gets past [`CharterOpening::begin`]. The engine's own process lacks that capability too: the design's "the engine
//! adds the slice in its own process" is the owner act's process here, which needs no engine step and works with the
//! engine stopped.
//!
//! An opening holds the ops-dir lock from [`CharterOpening::begin`] to [`CharterOpening::finish`]. It reads the plan
//! and the ledger's `charter.opened` records once, gives each slice the step `S<n>` one past every one of its
//! specialist's charter track that either names (so an ID this path opened is never handed out again, even after its
//! plan entry was removed; a charter-shaped slice planned before `slice new` refused them counts while it is in the
//! plan), and builds the new plan in memory. [`CharterOpening::finish`] appends the owner act, then one `charter.opened {id, specialist, act}` per
//! slice (`act` is the act line's `ts`), then writes the plan, so a planned charter slice always has its record and
//! a failure part way leaves at most a record with no slice, never a slice with no record. With `commit` the plan
//! file is then committed alone, after the lock is released, as `slice new --commit` does: the gate hook may take
//! minutes.

use crate::ops::PlanCommit;
use crate::owner;
use caster_contracts::flow::PlannedSlice;
use caster_contracts::ledger::{ActKind, CharterOpened, Event, LedgerLine, OwnerAct};
use caster_contracts::owner::CharterOpenOutput;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::ids::IdGrammar;
use caster_io::ledger::{Filter, Ledger};
use caster_io::opsfs::OpsLock;
use caster_op::{Capability, CharterPath, CharterSlice, Ctx, OpenedCharter, ProjectHandle};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The longest goal `charter open` takes: it is the slice's title, held to a plan step's limit on titles.
const TITLE_MAX: usize = 200;

/// The most characters of a charter slice's goal (its plan entry's `goal`, which the brief step quotes).
pub const GOAL_MAX: usize = 4000;

/// The op name `charter open` records its lines under.
const OP: &str = "charter.open";

fn usage(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
}

/// One owner act opening one or more charter slices, under one hold of the ops-dir lock (see the module doc).
pub struct CharterOpening<'a> {
    ctx: &'a Ctx,
    project: &'a ProjectHandle,
    grammar: IdGrammar,
    op: &'a str,
    act: OwnerAct,
    lock: OpsLock,
    ledger: Ledger,
    plan_path: PathBuf,
    /// The plan's text with the slices opened so far.
    plan: String,
    /// The highest `S<n>` named on each charter track: by the plan, by a `charter.opened` record, or by this opening.
    taken: BTreeMap<String, u64>,
    /// The slices opened so far, each with its specialist.
    opened: Vec<(String, PlannedSlice)>,
}

/// What [`CharterOpening::finish`] wrote.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Opened {
    /// The owner act as recorded, with its provenance.
    pub act: OwnerAct,
    /// Whether anything was written (false under `--plan`).
    pub recorded: bool,
    /// The slices opened, in order.
    pub slices: Vec<PlannedSlice>,
    /// With `commit`: the plan commit's subject (also under `--plan`) and SHA.
    pub subject: String,
    pub sha: String,
}

impl<'a> CharterOpening<'a> {
    /// Starts an opening for the owner act `act`, recorded under op `op`: refused without the owner capability or in
    /// an agent's environment, then the ops-dir lock is taken and the plan and the ledger's `charter.opened` records
    /// are read. An act that names a commit (`sha`, a hire's) opens once: refused (`TXN_CONFLICT`) when the ledger
    /// holds an act of the same kind for the same specialist and commit, checked under the lock, so two runs of one
    /// act never both record it.
    pub fn begin(ctx: &'a Ctx, op: &'a str, act: OwnerAct) -> Result<Self, CasterError> {
        ctx.caps.require(Capability::OwnerAct)?;
        caster_op::refuse_agent_writer(&ctx.env, "opening a charter slice")?;
        let project = ctx.project()?;
        let grammar = IdGrammar::from_cfg(&project.config.ids)?;
        let lock = caster_io::opsfs::lock(&project.ops_dir)?;
        let ledger = Ledger::open(&project.ops_dir)?;
        if let Some(sha) = act.sha.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let mut acts = Filter::default();
            acts.kinds = vec![Event::OwnerAct(OwnerAct::default()).kind().to_string()];
            let again = ledger.read(&acts)?.into_iter().any(|l| {
                matches!(&l.event, Event::OwnerAct(a) if a.act == act.act
                    && a.specialist == act.specialist
                    && a.sha.as_deref().map(str::trim) == Some(sha))
            });
            if again {
                return Err(CasterError::new(
                    ErrorCode::TxnConflict,
                    format!(
                        "the {} act of {} for commit {} is recorded already",
                        crate::ops::act_word(act.act),
                        act.specialist.as_deref().unwrap_or("the project"),
                        sha.get(..7).unwrap_or(sha)
                    ),
                ));
            }
        }
        let (plan_path, plan) = owner::plan_text(project)?;
        let mut taken: BTreeMap<String, u64> = BTreeMap::new();
        for s in owner::parse_plan(&plan)?.slice {
            note(&grammar, &mut taken, &s.id);
        }
        let mut records = Filter::default();
        records.kinds = vec![Event::CharterOpened(CharterOpened::default()).kind().to_string()];
        for line in ledger.read(&records)? {
            if let Event::CharterOpened(c) = line.event {
                note(&grammar, &mut taken, &c.id);
            }
        }
        Ok(Self {
            ctx,
            project,
            grammar,
            op,
            act,
            lock,
            ledger,
            plan_path,
            plan,
            taken,
            opened: Vec::new(),
        })
    }

    /// Opens the next charter slice of `specialist` (an ID of `[specialists]`) with `title` (on one line), `goal`
    /// (what it must produce, for its brief, kept as [`goal_text`] gives it, at most [`GOAL_MAX`] characters; empty:
    /// none) and `depends` (each a slice planned already, or opened earlier in this opening), and returns its ID.
    /// Refused when the specialist's `charter` makes no charter ID of the project's grammar that is that specialist's
    /// alone ([`caster_core::config::specialist_of`], as the merge and the hooks resolve it).
    pub fn open(
        &mut self,
        specialist: &str,
        title: &str,
        goal: &str,
        depends: &[String],
    ) -> Result<String, CasterError> {
        let cfg = &self.project.config;
        let Some(section) = cfg.specialists.get(specialist) else {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("no specialist {specialist:?} in [specialists]"),
            ));
        };
        let track = section.charter.trim();
        let n = self
            .taken
            .get(track)
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| {
                usage(format!(
                    "{track} has no next charter step: a slice of {} or a charter.opened record names a step of \
                     {track} with the largest number there is ({})",
                    cfg.paths.plan,
                    u64::MAX
                ))
            })?;
        let id = format!("{track}{}S{n}", self.grammar.separator());
        if track.is_empty() || self.grammar.charter_track_id(&id).as_deref() != Some(track) {
            return Err(CasterError::new(
                ErrorCode::ConfigInvalid,
                format!(
                    "the charter of {specialist} ({track:?}) makes no charter slice ID of this project's grammar \
                     ({id}): a track of [ids] ending in 0 whose steps may be S<n> (CFG031)"
                ),
            ));
        }
        if caster_core::config::specialist_of(cfg, &id) != Some(specialist) {
            return Err(CasterError::new(
                ErrorCode::ConfigInvalid,
                format!(
                    "{id} is not {specialist}'s alone under [specialists]: two specialists charter {track} (CFG031)"
                ),
            ));
        }
        let title = title.trim();
        if title.is_empty() || title.contains(['\n', '\r']) {
            return Err(usage(format!("the title of {id} must be one non-empty line")));
        }
        if title.chars().count() > TITLE_MAX {
            return Err(usage(format!(
                "the title of {id} is over {TITLE_MAX} characters, a plan step's limit on titles"
            )));
        }
        let goal = goal_text(goal);
        if goal.chars().count() > GOAL_MAX {
            return Err(usage(format!("the goal of {id} is over {GOAL_MAX} characters")));
        }
        let planned = owner::parse_plan(&self.plan)?;
        let mut deps: Vec<String> = Vec::new();
        for d in depends.iter().map(|d| d.trim()).filter(|d| !d.is_empty()) {
            if !planned.slice.iter().any(|s| s.id.trim() == d) {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!("{id} depends on {d}, which is not planned"),
                ));
            }
            if !deps.iter().any(|x| x == d) {
                deps.push(d.to_string());
            }
        }
        let mut s = PlannedSlice::default();
        s.id = id.clone();
        s.title = title.to_string();
        s.goal = goal;
        s.depends = deps;
        s.executor = caster_core::conventions::PRIMARY_EXECUTOR.to_string();
        self.plan = caster_formats::plan::add(&self.plan, &s).map_err(|e| match e {
            caster_formats::FormatError::Invalid(m) if m.contains("already planned") => {
                CasterError::new(ErrorCode::TxnConflict, m)
            }
            other => other.into_error(ErrorCode::Usage),
        })?;
        self.taken.insert(track.to_string(), n);
        self.opened.push((specialist.to_string(), s));
        Ok(id)
    }

    /// Records the act and a `charter.opened` per slice, then writes the plan (nothing under `--plan`), releases the
    /// lock and, with `commit`, commits the plan file alone. The act needs at least one slice opened. When the plan
    /// commit fails, what was written stays (the act, its records and the planned slices are consistent) and the
    /// error says to commit the plan once the gate passes.
    pub fn finish(self, commit: bool) -> Result<Opened, CasterError> {
        let Self {
            ctx,
            project,
            grammar,
            op,
            act,
            lock,
            ledger,
            plan_path,
            plan,
            opened,
            ..
        } = self;
        if opened.is_empty() {
            return Err(CasterError::new(
                ErrorCode::Internal,
                "the owner act opened no charter slice",
            ));
        }
        let slices: Vec<PlannedSlice> = opened.iter().map(|(_, s)| s.clone()).collect();
        let plan_commit = if commit {
            Some(PlanCommit::prepare(ctx, project, &grammar, &slices)?)
        } else {
            None
        };
        let act_line = owner::owner_act_line(ctx, op, act)?;
        let at = serde_json::to_value(act_line.ts)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .ok_or_else(|| CasterError::new(ErrorCode::Internal, "the act's time does not serialise"))?;
        let mut lines = vec![act_line.clone()];
        for (specialist, s) in &opened {
            let mut c = CharterOpened::default();
            c.id = s.id.clone();
            c.specialist = specialist.clone();
            c.act = at.clone();
            lines.push(LedgerLine::new(
                act_line.ts,
                act_line.src.clone(),
                Event::CharterOpened(c),
            ));
        }
        for line in &lines {
            let bytes = serde_json::to_string(line).map_or(usize::MAX, |s| s.len() + 1);
            if bytes > caster_io::ledger::MAX_LINE_BYTES {
                return Err(usage(format!(
                    "the {op} is {bytes} bytes as a ledger line, over the {}-byte limit: shorten the goal",
                    caster_io::ledger::MAX_LINE_BYTES
                )));
            }
        }
        let recorded = !ctx.plan_only();
        if recorded {
            for line in &lines {
                ledger.append_line_held(&lock, line)?;
            }
            caster_io::fsx::atomic_write(&plan_path, plan.as_bytes())?;
        }
        drop(lock);
        let mut out = Opened::default();
        if let Event::OwnerAct(a) = act_line.event {
            out.act = a;
        }
        out.recorded = recorded;
        if let Some(c) = plan_commit {
            out.subject = c.subject.clone();
            if recorded {
                out.sha = c.commit().map_err(|mut e| {
                    e.message = format!(
                        "{} opened and planned, but the plan commit failed: {}; commit {} once the gate passes",
                        slices.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join(", "),
                        e.message,
                        project.config.paths.plan
                    );
                    e
                })?;
            }
        }
        out.slices = slices;
        Ok(out)
    }
}

/// The charter path the `caster` lib wires (`caster_op::CharterPath`): one [`CharterOpening`] for the whole list,
/// each slice's `after` entries resolved to the IDs this opening gave them, so the IDs and depends come from the
/// real opening, never from a rehearsal of it.
#[derive(Debug, Clone, Copy, Default)]
pub struct StateCharter;

impl CharterPath for StateCharter {
    fn open(
        &self,
        ctx: &Ctx,
        op: &str,
        act: OwnerAct,
        slices: &[CharterSlice],
        commit: bool,
    ) -> Result<OpenedCharter, CasterError> {
        let mut opening = CharterOpening::begin(ctx, op, act)?;
        let mut ids: Vec<String> = Vec::new();
        for (n, s) in slices.iter().enumerate() {
            let mut depends = s.depends.clone();
            for &i in &s.after {
                let Some(id) = ids.get(i) else {
                    return Err(CasterError::new(
                        ErrorCode::Internal,
                        format!("charter slice {n} waits for entry {i}, which is not an earlier one"),
                    ));
                };
                depends.push(id.clone());
            }
            ids.push(opening.open(&s.specialist, &s.title, &s.goal, &depends)?);
        }
        let done = opening.finish(commit)?;
        let mut out = OpenedCharter::default();
        out.act = done.act;
        out.recorded = done.recorded;
        out.slices = done.slices;
        out.subject = done.subject;
        out.sha = done.sha;
        Ok(out)
    }
}

/// A goal as a plan entry keeps it: each line break as `\n` (a `\r\n`, a `\r` and the Unicode line and paragraph
/// separators too), no other control character but a tab and no invisible or bidi character
/// ([`caster_formats::invisible`]: the owner confirms what the brief writer will read), no trailing blanks on a
/// line, and no blank line first or last.
pub fn goal_text(goal: &str) -> String {
    let unified = goal.replace("\r\n", "\n").replace(['\r', '\u{2028}', '\u{2029}'], "\n");
    let lines: Vec<String> = unified
        .split('\n')
        .map(|l| {
            l.chars()
                .filter(|c| !caster_formats::invisible(*c) || *c == '\t')
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect();
    let first = lines.iter().position(|l| !l.trim().is_empty());
    let last = lines.iter().rposition(|l| !l.trim().is_empty());
    match (first, last) {
        (Some(a), Some(b)) => lines[a..=b].join("\n"),
        _ => String::new(),
    }
}

/// Notes the step number of `id` when it is a charter step `<TRACK>0-S<n>`: the highest per track is kept, and a
/// number too large to count takes the last one, so nothing past it is handed out.
fn note(grammar: &IdGrammar, taken: &mut BTreeMap<String, u64>, id: &str) {
    let id = id.trim();
    let Some(track) = grammar.charter_track_id(id) else {
        return;
    };
    let Some(step) = grammar.parse(id).and_then(|i| i.step) else {
        return;
    };
    let n = step
        .strip_prefix('S')
        .map_or(0, |d| d.parse::<u64>().unwrap_or(u64::MAX));
    let e = taken.entry(track).or_insert(0);
    *e = (*e).max(n);
}

/// `charter open <SPECIALIST> <GOAL>` (an owner act, specialists §9.3): records the act (`charter`, the specialist's
/// ID in `specialist`, the goal in `reason`) and opens the specialist's next charter slice with the goal as its
/// title and its plan entry's `goal`, which the slice's brief step quotes as data. The goal is kept on one line,
/// without control characters, in all three. The specialist is named by ID or display name, as `request` names one;
/// a retired (paused) one may have its charter opened, as the slice starts nothing while it is paused.
pub(crate) fn charter_open(
    ctx: &Ctx,
    specialist: &str,
    goal: &str,
    commit: bool,
) -> Result<CharterOpenOutput, CasterError> {
    ctx.caps.require(Capability::OwnerAct)?;
    caster_op::refuse_agent_writer(&ctx.env, "charter open")?;
    let p = ctx.project()?;
    let goal = goal.trim();
    let title: String = goal
        .split_whitespace()
        .map(|w| w.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        return Err(usage("caster charter open: the goal is required"));
    }
    if title.chars().count() > TITLE_MAX {
        return Err(usage(format!(
            "the goal is the charter slice's title: at most {TITLE_MAX} characters; the slice's brief holds the detail"
        )));
    }
    let (id, _) = crate::ops::find_specialist(p, specialist)?;
    let mut act = owner::act(ActKind::Charter, Some(&title));
    act.specialist = Some(id.to_string());
    let mut opening = CharterOpening::begin(ctx, OP, act)?;
    opening.open(id, &title, &title, &[])?;
    let done = opening.finish(commit)?;
    let mut out = CharterOpenOutput::default();
    out.act = done.act;
    out.recorded = done.recorded;
    out.slice = done.slices.into_iter().next().unwrap_or_default();
    out.plan_path = p.config.paths.plan.clone();
    out.subject = done.subject;
    out.sha = done.sha;
    Ok(out)
}
