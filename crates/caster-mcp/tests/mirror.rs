//! The tool listing's token budget (architecture §9), measured on a fake registry that mirrors every MCP tool of
//! architecture §8.2: the same names, families, effects and one-line descriptions, and the real contract
//! `Input` and `Output` types, so the schemas measured are the ones the real tools list. The bodies return
//! defaults; the listing never runs them.
//!
//! The budgets live in `evals/mcp_budget.toml`, which `xtask budgets` also checks against the built binary.

use caster_contracts::CasterError;
use caster_contracts::adopt::DoctorReport;
use caster_contracts::economy::{Budget, QuotaOutput};
use caster_contracts::exec::ExecutorRuns;
use caster_contracts::flow::{BriefLint, GateLast, LanePlan, MergePlan, ReviewPacket};
use caster_contracts::input::{
    AskAddInput, AskListInput, BriefLintInput, BudgetInput, DoctorInput, ExecutorRunsInput, GateLastInput,
    LanePlanInput, LaneShowInput, MeasureCostInput, MergePlanInput, NextInput, OwnerStateInput, QueueNoteInput,
    QuotaInput, RecoverInput, ReviewDecideInput, ReviewPacketInput, ReviewShowInput, SliceListInput, SliceShowInput,
    StatusInput,
};
use caster_contracts::measure::CostReport;
use caster_contracts::owner::{AskAdd, AskList, QueueNote};
use caster_contracts::report::LaneShow;
use caster_contracts::review::{ReviewDecideOutput, ReviewShow};
use caster_contracts::state::{
    NextOutput, OwnerState, RecoverOutput, SliceDetail, SliceList, StatusCard, StatusSnapshot,
};
use caster_mcp::{ServeOpts, estimate_tokens, tool_list};
use caster_op::{Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText, render_json};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

caster_op::declare_output!(Out);

impl<T: Serialize> RenderText for Out<T> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

/// The output of `status`, as caster-state declares it: the card or the full snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, caster_op::schemars::JsonSchema)]
#[schemars(crate = "caster_op::schemars")]
#[serde(untagged)]
#[allow(dead_code, clippy::large_enum_variant)]
enum StatusOutput {
    Card(StatusCard),
    Full(StatusSnapshot),
}

impl Default for StatusOutput {
    fn default() -> Self {
        StatusOutput::Card(StatusCard::default())
    }
}

macro_rules! mirror {
    ($ty:ident, $name:literal, [$($cli:literal),+], $effect:ident, $about:literal, $contract:literal,
     $tool:literal, $family:ident, $input:ty, $output:ty) => {
        struct $ty;
        impl Op for $ty {
            const NAME: &'static str = $name;
            const CLI: &'static [&'static str] = &[$($cli),+];
            const FAMILY: Family = Family::State;
            const EFFECT: Effect = Effect::$effect;
            const ABOUT: &'static str = $about;
            const DATA_CONTRACT: &'static str = $contract;
            const MCP: Option<McpMeta> =
                Some(McpMeta::new($tool, McpFamily::$family, McpMeta::ORCHESTRATOR_ROLES));
            type Input = $input;
            type Output = Out<$output>;
            fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
                Ok(Out::default())
            }
        }
    };
}

mirror!(
    Status,
    "status",
    ["status"],
    Read,
    "The project's state: the card (--card) or the full snapshot (--full)",
    "caster.status/1",
    "status",
    Core,
    StatusInput,
    StatusOutput
);
mirror!(
    Next,
    "next",
    ["next"],
    Read,
    "Ranked next actions with ready-to-run payloads",
    "caster.next/1",
    "next",
    Core,
    NextInput,
    NextOutput
);
mirror!(
    Slices,
    "slice.list",
    ["slice", "list"],
    Read,
    "List slices with their stage and flags",
    "caster.slice.list/1",
    "slices",
    Core,
    SliceListInput,
    SliceList
);
mirror!(
    Slice,
    "slice.show",
    ["slice", "show"],
    Read,
    "Show one slice: its row, evidence, review and brief",
    "caster.slice.show/1",
    "slice",
    Core,
    SliceShowInput,
    SliceDetail
);
mirror!(
    BriefLintOp,
    "brief.lint",
    ["brief", "lint"],
    Read,
    "Lint briefs (BR001 to BR009, PLACEHOLDER)",
    "caster.brief.lint/1",
    "brief_lint",
    Core,
    BriefLintInput,
    BriefLint
);
mirror!(
    LanePlanOp,
    "lane.plan",
    ["lane", "plan"],
    Read,
    "The exact Agent launch for a slice",
    "caster.lane.plan/1",
    "lane_plan",
    Core,
    LanePlanInput,
    LanePlan
);
mirror!(
    LaneReport,
    "lane.show",
    ["lane", "show"],
    Read,
    "Show a slice's recorded lane report",
    "caster.lane.show/1",
    "lane_report",
    Core,
    LaneShowInput,
    LaneShow
);
mirror!(
    GateLastOp,
    "gate.last",
    ["gate", "last"],
    Read,
    "The last gate record for a tree",
    "caster.gate.last/1",
    "gate_last",
    Core,
    GateLastInput,
    GateLast
);
mirror!(
    QueueNoteOp,
    "queue.note",
    ["queue", "note"],
    Ops,
    "Add a note to today's queue",
    "caster.queue.note/1",
    "queue_note",
    Core,
    QueueNoteInput,
    QueueNote
);
mirror!(
    ReviewPacketOp,
    "review.packet",
    ["review", "packet"],
    Ops,
    "Build a review packet (claims only) and record its hash",
    "caster.review.packet/1",
    "review_packet",
    Review,
    ReviewPacketInput,
    ReviewPacket
);
mirror!(
    ReviewDigest,
    "review.show",
    ["review", "show"],
    Read,
    "Show a review, or its digest",
    "caster.review.show/1",
    "review_digest",
    Review,
    ReviewShowInput,
    ReviewShow
);
mirror!(
    Decide,
    "review.decide",
    ["review", "decide"],
    Ops,
    "Decide a finding: fix, no-change or later",
    "caster.review.decide/1",
    "decide",
    Review,
    ReviewDecideInput,
    ReviewDecideOutput
);
mirror!(
    Questions,
    "ask.list",
    ["ask", "list"],
    Read,
    "List the owner's questions",
    "caster.ask.list/1",
    "questions",
    Owner,
    AskListInput,
    AskList
);
mirror!(
    AskAddOp,
    "ask.add",
    ["ask", "add"],
    Ops,
    "Add a question for the owner",
    "caster.ask.add/1",
    "ask_add",
    Owner,
    AskAddInput,
    AskAdd
);
mirror!(
    OwnerStateOp,
    "owner.state",
    ["owner", "state"],
    Read,
    "The hold, the sign-offs and the open questions",
    "caster.owner.state/1",
    "owner_state",
    Owner,
    OwnerStateInput,
    OwnerState
);
mirror!(
    BudgetOp,
    "budget",
    ["budget"],
    Read,
    "The budget verdict, the pace and the calibration",
    "caster.budget/1",
    "budget",
    Economy,
    BudgetInput,
    Budget
);
mirror!(
    QuotaOp,
    "quota",
    ["quota"],
    Read,
    "Quota windows per provider, with their history",
    "caster.quota/1",
    "quota",
    Economy,
    QuotaInput,
    QuotaOutput
);
mirror!(
    Cost,
    "measure.cost",
    ["measure", "cost"],
    Read,
    "Token cost of transcripts, agents or slices",
    "caster.measure.cost/1",
    "cost",
    Economy,
    MeasureCostInput,
    CostReport
);
mirror!(
    Recover,
    "recover",
    ["recover"],
    Read,
    "Recovery actions after a cut, a dead run or a stale lane",
    "caster.recover/1",
    "recover",
    Recovery,
    RecoverInput,
    RecoverOutput
);
mirror!(
    Doctor,
    "doctor",
    ["doctor"],
    Read,
    "Run the doctor checks, with evidence and fix commands",
    "caster.doctor/1",
    "doctor",
    Admin,
    DoctorInput,
    DoctorReport
);
mirror!(
    Runs,
    "executor.runs",
    ["executor", "runs"],
    Read,
    "List executor runs",
    "caster.executor.runs/1",
    "runs",
    Admin,
    ExecutorRunsInput,
    ExecutorRuns
);
mirror!(
    MergePlanOp,
    "merge.plan",
    ["merge", "plan"],
    Read,
    "Plan merges: order, conflicts and readiness",
    "caster.merge.plan/1",
    "merge_plan",
    Admin,
    MergePlanInput,
    MergePlan
);

/// Every MCP tool of architecture §9, in the registry's family order.
fn mirror_registry() -> Registry {
    let mut r = Registry::new();
    r.add::<Doctor>();
    r.add::<Status>();
    r.add::<Next>();
    r.add::<Slices>();
    r.add::<Slice>();
    r.add::<BudgetOp>();
    r.add::<QuotaOp>();
    r.add::<Recover>();
    r.add::<AskAddOp>();
    r.add::<Questions>();
    r.add::<OwnerStateOp>();
    r.add::<QueueNoteOp>();
    r.add::<BriefLintOp>();
    r.add::<LanePlanOp>();
    r.add::<LaneReport>();
    r.add::<GateLastOp>();
    r.add::<ReviewPacketOp>();
    r.add::<Decide>();
    r.add::<ReviewDigest>();
    r.add::<MergePlanOp>();
    r.add::<Cost>();
    r.add::<Runs>();
    r
}

/// `evals/mcp_budget.toml`: the whole listing's budget and each tool's (`[tool.<name>]`, or `[tools.<name>]`).
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct McpBudget {
    listing_max: Option<usize>,
    tool: BTreeMap<String, ToolBudget>,
    tools: BTreeMap<String, ToolBudget>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct ToolBudget {
    listing: Option<usize>,
    call: Option<usize>,
    args: Option<toml::Table>,
}

/// The listing budget of architecture §9 for the default families.
const LISTING_MAX: usize = 1_800;

fn budget() -> McpBudget {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../evals/mcp_budget.toml");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut b: McpBudget = toml::from_str(&text).expect("evals/mcp_budget.toml parses");
    let extra = std::mem::take(&mut b.tools);
    b.tool.extend(extra);
    b
}

fn tools(listing: &Value) -> Vec<&Value> {
    listing["tools"].as_array().expect("a tools array").iter().collect()
}

fn name(tool: &Value) -> &str {
    tool["name"].as_str().expect("a tool name")
}

#[test]
fn mcp_listing_fits_the_token_budget() {
    let reg = mirror_registry();
    let budget = budget();
    let max = budget.listing_max.unwrap_or(LISTING_MAX);
    assert!(
        max <= LISTING_MAX,
        "listing_max {max} is over the architecture's {LISTING_MAX}"
    );

    let listing = tool_list(&reg, &ServeOpts::default());
    let total = estimate_tokens(&listing);
    let mut report: Vec<String> = tools(&listing)
        .iter()
        .map(|t| format!("{} {}", name(t), estimate_tokens(t)))
        .collect();
    report.push(format!("total {total}"));
    let report = report.join(", ");
    assert!(
        total <= max,
        "the default listing is about {total} tokens; the budget is {max}: {report}"
    );

    for t in tools(&listing) {
        let n = name(t);
        let b = budget
            .tool
            .get(n)
            .unwrap_or_else(|| panic!("tool {n} has no budget in evals/mcp_budget.toml"));
        let listing_max = b.listing.unwrap_or_else(|| panic!("tool {n} has no listing budget"));
        let size = estimate_tokens(t);
        assert!(
            size <= listing_max,
            "tool {n}: about {size} tokens; the budget is {listing_max}: {report}"
        );
        assert!(b.call.is_some(), "tool {n} has no call budget");
        assert!(b.args.is_some(), "tool {n} has no representative call (args)");
    }
    for n in budget.tool.keys() {
        assert!(
            tools(&listing).iter().any(|t| name(t) == n),
            "{n} has a budget but is not served by default (xtask budgets measures the default families)"
        );
    }
}

#[test]
fn mcp_listing_serves_the_architecture_tools_by_family() {
    let reg = mirror_registry();
    let names = |opts: &ServeOpts| -> Vec<String> {
        tools(&tool_list(&reg, opts))
            .iter()
            .map(|t| name(t).to_string())
            .collect()
    };
    let mut default = names(&ServeOpts::default());
    default.sort();
    assert_eq!(
        default,
        [
            "ask_add",
            "brief_lint",
            "budget",
            "cost",
            "decide",
            "gate_last",
            "lane_plan",
            "lane_report",
            "next",
            "owner_state",
            "questions",
            "queue_note",
            "quota",
            "recover",
            "review_digest",
            "review_packet",
            "slice",
            "slices",
            "status"
        ]
    );
    let mut all = ServeOpts::default();
    all.families = McpFamily::ALL.to_vec();
    let all = names(&all);
    assert_eq!(all.len(), 22);
    for admin in ["doctor", "runs", "merge_plan"] {
        assert!(
            all.iter().any(|n| n == admin),
            "{admin} is served with --families admin"
        );
    }
}

#[test]
fn mcp_representative_calls_name_declared_arguments() {
    let reg = mirror_registry();
    let listing = tool_list(&reg, &ServeOpts::default());
    for (n, b) in &budget().tool {
        let Some(t) = tools(&listing).into_iter().find(|t| name(t) == n) else {
            continue;
        };
        let props = t["inputSchema"]["properties"].as_object().cloned().unwrap_or_default();
        for key in b.args.iter().flat_map(|a| a.keys()) {
            assert!(
                props.contains_key(key),
                "tool {n}: the budget's call names undeclared argument `{key}`"
            );
        }
    }
}

/// A value `prop` accepts: its first enum constant, or a sample of its type (`$ref`s resolved in `root`).
fn sample(root: &Value, prop: &Value) -> Value {
    if let Some(r) = prop["$ref"].as_str().and_then(|r| r.strip_prefix("#/$defs/")) {
        return sample(root, &root["$defs"][r]);
    }
    if let Some(first) = prop["enum"].as_array().and_then(|e| e.first()) {
        return first.clone();
    }
    if let Some(first) = prop["oneOf"].as_array().and_then(|e| e.first()) {
        return first.get("const").cloned().unwrap_or_else(|| sample(root, first));
    }
    match prop["type"].as_str() {
        Some("array") => serde_json::json!(["G1-S1"]),
        Some("integer" | "number") => serde_json::json!(1),
        Some("boolean") => serde_json::json!(true),
        _ => serde_json::json!("G1-S1"),
    }
}

#[test]
fn mcp_real_contract_outputs_match_their_output_schemas() {
    let mut ctx = caster_op::fakes::ctx(std::path::Path::new("."));
    let mut config = caster_contracts::config::ProjectConfig::default();
    config.project.id = "acme-api".into();
    ctx.project = Some(caster_op::ProjectHandle::new(
        config,
        caster_op::ConfigSource::MainRoot,
        PathBuf::from("/repo"),
        PathBuf::from("/repo"),
        PathBuf::from("/ops/acme-api"),
    ));
    let reg = mirror_registry();
    for profile in [caster_mcp::SchemaProfile::Compact, caster_mcp::SchemaProfile::Full] {
        let mut opts = ServeOpts::default();
        opts.families = McpFamily::ALL.to_vec();
        opts.schema = profile;
        let listing = tool_list(&reg, &opts);
        let mut input = String::new();
        for (i, t) in tools(&listing).iter().enumerate() {
            // Each required argument gets a sample of its type; the mirror ops return their canned output.
            let mut args = serde_json::Map::new();
            for r in t["inputSchema"]["required"].as_array().into_iter().flatten() {
                let r = r.as_str().unwrap();
                args.insert(
                    r.to_string(),
                    sample(&t["inputSchema"], &t["inputSchema"]["properties"][r]),
                );
            }
            let call = serde_json::json!({"jsonrpc": "2.0", "id": i, "method": "tools/call",
                "params": {"name": name(t), "arguments": args}});
            input.push_str(&format!("{call}\n"));
        }
        let mut out = Vec::new();
        caster_mcp::serve(&reg, ctx.clone(), opts, input.as_bytes(), &mut out).unwrap();
        let responses: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(responses.len(), tools(&listing).len());
        for (t, r) in tools(&listing).iter().zip(&responses) {
            let n = name(t);
            assert!(
                jsonschema::meta::is_valid(&t["inputSchema"]),
                "{n} {profile:?}: invalid inputSchema"
            );
            let data = &r["result"]["structuredContent"];
            assert!(data.is_object(), "{n} {profile:?}: {r}");
            let schema = &t["outputSchema"];
            assert!(
                jsonschema::meta::is_valid(schema),
                "{n} {profile:?}: invalid outputSchema"
            );
            let v = jsonschema::validator_for(schema).unwrap();
            let errors: Vec<String> = v.iter_errors(data).map(|e| e.to_string()).collect();
            assert!(errors.is_empty(), "{n} {profile:?}: {errors:?}");
        }
    }
}
