//! The MCP server over a fake registry (architecture §9, §17): a conversation golden, `structuredContent`
//! validated against `outputSchema` in both schema profiles, the families, the empty listing outside a known
//! project, list results paged under the result cap, and the JSON-RPC error paths.

use caster_contracts::config::ProjectConfig;
use caster_contracts::input::{
    HoldInput, NextInput, QueueNoteInput, QuotaInput, SliceListInput, SliceShowInput, StatusInput,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_mcp::{
    DEFAULT_LIST_LIMIT, DESCRIPTION_MAX_CHARS, INSTRUCTIONS_MAX_CHARS, PROTOCOL_VERSION, RESULT_CAP_TOKENS,
    SchemaProfile, ServeOpts, estimate_tokens, serve, tool_list,
};
use caster_op::{
    ConfigSource, Ctx, Effect, Family, McpFamily, McpMeta, Op, ProjectHandle, Registry, RenderOpts, RenderText, fakes,
    render_json,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

caster_op::declare_output!(Out);

impl<T: Serialize> RenderText for Out<T> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

macro_rules! output {
    ($name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Debug, Clone, Default, PartialEq, Serialize, caster_op::schemars::JsonSchema)]
        #[schemars(crate = "caster_op::schemars")]
        struct $name { $($field: $ty),* }
    };
}

output!(Card { project: String, card: bool, ready: u32, warnings: Vec<String> });
output!(Row {
    id: String,
    stage: String,
    note: String
});
output!(Rows { rows: Vec<Row>, next_cursor: Option<String> });
output!(Detail { id: String, stage: String, brief_path: Option<String>, pct: f64 });
output!(Note {
    date: String,
    line: String
});

/// The slices the fake `slices` tool pages through; each row is about 110 tokens.
const SLICES: usize = 60;

macro_rules! op {
    ($ty:ident, $name:literal, [$($cli:literal),+], $effect:ident, $mcp:expr, $input:ty, $output:ty,
     |$ctx:ident, $inp:ident| $body:expr) => {
        struct $ty;
        impl Op for $ty {
            const NAME: &'static str = $name;
            const CLI: &'static [&'static str] = &[$($cli),+];
            const FAMILY: Family = Family::State;
            const EFFECT: Effect = Effect::$effect;
            const ABOUT: &'static str = concat!("The ", $name, " tool");
            const DATA_CONTRACT: &'static str = concat!("caster.", $name, "/1");
            const MCP: Option<McpMeta> = $mcp;
            type Input = $input;
            type Output = Out<$output>;
            fn run($ctx: &Ctx, $inp: Self::Input) -> Result<Self::Output, CasterError> {
                $body.map(Out)
            }
        }
    };
}

const fn tool(name: &'static str, family: McpFamily) -> Option<McpMeta> {
    Some(McpMeta::new(name, family, McpMeta::ORCHESTRATOR_ROLES))
}

op!(
    StatusOp,
    "status",
    ["status"],
    Read,
    tool("status", McpFamily::Core),
    StatusInput,
    Card,
    |ctx, input| {
        Ok::<_, CasterError>(Card {
            project: ctx.project()?.id.clone(),
            card: input.card,
            ready: 3,
            warnings: vec!["W_STALE_WORKTREE: 2 merged worktrees".into()],
        })
    }
);

op!(
    NextOp,
    "next",
    ["next"],
    Read,
    tool("next", McpFamily::Core),
    NextInput,
    Card,
    |ctx, _input| {
        Ok::<_, CasterError>(Card {
            project: ctx.project()?.id.clone(),
            card: false,
            ready: 1,
            warnings: Vec::new(),
        })
    }
);

op!(
    SlicesOp,
    "slice.list",
    ["slice", "list"],
    Read,
    tool("slices", McpFamily::Core),
    SliceListInput,
    Rows,
    |_ctx, input| {
        let start: usize = match &input.cursor {
            Some(c) => c
                .parse()
                .map_err(|_| CasterError::new(ErrorCode::Usage, "invalid cursor"))?,
            None => 0,
        };
        let limit = input.limit.map_or(SLICES, |l| l as usize).max(1);
        let end = (start + limit).min(SLICES);
        let rows = (start..end)
            .map(|i| Row {
                id: format!("G1-S{}", i + 1),
                stage: "merged".into(),
                note: "n".repeat(400),
            })
            .collect();
        Ok::<_, CasterError>(Rows {
            rows,
            next_cursor: (end < SLICES).then(|| end.to_string()),
        })
    }
);

op!(
    SliceOp,
    "slice.show",
    ["slice", "show"],
    Read,
    tool("slice", McpFamily::Core),
    SliceShowInput,
    Detail,
    |_ctx, input| match input.id.as_str() {
        "" => Err(CasterError::new(ErrorCode::Usage, "slice: an ID is required")),
        "G1-S1" => Ok(Detail {
            id: input.id.clone(),
            stage: "built".into(),
            brief_path: None,
            pct: 37.5
        }),
        other => Err(CasterError::new(ErrorCode::NotFound, format!("no slice {other}")).with_run("caster slice list")),
    }
);

op!(
    QueueNoteOp,
    "queue.note",
    ["queue", "note"],
    Ops,
    tool("queue_note", McpFamily::Core),
    QueueNoteInput,
    Note,
    |ctx, input| Ok::<_, CasterError>(Note {
        date: ctx.now().format("%Y-%m-%d").to_string(),
        line: input.text.clone()
    })
);

op!(
    QuotaOp,
    "quota",
    ["quota"],
    Read,
    tool("quota", McpFamily::Economy),
    QuotaInput,
    Note,
    |_ctx, input| {
        if input.provider.as_deref() == Some("broken") {
            panic!("the quota reader broke");
        }
        Err::<Note, _>(CasterError::new(
            ErrorCode::ProviderUnavailable,
            "request failed: timeout",
        ))
    }
);

op!(
    MergePlanOp,
    "merge.plan",
    ["merge", "plan"],
    Read,
    tool("merge_plan", McpFamily::Admin),
    SliceListInput,
    Rows,
    |_ctx, _input| Ok::<_, CasterError>(Rows::default())
);

op!(
    HoldOp,
    "hold",
    ["hold"],
    Owner,
    None,
    HoldInput,
    Note,
    |_ctx, _input| Ok::<_, CasterError>(Note::default())
);

fn registry() -> Registry {
    let mut r = Registry::new();
    r.add::<StatusOp>();
    r.add::<NextOp>();
    r.add::<SlicesOp>();
    r.add::<SliceOp>();
    r.add::<QueueNoteOp>();
    r.add::<QuotaOp>();
    r.add::<MergePlanOp>();
    r.add::<HoldOp>();
    r
}

fn project_ctx() -> Ctx {
    let mut ctx = fakes::ctx(Path::new("."));
    let mut config = ProjectConfig::default();
    config.project.id = "acme-api".into();
    ctx.project = Some(ProjectHandle::new(
        config,
        ConfigSource::MainRoot,
        PathBuf::from("/repo"),
        PathBuf::from("/repo"),
        PathBuf::from("/ops/acme-api"),
    ));
    ctx
}

fn all_families() -> ServeOpts {
    let mut o = ServeOpts::default();
    o.families = McpFamily::ALL.to_vec();
    o
}

fn request(id: u64, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

fn call(id: u64, name: &str, args: Value) -> String {
    request(id, "tools/call", json!({"name": name, "arguments": args}))
}

/// Feeds the lines to a server and returns its responses, one per output line.
fn converse(ctx: Ctx, opts: ServeOpts, lines: &[String]) -> Vec<Value> {
    let input = lines.join("\n") + "\n";
    let mut out = Vec::new();
    serve(&registry(), ctx, opts, input.as_bytes(), &mut out).expect("the server ends at the end of input");
    let text = String::from_utf8(out).expect("UTF-8 output");
    assert!(text.ends_with('\n') || text.is_empty(), "every response ends its line");
    text.lines()
        .map(|l| serde_json::from_str(l).expect("each line is one JSON response"))
        .collect()
}

fn one(ctx: Ctx, opts: ServeOpts, line: String) -> Value {
    let mut r = converse(ctx, opts, &[line]);
    assert_eq!(r.len(), 1, "{r:?}");
    r.remove(0)
}

fn listed(ctx: Ctx, opts: ServeOpts) -> Vec<Value> {
    one(ctx, opts, request(1, "tools/list", json!({})))["result"]["tools"]
        .as_array()
        .expect("a tools array")
        .clone()
}

fn names(tools: &[Value]) -> Vec<&str> {
    tools.iter().map(|t| t["name"].as_str().unwrap()).collect()
}

#[test]
fn mcp_conversation_golden() {
    let lines = vec![
        request(
            1,
            "initialize",
            json!({"protocolVersion": PROTOCOL_VERSION, "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}),
        ),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        request(2, "tools/list", json!({})),
        call(3, "status", json!({"card": true})),
        call(4, "slice", json!({"id": "G9-S9"})),
        call(5, "slice", json!({"id": 3})),
        call(6, "slice", json!({"idd": "G1-S1"})),
        call(7, "merge", json!({})),
        call(8, "merge_plan", json!({})),
        call(9, "queue_note", json!({"text": "remember the gate"})),
        json!({"jsonrpc": "2.0", "id": "p", "method": "ping"}).to_string(),
        request(10, "resources/list", json!({})),
        "this is not json".to_string(),
        String::new(),
        json!({"jsonrpc": "2.0", "id": 11, "method": "tools/call"}).to_string(),
    ];
    let responses = converse(project_ctx(), ServeOpts::default(), &lines);
    insta::assert_json_snapshot!("mcp_conversation", responses, {
        "[].result.serverInfo.version" => "[version]",
    });
}

#[test]
fn mcp_initialize_says_what_is_served() {
    let init = |ctx| one(ctx, ServeOpts::default(), request(1, "initialize", json!({})));
    let r = init(project_ctx());
    assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSION);
    assert_eq!(r["result"]["capabilities"], json!({"tools": {}}));
    assert_eq!(r["result"]["serverInfo"]["name"], "caster");
    let text = r["result"]["instructions"].as_str().unwrap();
    assert!(
        text.contains("acme-api") && text.chars().count() <= INSTRUCTIONS_MAX_CHARS,
        "{text}"
    );

    let r = init(fakes::ctx(Path::new(".")));
    let text = r["result"]["instructions"].as_str().unwrap();
    assert!(text.starts_with("No caster project here") && text.chars().count() <= INSTRUCTIONS_MAX_CHARS);
}

#[test]
fn mcp_lists_nothing_outside_a_known_project() {
    let outside = fakes::ctx(Path::new("."));
    assert!(listed(outside.clone(), all_families()).is_empty());
    let r = one(outside, ServeOpts::default(), call(1, "status", json!({})));
    assert_eq!(r["error"]["code"], -32602);

    // A project whose config does not load is known: its tools answer with the load error.
    let mut invalid = fakes::ctx(Path::new("."));
    invalid.project_error = Some(CasterError::new(ErrorCode::ConfigInvalid, "caster.toml: bad key"));
    assert_eq!(
        names(&listed(invalid.clone(), ServeOpts::default())),
        ["status", "next", "slices", "slice", "queue_note", "quota"]
    );
    let r = one(invalid, ServeOpts::default(), call(1, "status", json!({})));
    assert_eq!(r["result"]["isError"], true);
    assert!(
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("CONFIG_INVALID")
    );

    // `tool_list` (for budgets and docs) lists what a project would serve.
    assert_eq!(
        tool_list(&registry(), &ServeOpts::default())["tools"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
}

#[test]
fn mcp_families_choose_the_tools() {
    let default = listed(project_ctx(), ServeOpts::default());
    assert_eq!(
        names(&default),
        ["status", "next", "slices", "slice", "queue_note", "quota"]
    );
    let all = listed(project_ctx(), all_families());
    assert_eq!(
        names(&all),
        ["status", "next", "slices", "slice", "queue_note", "quota", "merge_plan"]
    );
    let mut economy = ServeOpts::default();
    economy.families = vec![McpFamily::Economy];
    assert_eq!(names(&listed(project_ctx(), economy.clone())), ["quota"]);
    // A tool outside the served families is unknown, as is an op with no MCP tool.
    for (opts, tool) in [
        (economy, "status"),
        (ServeOpts::default(), "merge_plan"),
        (all_families(), "hold"),
    ] {
        let r = one(project_ctx(), opts, call(1, tool, json!({})));
        assert_eq!(r["error"]["code"], -32602, "{tool}: {r}");
    }
}

#[test]
fn next_and_status_are_mcp_tools_of_an_interactive_session() {
    let registry = registry();
    for (id, name) in [(1, "next"), (2, "status")] {
        let entry = registry
            .iter()
            .find(|entry| entry.mcp.is_some_and(|mcp| mcp.tool == name))
            .unwrap();
        assert!(entry.mcp.unwrap().allows(caster_op::Role::Interactive), "{name}");
        let response = one(project_ctx(), ServeOpts::default(), call(id, name, json!({})));
        assert_eq!(response["result"]["isError"], false, "{name}: {response}");
        assert_eq!(response["result"]["structuredContent"]["project"], "acme-api");
    }
}

#[test]
fn mcp_listing_entries_are_short_and_annotated() {
    for t in listed(project_ctx(), all_families()) {
        let d = t["description"].as_str().unwrap();
        assert!(d.chars().count() <= DESCRIPTION_MAX_CHARS, "{d}");
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        let read_only = t["name"] != "queue_note";
        assert_eq!(t["annotations"]["readOnlyHint"], read_only, "{t}");
    }
}

#[test]
fn mcp_structured_content_matches_the_output_schema() {
    let calls: &[(&str, Value)] = &[
        ("status", json!({"card": true})),
        ("slices", json!({"limit": 3})),
        ("slices", json!({"stage": "merged", "cursor": "57"})),
        ("slice", json!({"id": "G1-S1", "include": ["evidence", "review"]})),
        ("queue_note", json!({"text": "x"})),
        ("merge_plan", json!({})),
    ];
    for profile in [SchemaProfile::Compact, SchemaProfile::Full] {
        let mut opts = all_families();
        opts.schema = profile;
        let tools = listed(project_ctx(), opts.clone());
        for (name, args) in calls {
            let t = tools.iter().find(|t| t["name"] == *name).expect("listed");
            assert!(
                jsonschema::meta::is_valid(&t["inputSchema"]),
                "{name}: invalid inputSchema"
            );
            let input = jsonschema::validator_for(&t["inputSchema"]).expect("input schema compiles");
            assert!(
                input.is_valid(args),
                "{name} {:?}: {args} does not match its inputSchema",
                profile
            );

            let r = one(project_ctx(), opts.clone(), call(1, name, args.clone()));
            let result = &r["result"];
            assert_eq!(result["isError"], false, "{name}: {r}");
            let data = &result["structuredContent"];
            assert!(data.is_object(), "{name}: {r}");
            let text = result["content"][0]["text"].as_str().unwrap();
            assert_eq!(
                &serde_json::from_str::<Value>(text).unwrap(),
                data,
                "{name}: the text block is the data"
            );

            let schema = &t["outputSchema"];
            assert!(jsonschema::meta::is_valid(schema), "{name}: invalid outputSchema");
            let output = jsonschema::validator_for(schema).expect("output schema compiles");
            let errors: Vec<String> = output.iter_errors(data).map(|e| e.to_string()).collect();
            assert!(errors.is_empty(), "{name} {profile:?}: {errors:?}");
        }
    }
}

#[test]
fn mcp_full_profile_keeps_what_compact_drops() {
    let mut full = ServeOpts::default();
    full.schema = SchemaProfile::Full;
    let compact = tool_list(&registry(), &ServeOpts::default());
    let full = tool_list(&registry(), &full);
    assert!(estimate_tokens(&compact) < estimate_tokens(&full));
    let slices = |l: &Value| {
        l["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "slices")
            .cloned()
            .unwrap()
    };
    let (c, f) = (slices(&compact), slices(&full));
    assert!(f["inputSchema"]["properties"]["cursor"]["description"].is_string());
    assert!(c["inputSchema"]["properties"]["cursor"].get("description").is_none());
    assert_eq!(c["inputSchema"]["properties"]["cursor"], json!({"type": "string"}));
    assert_eq!(
        f["outputSchema"]["properties"]["next_cursor"]["type"],
        json!(["string", "null"])
    );
    assert_eq!(
        c["outputSchema"],
        json!({"type": "object", "required": ["rows", "next_cursor"]})
    );
}

#[test]
fn mcp_list_tools_page_under_the_result_cap() {
    // Without a limit, the default page (20 rows, about 2,100 tokens) is over the cap, so it is halved.
    let r = one(project_ctx(), ServeOpts::default(), call(1, "slices", json!({})));
    let data = &r["result"]["structuredContent"];
    assert_eq!(data["rows"].as_array().unwrap().len(), DEFAULT_LIST_LIMIT as usize / 2);
    assert_eq!(data["next_cursor"], "10");
    assert!(estimate_tokens(data) <= RESULT_CAP_TOKENS);

    // The next page continues from the cursor.
    let r = one(
        project_ctx(),
        ServeOpts::default(),
        call(1, "slices", json!({"cursor": "10"})),
    );
    assert_eq!(r["result"]["structuredContent"]["rows"][0]["id"], "G1-S11");

    // An explicit limit is the caller's choice.
    let r = one(
        project_ctx(),
        ServeOpts::default(),
        call(1, "slices", json!({"limit": 25})),
    );
    assert_eq!(r["result"]["structuredContent"]["rows"].as_array().unwrap().len(), 25);
    let r = one(
        project_ctx(),
        ServeOpts::default(),
        call(1, "slices", json!({"limit": null})),
    );
    assert_eq!(r["result"]["structuredContent"]["rows"].as_array().unwrap().len(), 10);
}

#[test]
fn mcp_op_failures_are_results_and_bad_input_is_invalid_params() {
    let ctx = project_ctx;
    let opts = ServeOpts::default;

    let r = one(ctx(), opts(), call(1, "slice", json!({"id": "G9-S9"})));
    assert_eq!(r["result"]["isError"], true);
    assert!(r["result"].get("structuredContent").is_none());
    let body: Value = serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "NOT_FOUND");
    assert_eq!(body["error"]["remediation"]["command"], "caster slice list");

    let r = one(ctx(), opts(), call(2, "quota", json!({})));
    assert_eq!(r["result"]["isError"], true);
    assert!(
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"retryable\":true")
    );

    // A panic is an internal error result; the server keeps serving.
    let lines = [
        call(3, "quota", json!({"provider": "broken"})),
        request(4, "ping", json!({})),
    ];
    let r = converse(ctx(), opts(), &lines);
    assert_eq!(r[0]["result"]["isError"], true);
    assert!(
        r[0]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("INTERNAL")
    );
    assert_eq!(r[1]["result"], json!({}));

    // Usage errors from the input or the op are -32602, with the caster error as data.
    for (args, needle) in [
        (json!({"id": 3}), "invalid input"),
        (json!({}), "needs the argument `id`"),
        (
            json!({"idd": "G1-S1"}),
            "takes no argument `idd`; it takes: id, include",
        ),
    ] {
        let r = one(ctx(), opts(), call(5, "slice", args.clone()));
        assert_eq!(r["error"]["code"], -32602, "{args}: {r}");
        assert!(r["error"]["message"].as_str().unwrap().contains(needle), "{args}: {r}");
    }
    for params in [json!({"arguments": {}}), json!({"name": "slice", "arguments": [1]})] {
        let r = one(ctx(), opts(), request(6, "tools/call", params));
        assert_eq!(r["error"]["code"], -32602, "{r}");
    }
}

#[test]
fn mcp_protocol_errors_and_notifications() {
    let lines = [
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}".to_string(),
        "[1, 2]".to_string(),
        "{\"jsonrpc\":\"1.0\",\"id\":1,\"method\":\"ping\"}".to_string(),
        "{\"jsonrpc\":\"2.0\",\"id\":{\"a\":1},\"method\":\"ping\"}".to_string(),
        "{\"jsonrpc\":\"2.0\",\"id\":2}".to_string(),
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{}}".to_string(),
        "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/list\",\"params\":[1]}".to_string(),
        "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/list\",\"params\":{\"cursor\":\"x\"}}".to_string(),
    ];
    let r = converse(project_ctx(), ServeOpts::default(), &lines);
    let codes: Vec<&Value> = r.iter().map(|v| &v["error"]["code"]).collect();
    assert_eq!(
        codes,
        [
            &json!(-32600),
            &json!(-32600),
            &json!(-32600),
            &json!(-32600),
            &json!(-32602),
            &json!(-32602)
        ]
    );
    assert_eq!(r[0]["id"], Value::Null);
    assert_eq!(r[1]["id"], 1);

    let mut out = Vec::new();
    serve(
        &registry(),
        project_ctx(),
        ServeOpts::default(),
        &b"\xff\xfe\n"[..],
        &mut out,
    )
    .unwrap();
    let v: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["error"]["code"], -32700);
}

#[test]
fn mcp_input_schemas_require_what_the_op_refuses_without() {
    let list = tool_list(&registry(), &ServeOpts::default());
    let required = |name: &str| -> Vec<String> {
        let t = list["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("no tool {name}"));
        t["inputSchema"]["required"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect())
            .unwrap_or_default()
    };
    assert_eq!(required("slice"), vec!["id"]);
    assert_eq!(required("queue_note"), vec!["text"]);
    assert!(required("status").is_empty());
    // A call without a required argument is refused, as the schema says.
    let r = one(project_ctx(), ServeOpts::default(), call(1, "queue_note", json!({})));
    assert_eq!(r["error"]["code"], -32602, "{r}");
}
