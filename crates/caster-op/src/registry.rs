//! The op registry and its wrappers (architecture §7.2).

use crate::ctx::Ctx;
use crate::output::{Rendered, render};
use crate::plan::plan_ctx;
use crate::{Effect, Family, McpMeta, Op};
use caster_contracts::{CasterError, ErrorCode};
use clap::{ArgMatches, FromArgMatches};
use serde_json::Value;
use std::fmt;

/// One registered op, type-erased for the CLI and MCP adapters.
#[derive(Clone, Copy)]
pub struct OpEntry {
    pub name: &'static str,
    pub cli: &'static [&'static str],
    pub family: Family,
    pub effect: Effect,
    pub about: &'static str,
    pub data_contract: &'static str,
    pub mcp: Option<McpMeta>,
    /// Adds the op's input arguments to a clap command.
    pub augment: fn(clap::Command) -> clap::Command,
    /// Parses the input from clap matches, then runs the op through the wrappers.
    pub run_matches: fn(&Ctx, &ArgMatches) -> Result<Rendered, CasterError>,
    /// Deserialises the input from JSON (`null` is `{}`), then runs the op through the wrappers.
    pub run_json: fn(&Ctx, Value) -> Result<Rendered, CasterError>,
    pub input_schema: fn() -> schemars::Schema,
    pub output_schema: fn() -> schemars::Schema,
}

impl OpEntry {
    /// The entry of an op type.
    pub fn of<O: Op>() -> Self {
        Self {
            name: O::NAME,
            cli: O::CLI,
            family: O::FAMILY,
            effect: O::EFFECT,
            about: O::ABOUT,
            data_contract: O::DATA_CONTRACT,
            mcp: O::MCP,
            augment: <O::Input as clap::Args>::augment_args,
            run_matches: run_matches::<O>,
            run_json: run_json::<O>,
            input_schema: || schemars::schema_for!(O::Input),
            output_schema: || caster_contracts::schema::output_schema::<O::Output>(),
        }
    }

    /// The CLI path as typed, for example `slice list`.
    pub fn command_line(&self) -> String {
        self.cli.join(" ")
    }
}

impl fmt::Debug for OpEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpEntry")
            .field("name", &self.name)
            .field("cli", &self.cli)
            .field("family", &self.family)
            .field("effect", &self.effect)
            .field("data_contract", &self.data_contract)
            .field("mcp", &self.mcp)
            .finish_non_exhaustive()
    }
}

/// Every op, in registration order.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    entries: Vec<OpEntry>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an op.
    ///
    /// # Panics
    ///
    /// On a programming error in the op table: a duplicate name, CLI path or MCP tool name, an empty CLI path,
    /// or an MCP op whose effect is not Read or Ops (architecture §9).
    pub fn add<O: Op>(&mut self) {
        let e = OpEntry::of::<O>();
        assert!(!e.cli.is_empty(), "op {}: empty CLI path", e.name);
        assert!(self.get(e.name).is_none(), "op {}: registered twice", e.name);
        assert!(
            self.find_cli(e.cli).is_none(),
            "op {}: CLI path `{}` taken",
            e.name,
            e.command_line()
        );
        if let Some(m) = &e.mcp {
            assert!(
                e.effect.mcp_allowed(),
                "op {}: an MCP tool must have effect Read or Ops, not {}",
                e.name,
                e.effect.as_str()
            );
            assert!(
                self.mcp_tool(m.tool).is_none(),
                "op {}: MCP tool `{}` taken",
                e.name,
                m.tool
            );
        }
        self.entries.push(e);
    }

    pub fn get(&self, name: &str) -> Option<&OpEntry> {
        self.entries.iter().find(|e| e.name == name)
    }

    pub fn iter(&self) -> impl Iterator<Item = &OpEntry> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The op at a CLI path, for example `["slice", "list"]`.
    pub fn find_cli<S: AsRef<str>>(&self, path: &[S]) -> Option<&OpEntry> {
        self.entries
            .iter()
            .find(|e| e.cli.len() == path.len() && e.cli.iter().zip(path).all(|(a, b)| *a == b.as_ref()))
    }

    /// The op behind an MCP tool name.
    pub fn mcp_tool(&self, tool: &str) -> Option<&OpEntry> {
        self.entries.iter().find(|e| e.mcp.is_some_and(|m| m.tool == tool))
    }

    /// Runs an op by name with a JSON input, through the wrappers. An unknown name is `USAGE`.
    pub fn run_json(&self, ctx: &Ctx, name: &str, v: Value) -> Result<Rendered, CasterError> {
        let e = self
            .get(name)
            .ok_or_else(|| CasterError::new(ErrorCode::Usage, format!("unknown op `{name}`")))?;
        (e.run_json)(ctx, v)
    }
}

/// The wrapper checks of architecture §7.2, run before an op's body:
///
/// - `Owner` needs `caps.owner_act` (`OWNER_ONLY`);
/// - `Machine` needs a non-sandboxed environment that may write the machine (`CAPABILITY_DENIED`);
/// - `Remote` needs `caps.network` (`CAPABILITY_DENIED`).
///
/// `cli` names the op in the message.
pub fn check_effect(ctx: &Ctx, cli: &[&str], effect: Effect) -> Result<(), CasterError> {
    let cmd = cli.join(" ");
    match effect {
        Effect::Owner if !ctx.caps.owner_act => Err(CasterError::new(
            ErrorCode::OwnerOnly,
            format!(
                "`caster {cmd}` is an owner act: the owner runs it in their own terminal, \
                 with no agent marker in the environment"
            ),
        )),
        Effect::Machine if ctx.env.sandbox || !ctx.caps.write_machine => Err(CasterError::new(
            ErrorCode::CapabilityDenied,
            format!("`caster {cmd}` changes the machine and is refused in a sandbox"),
        )),
        Effect::Remote if !ctx.caps.network => Err(CasterError::new(
            ErrorCode::CapabilityDenied,
            format!("`caster {cmd}` needs the network, which is refused in a sandbox"),
        )),
        _ => Ok(()),
    }
}

/// The function every op error's message passes through before it leaves the registry (the secret redactor,
/// installed by the `caster` lib): an argument echoed into a message, or a child process's output line, never
/// carries a secret into an envelope, a transcript or a log.
static ERROR_REDACTOR: std::sync::OnceLock<fn(&str) -> String> = std::sync::OnceLock::new();

/// Installs the error redactor; the first call wins.
pub fn set_error_redactor(f: fn(&str) -> String) {
    let _ = ERROR_REDACTOR.set(f);
}

/// An op error with its message redacted by the installed redactor.
pub fn redact_error(mut e: CasterError) -> CasterError {
    if let Some(f) = ERROR_REDACTOR.get() {
        e.message = f(&e.message);
    }
    e
}

fn run_matches<O: Op>(ctx: &Ctx, m: &ArgMatches) -> Result<Rendered, CasterError> {
    let input = <O::Input as FromArgMatches>::from_arg_matches(m).map_err(|e| {
        CasterError::new(
            ErrorCode::Usage,
            format!("caster {}: {}", O::CLI.join(" "), first_line(&e.to_string())),
        )
    });
    input.and_then(|i| run_checked::<O>(ctx, i)).map_err(redact_error)
}

fn run_json<O: Op>(ctx: &Ctx, v: Value) -> Result<Rendered, CasterError> {
    let v = if v.is_null() {
        Value::Object(Default::default())
    } else {
        v
    };
    let input: Result<O::Input, CasterError> = serde_json::from_value(v).map_err(|e| {
        CasterError::new(
            ErrorCode::Usage,
            format!("{}: invalid input: {}", O::NAME, clip(&e.to_string())),
        )
    });
    input.and_then(|i| run_checked::<O>(ctx, i)).map_err(redact_error)
}

/// The wrappers, then the body: the effect checks, and under `--plan` (for an effect other than Read) a context
/// whose providers refuse every side effect.
fn run_checked<O: Op>(ctx: &Ctx, input: O::Input) -> Result<Rendered, CasterError> {
    check_effect(ctx, O::CLI, O::EFFECT)?;
    let out = if ctx.opts.plan && O::EFFECT.plannable() {
        O::run(&plan_ctx(ctx), input)?
    } else {
        O::run(ctx, input)?
    };
    render(&out, &ctx.render_opts())
}

fn first_line(s: &str) -> String {
    clip(
        s.lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or(s)
            .trim_start_matches("error: "),
    )
}

/// At most 200 characters, so a long input never floods an error message.
fn clip(s: &str) -> String {
    const MAX: usize = 200;
    match s.char_indices().nth(MAX) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakes;
    use crate::output::{RenderOpts, RenderText};
    use crate::{McpFamily, Role};
    use caster_contracts::input::{HoldInput, SliceShowInput};
    use serde::Serialize;
    use std::path::Path;
    use std::sync::Arc;

    crate::declare_output!(Out);

    impl RenderText for Out<Echo> {
        fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
            out.push_str(&self.0.id);
        }
    }

    #[derive(Debug, Clone, Default, PartialEq, Serialize, schemars::JsonSchema)]
    struct Echo {
        id: String,
    }

    struct Show;
    impl Op for Show {
        const NAME: &'static str = "slice.show";
        const CLI: &'static [&'static str] = &["slice", "show"];
        const FAMILY: Family = Family::State;
        const EFFECT: Effect = Effect::Read;
        const ABOUT: &'static str = "Echo the ID";
        const DATA_CONTRACT: &'static str = "caster.slice.show/1";
        const MCP: Option<McpMeta> = Some(McpMeta::new("slice", McpFamily::Core, &[Role::Orchestrator]));
        type Input = SliceShowInput;
        type Output = Out<Echo>;
        fn run(_ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
            if input.id.is_empty() {
                return Err(CasterError::new(ErrorCode::Usage, "an ID is required"));
            }
            Ok(Echo { id: input.id }.into())
        }
    }

    struct Hold;
    impl Op for Hold {
        const NAME: &'static str = "hold";
        const CLI: &'static [&'static str] = &["hold"];
        const FAMILY: Family = Family::Owner;
        const EFFECT: Effect = Effect::Owner;
        const ABOUT: &'static str = "Hold";
        const DATA_CONTRACT: &'static str = "caster.owner.act/1";
        type Input = HoldInput;
        type Output = Out<Echo>;
        fn run(_ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
            Ok(Echo {
                id: input.reason.unwrap_or_default(),
            }
            .into())
        }
    }

    struct HoldAsTool;
    impl Op for HoldAsTool {
        const NAME: &'static str = "hold2";
        const CLI: &'static [&'static str] = &["hold2"];
        const FAMILY: Family = Family::Owner;
        const EFFECT: Effect = Effect::Owner;
        const ABOUT: &'static str = "Hold";
        const DATA_CONTRACT: &'static str = "caster.owner.act/1";
        const MCP: Option<McpMeta> = Some(McpMeta::new("hold", McpFamily::Owner, &[]));
        type Input = HoldInput;
        type Output = Out<Echo>;
        fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
            unreachable!("never registered")
        }
    }

    /// Installs a plugin and lists the plugins, so plan mode has a side effect to refuse without refusing reads.
    struct Launch;
    impl Op for Launch {
        const NAME: &'static str = "launch";
        const CLI: &'static [&'static str] = &["launch"];
        const FAMILY: Family = Family::Adopt;
        const EFFECT: Effect = Effect::Ops;
        const ABOUT: &'static str = "Launch";
        const DATA_CONTRACT: &'static str = "caster.test/1";
        type Input = HoldInput;
        type Output = Out<Echo>;
        fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
            let plugins = ctx.providers.plugins.installed()?.len();
            ctx.providers.plugins.install("p", Default::default(), Path::new("."))?;
            Ok(Echo {
                id: format!("installed {plugins}"),
            }
            .into())
        }
    }

    #[test]
    fn plan_mode_refuses_provider_side_effects_but_not_reads() {
        let mut r = Registry::new();
        r.add::<Launch>();
        let mut ctx = fakes::ctx(Path::new("."));
        assert_eq!(r.run_json(&ctx, "launch", Value::Null).unwrap().text, "installed 0");

        ctx.opts.plan = true;
        let err = r.run_json(&ctx, "launch", Value::Null).unwrap_err();
        assert_eq!(err.code, ErrorCode::CapabilityDenied);
        assert!(
            err.message.starts_with("--plan: installing a plugin"),
            "{}",
            err.message
        );

        let plan = plan_ctx(&ctx);
        assert!(plan.providers.plugins.installed().is_ok());
        assert!(
            plan.providers
                .plugins
                .install("p", Default::default(), Path::new("."))
                .is_err()
        );
        let id = caster_contracts::ids::SliceId::new("G1-S1", "G1", None);
        assert!(plan.providers.gate.accept(&ctx, &id, Path::new("."), "abc").is_err());

        // The charter path is handed a `--plan` context, whatever context the op passes it.
        let charter = Arc::new(fakes::FakeCharter::new());
        let mut wired = ctx.clone();
        wired.opts.plan = false;
        wired.providers.charter = charter.clone();
        let plan = plan_ctx(&wired);
        let opened = plan
            .providers
            .charter
            .open(&wired, "charter.open", Default::default(), &[], false)
            .unwrap();
        assert!(!opened.recorded);
        assert!(charter.calls().iter().all(|c| c.plan), "{:?}", charter.calls());
    }

    fn registry() -> Registry {
        let mut r = Registry::new();
        r.add::<Show>();
        r.add::<Hold>();
        r
    }

    #[test]
    fn registry_runs_json_and_matches_through_one_path() {
        let r = registry();
        let ctx = fakes::ctx(Path::new("."));
        let out = r
            .run_json(&ctx, "slice.show", serde_json::json!({"id": "G1-S2"}))
            .unwrap();
        assert_eq!(out.json, serde_json::json!({"id": "G1-S2"}));
        assert_eq!(out.text, "G1-S2");

        let e = r.get("slice.show").unwrap();
        let cmd = (e.augment)(clap::Command::new("show"));
        let m = cmd.try_get_matches_from(["show", "G1-S3"]).unwrap();
        assert_eq!(
            (e.run_matches)(&ctx, &m).unwrap().json,
            serde_json::json!({"id": "G1-S3"})
        );

        assert_eq!(r.len(), 2);
        assert_eq!(r.find_cli(&["slice", "show"]).unwrap().name, "slice.show");
        assert_eq!(r.mcp_tool("slice").unwrap().name, "slice.show");
        assert!(r.find_cli(&["slice"]).is_none());
    }

    #[test]
    fn registry_maps_bad_input_and_unknown_ops_to_usage() {
        let r = registry();
        let ctx = fakes::ctx(Path::new("."));
        let err = r
            .run_json(&ctx, "slice.show", serde_json::json!({"id": 3}))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage);
        let err = r.run_json(&ctx, "nope", Value::Null).unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage);
        // `null` is `{}`, so the op's own check answers.
        let err = r.run_json(&ctx, "slice.show", Value::Null).unwrap_err();
        assert_eq!(err.message, "an ID is required");
    }

    #[test]
    fn owner_ops_need_the_owner_capability() {
        let r = registry();
        let mut ctx = fakes::ctx(Path::new("."));
        let err = r
            .run_json(&ctx, "hold", serde_json::json!({"reason": "lunch"}))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::OwnerOnly);
        ctx.caps.owner_act = true;
        assert_eq!(
            r.run_json(&ctx, "hold", serde_json::json!({"reason": "lunch"}))
                .unwrap()
                .text,
            "lunch"
        );
    }

    #[test]
    fn machine_and_remote_effects_are_refused_when_confined() {
        let mut ctx = fakes::ctx(Path::new("."));
        ctx.caps = crate::Capabilities::all();
        assert!(check_effect(&ctx, &["setup"], Effect::Machine).is_ok());
        assert!(check_effect(&ctx, &["push"], Effect::Remote).is_ok());
        ctx.env = crate::EnvFacts::from_vars([("CASTER_SANDBOX".to_string(), "1".to_string())].into(), true, true);
        assert_eq!(
            check_effect(&ctx, &["setup"], Effect::Machine).unwrap_err().code,
            ErrorCode::CapabilityDenied
        );
        ctx.caps.network = false;
        assert_eq!(
            check_effect(&ctx, &["push"], Effect::Remote).unwrap_err().code,
            ErrorCode::CapabilityDenied
        );
        assert!(check_effect(&ctx, &["status"], Effect::Read).is_ok());
        assert!(check_effect(&ctx, &["queue", "note"], Effect::Ops).is_ok());
    }

    #[test]
    #[should_panic(expected = "an MCP tool must have effect Read or Ops")]
    fn registry_refuses_an_owner_op_as_mcp_tool() {
        let mut r = Registry::new();
        r.add::<HoldAsTool>();
    }

    #[test]
    #[should_panic(expected = "registered twice")]
    fn registry_refuses_a_duplicate_name() {
        let mut r = registry();
        r.add::<Show>();
    }

    #[test]
    fn declared_outputs_keep_the_inner_schema_and_json() {
        assert_eq!(schemars::schema_for!(Out<Echo>), schemars::schema_for!(Echo));
        let e = Echo { id: "x".into() };
        assert_eq!(
            serde_json::to_value(Out(e.clone())).unwrap(),
            serde_json::to_value(e).unwrap()
        );
    }
}
