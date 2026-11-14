//! The ops of this crate (architecture §8.2): measure.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2). Every op reads Claude
//! Code data, so each requires the `read_claude_data` capability (absent in a sandbox or an executor clone).
//! Targets resolve as [`crate::targets`] describes.

use crate::cost::{agent_cost_with, cost_eq, model_family, weights_for};
use crate::subagents::{agent_type_of, meta_path, read_meta};
use crate::{ClaudeHome, context, forks, targets, timeline};
use caster_contracts::economy::{CostRow, TokenUsage};
use caster_contracts::input::{CostBy, MeasureContextInput, MeasureCostInput, MeasureForksInput, MeasureTimelineInput};
use caster_contracts::measure::{AgentCost, CostReport, ForkReport, InitContext, Timeline};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Capability, Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

/// How many waits `measure timeline` lists without `--top`.
pub const DEFAULT_TOP: usize = 10;

/// The Claude home of an invocation: the fact the `caster` lib resolved, else resolved here.
fn home(ctx: &Ctx) -> ClaudeHome {
    ctx.claude_home
        .clone()
        .map_or_else(|| ClaudeHome::locate(&ctx.user, &ctx.env), ClaudeHome::at)
}

/// The transcripts a target names, after the capability check.
fn resolve(ctx: &Ctx, target: &str) -> Result<Vec<PathBuf>, CasterError> {
    ctx.caps.require(Capability::ReadClaudeData)?;
    targets::resolve(target, &ctx.cwd, Some(&home(ctx)))
}

/// The role of a transcript: a subagent's from its agent type (`caster:lane` is `lane`) or its description,
/// `session` for a session's own transcript.
pub fn role_of(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let Some(id) = stem.strip_prefix("agent-") else {
        return "session".to_string();
    };
    let meta = read_meta(&meta_path(path));
    let a = crate::subagents::Agent {
        id: id.to_string(),
        agent_type: agent_type_of(&meta),
        description: meta["description"].as_str().unwrap_or("").to_string(),
        ..Default::default()
    };
    a.role().to_string()
}

/// The category of a transcript: a subagent's agent type, `untyped` for a subagent without one, `session` for a
/// session's own transcript.
fn category_of(path: &Path, cost: &AgentCost) -> String {
    match (&cost.agent_type, &cost.agent_id) {
        (Some(t), _) => t.clone(),
        (None, Some(_)) => "untyped".to_string(),
        (None, None) => {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            if stem.starts_with("agent-") {
                "untyped"
            } else {
                "session"
            }
            .to_string()
        }
    }
}

/// `caster measure cost` (reads): token cost of transcripts, agents or slices.
pub struct MeasureCostOp;

impl Op for MeasureCostOp {
    const NAME: &'static str = "measure.cost";
    const CLI: &'static [&'static str] = &["measure", "cost"];
    const FAMILY: Family = Family::Measure;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Token cost of transcripts, agents or slices";
    const DATA_CONTRACT: &'static str = "caster.measure.cost/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("cost", McpFamily::Economy, McpMeta::ORCHESTRATOR_ROLES));
    type Input = MeasureCostInput;
    type Output = Out<CostReport>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        if input.targets.is_empty() {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "measure cost needs at least one target",
            ));
        }
        let mut measured: Vec<(String, PathBuf, AgentCost)> = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        for target in &input.targets {
            for path in resolve(ctx, target)? {
                if !input.compare && !seen.insert(path.clone()) {
                    continue;
                }
                let cost = agent_cost_with(&path, &ctx.user.cost_weights)?;
                measured.push((target.clone(), path, cost));
            }
        }
        Ok(cost_report(&measured, input.by, input.compare, &ctx.user.cost_weights).into())
    }
}

/// The report of measured transcripts: rows per group (role or category) and model family, and per target
/// first when comparing.
fn cost_report(
    measured: &[(String, PathBuf, AgentCost)],
    by: CostBy,
    compare: bool,
    weights: &BTreeMap<String, caster_contracts::economy::CostWeights>,
) -> CostReport {
    let mut r = CostReport::default();
    r.by = match by {
        CostBy::Category => "category",
        _ => "role",
    }
    .to_string();
    // (key, family) -> (agents, usage, cost_eq)
    let mut rows: BTreeMap<(String, String), (BTreeSet<PathBuf>, TokenUsage, f64)> = BTreeMap::new();
    for (target, path, cost) in measured {
        let group = match by {
            CostBy::Category => category_of(path, cost),
            _ => role_of(path),
        };
        let key = if compare { format!("{target} {group}") } else { group };
        for m in &cost.by_model {
            let row = rows.entry((key.clone(), model_family(&m.model))).or_default();
            row.0.insert(path.clone());
            row.1.add(&m.usage);
            row.2 += cost_eq(&m.usage, &weights_for(&m.model, weights));
        }
        r.total.add(&cost.usage);
        r.cost_eq += cost.cost_eq;
    }
    r.agents = measured.iter().map(|(_, _, c)| c.clone()).collect();
    r.rows = rows
        .into_iter()
        .map(|((key, family), (agents, usage, eq))| {
            let mut row = CostRow::default();
            row.key = key;
            row.model = (!family.is_empty()).then_some(family);
            row.agents = u32::try_from(agents.len()).unwrap_or(u32::MAX);
            row.usage = usage;
            row.cost_eq = eq;
            row
        })
        .collect();
    r.rows
        .sort_by(|a, b| b.cost_eq.total_cmp(&a.cost_eq).then(a.key.cmp(&b.key)));
    r
}

/// `caster measure timeline` (reads): the longest waits of a transcript.
pub struct MeasureTimelineOp;

impl Op for MeasureTimelineOp {
    const NAME: &'static str = "measure.timeline";
    const CLI: &'static [&'static str] = &["measure", "timeline"];
    const FAMILY: Family = Family::Measure;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The longest waits of a transcript";
    const DATA_CONTRACT: &'static str = "caster.measure.timeline/1";
    type Input = MeasureTimelineInput;
    type Output = Out<Timeline>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let path = resolve(ctx, &input.target)?
            .into_iter()
            .next()
            .ok_or_else(|| CasterError::new(ErrorCode::NotFound, "no transcript matches the target"))?;
        let top = input.top.map_or(DEFAULT_TOP, |n| n as usize);
        let categories = ctx
            .project
            .as_ref()
            .map(|p| &p.config.measure.categories)
            .filter(|m| !m.is_empty());
        let categories: Vec<(String, String)> = categories.map_or_else(timeline::default_categories, |m| {
            m.iter().map(|(p, c)| (p.clone(), c.clone())).collect()
        });
        Ok(timeline::longest_waits(&path, top, &categories).into())
    }
}

/// `caster measure context` (reads): the context runs start with.
pub struct MeasureContextOp;

impl Op for MeasureContextOp {
    const NAME: &'static str = "measure.context";
    const CLI: &'static [&'static str] = &["measure", "context"];
    const FAMILY: Family = Family::Measure;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The context runs start with";
    const DATA_CONTRACT: &'static str = "caster.measure.context/1";
    type Input = MeasureContextInput;
    type Output = Out<InitContext>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        if input.runs.is_empty() {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "measure context needs at least one run",
            ));
        }
        let mut paths: Vec<PathBuf> = Vec::new();
        for run in &input.runs {
            for p in resolve(ctx, run)? {
                if !paths.contains(&p) {
                    paths.push(p);
                }
            }
        }
        Ok(context::init_context(&paths).into())
    }
}

/// `caster measure forks` (reads): the forks of a transcript.
pub struct MeasureForksOp;

impl Op for MeasureForksOp {
    const NAME: &'static str = "measure.forks";
    const CLI: &'static [&'static str] = &["measure", "forks"];
    const FAMILY: Family = Family::Measure;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The forks of a transcript";
    const DATA_CONTRACT: &'static str = "caster.measure.forks/1";
    type Input = MeasureForksInput;
    type Output = Out<ForkReport>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let target = input.transcript.to_string_lossy();
        let path = resolve(ctx, &target)?
            .into_iter()
            .next()
            .ok_or_else(|| CasterError::new(ErrorCode::NotFound, "no transcript matches the target"))?;
        Ok(forks::analyse(&path).into())
    }
}

/// A token count in a few characters: `950`, `12.3k`, `4.1M`.
fn short(n: f64) -> String {
    if n >= 1e6 {
        format!("{:.1}M", n / 1e6)
    } else if n >= 1e4 {
        format!("{:.0}k", n / 1e3)
    } else if n >= 1e3 {
        format!("{:.1}k", n / 1e3)
    } else {
        format!("{n:.0}")
    }
}

fn usage_text(u: &TokenUsage) -> String {
    format!(
        "in {}  cw {}  cr {}  out {}",
        short(u.input as f64),
        short(u.cache_write as f64),
        short(u.cache_read as f64),
        short(u.output as f64)
    )
}

impl RenderText for Out<CostReport> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let r = &self.0;
        let _ = writeln!(
            out,
            "cost by {} ({} transcript{}): eq {}",
            r.by,
            r.agents.len(),
            if r.agents.len() == 1 { "" } else { "s" },
            short(r.cost_eq)
        );
        if opts.quiet {
            return;
        }
        let width = r.rows.iter().map(|x| x.key.chars().count()).max().unwrap_or(0);
        for row in &r.rows {
            let _ = writeln!(
                out,
                "  {:<width$}  {:<8}  {:>3}  {}  eq {}",
                row.key,
                row.model.as_deref().unwrap_or("-"),
                row.agents,
                usage_text(&row.usage),
                short(row.cost_eq),
            );
        }
        let _ = writeln!(out, "total  {}", usage_text(&r.total));
    }
}

impl RenderText for Out<Timeline> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let t = &self.0;
        let _ = writeln!(
            out,
            "{}: {:.0} min, {} longest wait{}",
            t.path,
            t.total_minutes,
            t.waits.len(),
            if t.waits.len() == 1 { "" } else { "s" }
        );
        for w in &t.waits {
            let at = w
                .start
                .map_or_else(|| "--:--".to_string(), |s| s.format("%H:%M").to_string());
            let _ = writeln!(out, "  {:>6.1} min  {at}  {:<6}  {}", w.minutes, w.category, w.detail);
        }
    }
}

impl RenderText for Out<InitContext> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let opt = |v: Option<u64>| v.map_or_else(|| "-".to_string(), |n| short(n as f64));
        for r in &self.0.runs {
            let _ = writeln!(
                out,
                "{}: turn 1 {}, turn 10 {}, turn 20 {}; read docs {} code {}",
                r.path,
                short(r.turn1 as f64),
                opt(r.turn10),
                opt(r.turn20),
                short(r.docs_tokens as f64),
                short(r.code_tokens as f64)
            );
        }
    }
}

impl RenderText for Out<ForkReport> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let r = &self.0;
        let verdict = if r.forks == 0 { "no fork" } else { "forked" };
        let _ = writeln!(out, "{}: {} leaves, {verdict}", r.path, r.leaves.len());
        for l in &r.leaves {
            let at = l.last.map_or_else(|| "-".to_string(), |t| t.to_rfc3339());
            let _ = writeln!(out, "  {}  depth {}  last {at}", l.uuid, l.depth);
        }
    }
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<MeasureCostOp>();
    r.add::<MeasureTimelineOp>();
    r.add::<MeasureContextOp>();
    r.add::<MeasureForksOp>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_op::{Capabilities, fakes};
    use serde_json::json;

    /// A context over a fixture Claude home whose session `s-lane` holds the lane transcript and one subagent.
    fn setup() -> (tempfile::TempDir, Ctx) {
        let tmp = tempfile::tempdir().unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/transcripts");
        let proj = tmp.path().join("home").join("projects").join("p");
        let subs = proj.join("s-lane").join("subagents");
        std::fs::create_dir_all(&subs).unwrap();
        std::fs::copy(fixtures.join("lane.jsonl"), proj.join("s-lane.jsonl")).unwrap();
        std::fs::copy(fixtures.join("lane.jsonl"), subs.join("agent-r1.jsonl")).unwrap();
        std::fs::write(
            subs.join("agent-r1.meta.json"),
            r#"{"description":"Review A1","agentType":"caster:reviewer"}"#,
        )
        .unwrap();
        std::fs::copy(fixtures.join("forked.jsonl"), tmp.path().join("forked.jsonl")).unwrap();
        let mut ctx = fakes::ctx(tmp.path());
        ctx.claude_home = Some(tmp.path().join("home"));
        ctx.caps = Capabilities::all();
        (tmp, ctx)
    }

    fn run<O: Op>(ctx: &Ctx, input: serde_json::Value) -> Result<O::Output, CasterError> {
        O::run(ctx, serde_json::from_value(input).unwrap())
    }

    #[test]
    fn claude_measure_cost_by_role_and_category() {
        let (_tmp, ctx) = setup();
        let r = run::<MeasureCostOp>(&ctx, json!({"targets": ["s-lane", "A1"]})).unwrap();
        assert_eq!(
            r.agents.len(),
            2,
            "the slice names the subagent the session already listed"
        );
        assert_eq!(r.by, "role");
        let keys: Vec<(&str, Option<&str>, u32)> = r
            .rows
            .iter()
            .map(|x| (x.key.as_str(), x.model.as_deref(), x.agents))
            .collect();
        assert_eq!(
            keys,
            [
                ("review", Some("opus"), 1),
                ("session", Some("opus"), 1),
                ("review", Some("sonnet"), 1),
                ("session", Some("sonnet"), 1)
            ]
        );
        assert_eq!(r.total, TokenUsage::new(60, 2400, 40_000, 900));
        let by_cat = run::<MeasureCostOp>(&ctx, json!({"targets": ["s-lane"], "by": "category"})).unwrap();
        let cats: BTreeSet<&str> = by_cat.rows.iter().map(|x| x.key.as_str()).collect();
        assert_eq!(cats, BTreeSet::from(["caster:reviewer", "session"]));
        let cmp = run::<MeasureCostOp>(&ctx, json!({"targets": ["s-lane", "A1"], "compare": true})).unwrap();
        assert_eq!(cmp.agents.len(), 3, "compared targets keep their shared transcript");
        assert!(cmp.rows.iter().any(|x| x.key == "A1 review"));

        let mut text = String::new();
        r.render_text(&mut text, &RenderOpts::default());
        assert!(text.starts_with("cost by role (2 transcripts): eq "), "{text}");
    }

    #[test]
    fn claude_measure_ops_need_the_capability_and_a_target() {
        let (_tmp, mut ctx) = setup();
        let err = run::<MeasureCostOp>(&ctx, json!({"targets": ["nope"]})).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        assert_eq!(err.code.exit_code(), 4);
        ctx.caps = Capabilities::default();
        let err = run::<MeasureForksOp>(&ctx, json!({"transcript": "forked.jsonl"})).unwrap_err();
        assert_eq!(err.code, ErrorCode::CapabilityDenied);
    }

    #[test]
    fn claude_measure_timeline_context_and_forks() {
        let (_tmp, ctx) = setup();
        let t = run::<MeasureTimelineOp>(&ctx, json!({"target": "s-lane", "top": 2})).unwrap();
        assert_eq!(t.waits.len(), 2);
        assert_eq!(t.waits[1].category, "build");
        let c = run::<MeasureContextOp>(&ctx, json!({"runs": ["s-lane", "r1"]})).unwrap();
        assert_eq!(c.runs.len(), 2, "the subagent is not measured twice");
        assert!(c.runs.iter().all(|r| r.turn1 == 5_610));
        let f = run::<MeasureForksOp>(&ctx, json!({"transcript": "forked.jsonl"})).unwrap();
        assert_eq!(f.forks, 1);

        for text in [
            {
                let mut s = String::new();
                t.render_text(&mut s, &RenderOpts::default());
                s
            },
            {
                let mut s = String::new();
                c.render_text(&mut s, &RenderOpts::default());
                s
            },
            {
                let mut s = String::new();
                f.render_text(&mut s, &RenderOpts::default());
                s
            },
        ] {
            assert!(!text.trim().is_empty());
            assert!(!text.trim_start().starts_with('{'), "text, not JSON: {text}");
        }
    }

    #[test]
    fn claude_measure_short_numbers() {
        assert_eq!(short(950.0), "950");
        assert_eq!(short(1234.0), "1.2k");
        assert_eq!(short(12_345.0), "12k");
        assert_eq!(short(4_100_000.0), "4.1M");
    }
}
