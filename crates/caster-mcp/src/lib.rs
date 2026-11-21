//! caster-mcp: the MCP stdio server generated from the registry (architecture §7.13, §9): newline-delimited
//! JSON-RPC 2.0, hand-written, with no SDK and no async runtime.
//!
//! - `initialize` answers protocol [`PROTOCOL_VERSION`], `capabilities: {tools: {}}`, `serverInfo` and
//!   `instructions` of [`INSTRUCTIONS_MAX_CHARS`] characters or fewer; `ping` answers `{}`.
//! - `tools/list` lists the ops whose MCP family is served (`--families`, admin opt-in), with `inputSchema` and
//!   `outputSchema` in the chosen [`SchemaProfile`], `annotations.readOnlyHint`, and a description of
//!   [`DESCRIPTION_MAX_CHARS`] characters or fewer. It pages with MCP cursors. Outside a known project it lists
//!   nothing, and `initialize` says so.
//! - `tools/call` runs the op through the registry wrappers and returns `structuredContent` (the op's data),
//!   the same JSON as a text block, and `isError` for op failures (the error as text, no `structuredContent`).
//!   A list tool (one whose input takes `cursor` and `limit`) called without `limit` gets
//!   [`DEFAULT_LIST_LIMIT`], halved while a read-only result is over the [`RESULT_CAP_TOKENS`] cap; the caller
//!   pages on with `next_cursor`.
//! - Unknown tools, undeclared, missing required and invalid arguments are JSON-RPC errors, code -32602, as are usage
//!   errors from the op. Logs go to stderr only.
//!
//! Nothing that commits, merges, pushes, starts a run or acts for the owner is ever served: the registry
//! refuses such an MCP op, and the server checks the effect again.

mod schema;

use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, Effect, Format, McpFamily, OpEntry, Registry, Rendered};
use serde_json::{Map, Value, json};
use std::io::{BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// The MCP protocol revision this server speaks.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// `serverInfo.name`.
pub const SERVER_NAME: &str = "caster";
/// `serverInfo.version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The longest `instructions` text `initialize` returns.
pub const INSTRUCTIONS_MAX_CHARS: usize = 600;
/// The longest tool description.
pub const DESCRIPTION_MAX_CHARS: usize = 200;
/// About how many tokens one tool result should stay under (architecture §9).
pub const RESULT_CAP_TOKENS: usize = 2_000;
/// The `limit` a list tool gets when the caller gives none.
pub const DEFAULT_LIST_LIMIT: u64 = 20;
/// Tools per `tools/list` page.
const TOOLS_PAGE: usize = 50;

/// JSON-RPC error codes.
pub mod rpc {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL_ERROR: i64 = -32603;
}

/// How much of each schema the tool listing carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SchemaProfile {
    /// Descriptions dropped from nested properties, no examples.
    #[default]
    Compact,
    Full,
}

impl SchemaProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            SchemaProfile::Compact => "compact",
            SchemaProfile::Full => "full",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "compact" => Some(SchemaProfile::Compact),
            "full" => Some(SchemaProfile::Full),
            _ => None,
        }
    }
}

/// `caster mcp serve --families F,… --schema compact|full`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServeOpts {
    pub families: Vec<McpFamily>,
    pub schema: SchemaProfile,
}

impl Default for ServeOpts {
    /// Every family except `admin`, compact schemas.
    fn default() -> Self {
        Self {
            families: McpFamily::DEFAULT.to_vec(),
            schema: SchemaProfile::default(),
        }
    }
}

/// Serves MCP over `r` and `w` until the input ends. Logs go to stderr only.
pub fn serve(
    reg: &Registry,
    mut ctx: Ctx,
    opts: ServeOpts,
    mut r: impl BufRead,
    mut w: impl Write,
) -> Result<(), CasterError> {
    ctx.opts.json = true;
    ctx.opts.format = Format::Json;
    ctx.mcp = true;
    let server = Server {
        reg,
        ctx,
        opts,
        page: TOOLS_PAGE,
    };
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = r
            .read_until(b'\n', &mut line)
            .map_err(|_| CasterError::new(ErrorCode::Io, "cannot read from the MCP client"))?;
        if n == 0 {
            return Ok(());
        }
        let Some(response) = server.handle(&line) else {
            continue;
        };
        let text = serde_json::to_string(&response)
            .map_err(|_| CasterError::new(ErrorCode::Internal, "a response does not serialise"))?;
        w.write_all(text.as_bytes())
            .and_then(|()| w.write_all(b"\n"))
            .and_then(|()| w.flush())
            .map_err(|_| CasterError::new(ErrorCode::Io, "cannot write to the MCP client"))?;
    }
}

/// The `tools/list` result for these options, for budgets and docs: every served tool, on one page, whether or
/// not a project is known.
pub fn tool_list(reg: &Registry, opts: &ServeOpts) -> Value {
    let tools: Vec<Value> = served(reg, opts).map(|e| tool(e, opts.schema)).collect();
    json!({ "tools": tools })
}

/// The estimated token size of a JSON value: its compact serialisation's bytes divided by 4, rounded up. The
/// budgets in `evals/mcp_budget.toml` are in these units.
pub fn estimate_tokens(v: &Value) -> usize {
    serde_json::to_string(v).map_or(0, |s| s.len().div_ceil(4))
}

/// The ops served under these options, in registration order: an MCP tool of a served family, with an effect
/// MCP allows (Read or Ops).
fn served<'r>(reg: &'r Registry, opts: &ServeOpts) -> impl Iterator<Item = &'r OpEntry> {
    let families = opts.families.clone();
    reg.iter()
        .filter(move |e| e.effect.mcp_allowed() && e.mcp.is_some_and(|m| families.contains(&m.family)))
}

/// One tool of the listing.
fn tool(e: &OpEntry, profile: SchemaProfile) -> Value {
    let name = e.mcp.map_or(e.name, |m| m.tool);
    let input = schema_value((e.input_schema)());
    let output = schema_value((e.output_schema)());
    let (mut input, output) = match profile {
        SchemaProfile::Full => (schema::full_input(&input), schema::full_output(&output)),
        _ => (schema::compact_input(&input), schema::compact_output(&output)),
    };
    schema::set_required(&mut input, &required_args(e));
    let mut t = Map::new();
    t.insert("name".into(), json!(name));
    t.insert("description".into(), json!(clip(e.about, DESCRIPTION_MAX_CHARS)));
    t.insert("inputSchema".into(), input);
    if let Some(o) = output {
        t.insert("outputSchema".into(), o);
    }
    t.insert(
        "annotations".into(),
        json!({ "readOnlyHint": e.effect == Effect::Read }),
    );
    Value::Object(t)
}

/// The arguments an op cannot run without: the ones its clap command requires (a positional `<ID>`, a
/// `--title` that is not optional). The CLI refuses their absence with USAGE, and the tool call with -32602.
fn required_args(e: &OpEntry) -> Vec<String> {
    (e.augment)(caster_op::clap::Command::new("tool"))
        .get_arguments()
        .filter(|a| a.is_required_set())
        .map(|a| a.get_id().as_str().to_string())
        .collect()
}

fn schema_value(s: caster_op::schemars::Schema) -> Value {
    s.to_value()
}

/// At most `max` characters.
fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => {
            let mut c = s[..i].to_string();
            c.pop();
            c.push('…');
            c
        }
        None => s.to_string(),
    }
}

/// A failed op as a tool result: the error (code, category, message, remediation) as a text block, with
/// `isError` set and no `structuredContent`, since the error does not match the tool's `outputSchema`.
fn error_result(e: &CasterError) -> Value {
    let body = json!({ "error": e });
    json!({
        "content": [{ "type": "text", "text": body.to_string() }],
        "isError": true,
    })
}

fn log(msg: &str) {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "caster mcp: {msg}");
}

/// A JSON-RPC error.
#[derive(Debug, Clone, PartialEq)]
struct RpcError {
    code: i64,
    message: String,
    data: Option<Value>,
}

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    fn response(self, id: Value) -> Value {
        let mut e = Map::new();
        e.insert("code".into(), json!(self.code));
        e.insert("message".into(), json!(self.message));
        if let Some(d) = self.data {
            e.insert("data".into(), d);
        }
        json!({ "jsonrpc": "2.0", "id": id, "error": Value::Object(e) })
    }
}

struct Server<'r> {
    reg: &'r Registry,
    ctx: Ctx,
    opts: ServeOpts,
    page: usize,
}

impl Server<'_> {
    /// A project is known: one was discovered, or one was found whose config did not load (its tools then answer
    /// with that error).
    fn known_project(&self) -> bool {
        self.ctx.project.is_some() || self.ctx.project_error.is_some()
    }

    /// The tools this session serves: none outside a known project.
    fn tools(&self) -> Vec<&OpEntry> {
        if !self.known_project() {
            return Vec::new();
        }
        served(self.reg, &self.opts).collect()
    }

    /// Answers one line: a response for a request, nothing for a notification or a blank line.
    fn handle(&self, line: &[u8]) -> Option<Value> {
        let Ok(text) = std::str::from_utf8(line) else {
            return Some(RpcError::new(rpc::PARSE_ERROR, "parse error: the line is not UTF-8").response(Value::Null));
        };
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let msg: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => return Some(RpcError::new(rpc::PARSE_ERROR, "parse error: invalid JSON").response(Value::Null)),
        };
        let obj = match msg {
            Value::Object(o) => o,
            Value::Array(_) => {
                return Some(
                    RpcError::new(rpc::INVALID_REQUEST, "invalid request: batches are not supported")
                        .response(Value::Null),
                );
            }
            _ => {
                return Some(
                    RpcError::new(rpc::INVALID_REQUEST, "invalid request: not a JSON-RPC object").response(Value::Null),
                );
            }
        };
        let id = obj.get("id").cloned();
        if !matches!(id, None | Some(Value::String(_)) | Some(Value::Number(_))) {
            return Some(
                RpcError::new(
                    rpc::INVALID_REQUEST,
                    "invalid request: the id must be a string or a number",
                )
                .response(Value::Null),
            );
        }
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            // A response to nothing this server sent, or a malformed request.
            if obj.contains_key("result") || obj.contains_key("error") {
                return None;
            }
            return Some(
                RpcError::new(rpc::INVALID_REQUEST, "invalid request: no method").response(id.unwrap_or(Value::Null)),
            );
        };
        // A notification gets no response, whatever its method.
        let id = id?;
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(RpcError::new(rpc::INVALID_REQUEST, "invalid request: jsonrpc must be \"2.0\"").response(id));
        }
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        if !matches!(params, Value::Null | Value::Object(_)) {
            return Some(RpcError::new(rpc::INVALID_PARAMS, "params must be an object").response(id));
        }
        let result = match method {
            "initialize" => Ok(self.initialize()),
            "ping" => Ok(json!({})),
            "tools/list" => self.list(&params),
            "tools/call" => self.call(&params),
            other => Err(RpcError::new(
                rpc::METHOD_NOT_FOUND,
                format!("method not found: {}", clip(other, 80)),
            )),
        };
        Some(match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err(e) => e.response(id),
        })
    }

    fn initialize(&self) -> Value {
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": SERVER_NAME, "version": VERSION },
            "instructions": self.instructions(),
        })
    }

    fn instructions(&self) -> String {
        if !self.known_project() {
            return clip(
                "No caster project here: this server was started outside a repository with a caster.toml, so it \
                 lists no tools. Start the session inside the project, or adopt one with `caster init`.",
                INSTRUCTIONS_MAX_CHARS,
            );
        }
        let families: Vec<&str> = self.opts.families.iter().map(|f| f.as_str()).collect();
        let mut s = String::new();
        if self.ctx.project.is_none()
            && let Some(e) = &self.ctx.project_error
        {
            s.push_str(&format!(
                "The project's caster.toml did not load ({}): the tools that need it answer with that error until \
                 `caster config validate` is clean. ",
                e.code
            ));
        }
        let project = self
            .ctx
            .project
            .as_ref()
            .map(|p| p.id.as_str())
            .filter(|id| !id.is_empty());
        match project {
            Some(id) => s.push_str(&format!("caster tools for project {id}: ")),
            None => s.push_str("caster tools: "),
        }
        s.push_str(&format!(
            "read the project state and record ops notes (families: {}). No tool commits, merges, pushes, \
             starts a run or acts for the owner; those are caster CLI commands. Results are JSON in \
             structuredContent; list tools take cursor and limit and return next_cursor.",
            families.join(", ")
        ));
        clip(&s, INSTRUCTIONS_MAX_CHARS)
    }

    fn list(&self, params: &Value) -> Result<Value, RpcError> {
        let tools = self.tools();
        let offset = match params.get("cursor") {
            None | Some(Value::Null) => 0,
            Some(Value::String(c)) => c
                .parse::<usize>()
                .ok()
                .filter(|o| *o > 0 && *o < tools.len())
                .ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "invalid cursor"))?,
            Some(_) => return Err(RpcError::new(rpc::INVALID_PARAMS, "invalid cursor")),
        };
        let end = (offset + self.page.max(1)).min(tools.len());
        let page: Vec<Value> = tools[offset..end].iter().map(|e| tool(e, self.opts.schema)).collect();
        let mut result = Map::new();
        result.insert("tools".into(), Value::Array(page));
        if end < tools.len() {
            result.insert("nextCursor".into(), json!(end.to_string()));
        }
        Ok(Value::Object(result))
    }

    fn call(&self, params: &Value) -> Result<Value, RpcError> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "tools/call needs a tool name"))?;
        let entry = self
            .tools()
            .into_iter()
            .find(|e| e.mcp.is_some_and(|m| m.tool == name))
            .ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, format!("unknown tool `{}`", clip(name, 80))))?;
        let mut args = match params.get("arguments") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Err(RpcError::new(rpc::INVALID_PARAMS, "arguments must be an object")),
        };
        let input_schema = schema_value((entry.input_schema)());
        if let Some(unknown) = schema::unknown_argument(&input_schema, &args) {
            let accepted = schema::argument_names(&input_schema).join(", ");
            return Err(RpcError::new(
                rpc::INVALID_PARAMS,
                format!(
                    "tool `{name}` takes no argument `{}`; it takes: {}",
                    clip(&unknown, 80),
                    if accepted.is_empty() { "none" } else { &accepted }
                ),
            ));
        }
        let declared = schema::argument_names(&input_schema);
        if let Some(missing) = required_args(entry)
            .into_iter()
            .find(|r| declared.contains(r) && args.get(r.as_str()).is_none_or(Value::is_null))
        {
            return Err(RpcError::new(
                rpc::INVALID_PARAMS,
                format!("tool `{name}` needs the argument `{missing}`"),
            ));
        }
        // A list tool called without `limit` gets a page that fits the result cap: the default limit, halved
        // while a read-only result stays over the cap.
        let auto_limit = schema::is_list_input(&input_schema) && args.get("limit").is_none_or(Value::is_null);
        let mut limit = DEFAULT_LIST_LIMIT;
        loop {
            if auto_limit {
                args.insert("limit".into(), json!(limit));
            }
            let r = self.run(entry, name, Value::Object(args.clone()));
            let over_cap = matches!(&r, Ok(rendered) if estimate_tokens(&rendered.json) > RESULT_CAP_TOKENS);
            if over_cap && auto_limit && entry.effect == Effect::Read && limit > 1 {
                limit = (limit / 2).max(1);
                continue;
            }
            return match r {
                Ok(rendered) => Ok(self.result(name, rendered)),
                Err(e) if e.code == ErrorCode::Usage => Err(RpcError {
                    code: rpc::INVALID_PARAMS,
                    message: e.message.clone(),
                    data: serde_json::to_value(&e).ok(),
                }),
                Err(e) => Ok(error_result(&e)),
            };
        }
    }

    /// Runs one op, catching a panic as `INTERNAL`.
    fn run(&self, entry: &OpEntry, name: &str, args: Value) -> Result<Rendered, CasterError> {
        catch_unwind(AssertUnwindSafe(|| (entry.run_json)(&self.ctx, args))).unwrap_or_else(|_| {
            Err(CasterError::new(
                ErrorCode::Internal,
                format!("tool `{name}` stopped on an internal error; the details are on stderr"),
            ))
        })
    }

    /// A successful call: the data as `structuredContent` (when it is an object, as MCP requires) and as text.
    fn result(&self, name: &str, rendered: Rendered) -> Value {
        let data = rendered.json;
        let tokens = estimate_tokens(&data);
        if tokens > RESULT_CAP_TOKENS {
            log(&format!(
                "tool `{name}` returned about {tokens} tokens, over the {RESULT_CAP_TOKENS}-token cap"
            ));
        }
        let mut result = Map::new();
        result.insert("content".into(), json!([{ "type": "text", "text": data.to_string() }]));
        if data.is_object() {
            result.insert("structuredContent".into(), data);
        }
        result.insert("isError".into(), json!(false));
        Value::Object(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::input::{SliceListInput, SliceShowInput};
    use caster_op::{Family, McpMeta, Op, RenderOpts, RenderText, Role};
    use std::path::Path;

    caster_op::declare_output!(Out);

    #[derive(Debug, Clone, Default, PartialEq, serde::Serialize, caster_op::schemars::JsonSchema)]
    #[schemars(crate = "caster_op::schemars")]
    struct Id {
        id: String,
    }

    impl RenderText for Out<Id> {
        fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
            out.push_str(&self.0.id);
        }
    }

    macro_rules! read_op {
        ($ty:ident, $name:literal, $tool:literal, $input:ty) => {
            struct $ty;
            impl Op for $ty {
                const NAME: &'static str = $name;
                const CLI: &'static [&'static str] = &[$name];
                const FAMILY: Family = Family::State;
                const EFFECT: Effect = Effect::Read;
                const ABOUT: &'static str = "A tool";
                const DATA_CONTRACT: &'static str = "caster.test/1";
                const MCP: Option<McpMeta> = Some(McpMeta::new($tool, McpFamily::Core, &[Role::Orchestrator]));
                type Input = $input;
                type Output = Out<Id>;
                fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
                    Ok(Id { id: $name.into() }.into())
                }
            }
        };
    }

    read_op!(A, "a", "ta", SliceShowInput);
    read_op!(B, "b", "tb", SliceListInput);
    read_op!(C, "c", "tc", SliceShowInput);

    fn server(reg: &Registry) -> Server<'_> {
        let mut ctx = caster_op::fakes::ctx(Path::new("."));
        ctx.project_error = Some(CasterError::new(ErrorCode::ConfigInvalid, "bad"));
        Server {
            reg,
            ctx,
            opts: ServeOpts::default(),
            page: 2,
        }
    }

    #[test]
    fn tools_list_pages_with_cursors() {
        let mut reg = Registry::new();
        reg.add::<A>();
        reg.add::<B>();
        reg.add::<C>();
        let s = server(&reg);
        let first = s.list(&Value::Null).unwrap();
        assert_eq!(first["tools"].as_array().unwrap().len(), 2);
        assert_eq!(first["nextCursor"], "2");
        let second = s.list(&json!({"cursor": "2"})).unwrap();
        assert_eq!(second["tools"][0]["name"], "tc");
        assert!(second.get("nextCursor").is_none());
        for bad in [
            json!({"cursor": "0"}),
            json!({"cursor": "3"}),
            json!({"cursor": "x"}),
            json!({"cursor": 2}),
        ] {
            assert_eq!(s.list(&bad).unwrap_err().code, rpc::INVALID_PARAMS, "{bad}");
        }
    }

    #[test]
    fn instructions_name_an_invalid_config() {
        let reg = Registry::new();
        let s = server(&reg);
        let text = s.instructions();
        assert!(text.contains("CONFIG_INVALID"), "{text}");
        assert!(text.chars().count() <= INSTRUCTIONS_MAX_CHARS);
    }

    #[test]
    fn clip_keeps_short_text_and_marks_a_cut() {
        assert_eq!(clip("abc", 3), "abc");
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("abcdef", 4).chars().count(), 4);
    }
}
