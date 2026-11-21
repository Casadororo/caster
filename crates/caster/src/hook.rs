//! `caster hook <handler>`: the hook path never panics outward and always exits 0 (architecture §7.14, §10.4).

use crate::{hook_context_from, registry};
use caster_contracts::hook::{HookEvent, HookInput, HookOutput, PreToolUseOutput};
use caster_contracts::{CasterError, ErrorCode};
use caster_hooks::HookDeps;
use caster_op::{Ctx, EnvFacts};
use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

/// Handles one hook invocation and returns what to print on stdout: nothing for an empty answer (and for an
/// unknown handler), else one JSON object.
///
/// The environment facts are captured once, at the start: the context is built from them, and every failure
/// path reads `CASTER_ENGINE_STEP` from them, so an engine step's tool call is denied there too (engine §5).
/// The context is the trusted one of [`crate::hook_context`]. A context that cannot be built, a panic in the
/// handler, or stdin that is not a JSON object goes to `caster_hooks::on_failure`, the failure policy of §10.4;
/// if that fails too, a fixed answer applies the same policy without role resolution.
pub fn hook_main(handler: &str, stdin: &[u8]) -> String {
    hook_main_with(handler, stdin, EnvFacts::detect())
}

/// [`hook_main`] with the environment facts it captured.
fn hook_main_with(handler: &str, stdin: &[u8], env: EnvFacts) -> String {
    let Some(event) = HookEvent::from_handler(handler) else {
        return String::new();
    };
    let fail =
        |ctx: Option<&Ctx>, input: &HookInput, reason: &str| caster_hooks::on_failure(event, input, ctx, &env, reason);
    let out = match serde_json::from_slice::<HookInput>(stdin) {
        Ok(input) => run_guarded(
            event,
            &input,
            &env,
            |input| {
                let cwd = input.cwd.as_deref().map(Path::new);
                let ctx = hook_context_from(cwd, env.clone())?;
                Ok(ctx)
            },
            |ctx, input| {
                let reg = registry();
                let deps = HookDeps::new(ctx, &reg, &caster_state::card, &caster_claude::cost::agent_cost);
                caster_hooks::handle(event, input.clone(), &deps)
            },
            fail,
        ),
        Err(_) => failure(
            event,
            &HookInput::default(),
            None,
            &env,
            "hook input is not a JSON object",
            &fail,
        ),
    };
    render(&out)
}

/// The guarded hook run: builds the context, runs the handler, and on an error or a panic in either answers
/// through `fail` (and, if `fail` panics, through the fixed fallback, which reads the engine step from `env`).
/// Never panics.
pub fn run_guarded(
    event: HookEvent,
    input: &HookInput,
    env: &EnvFacts,
    make_ctx: impl FnOnce(&HookInput) -> Result<Ctx, CasterError>,
    handle: impl FnOnce(&Ctx, &HookInput) -> HookOutput,
    fail: impl Fn(Option<&Ctx>, &HookInput, &str) -> HookOutput,
) -> HookOutput {
    let ctx = match catch_unwind(AssertUnwindSafe(|| make_ctx(input))) {
        Ok(Ok(ctx)) => ctx,
        Ok(Err(e)) => return failure(event, input, None, env, &context_reason(&e), &fail),
        Err(panic) => return failure(event, input, None, env, &panic_reason(panic.as_ref()), &fail),
    };
    match catch_unwind(AssertUnwindSafe(|| handle(&ctx, input))) {
        Ok(out) => out,
        Err(panic) => failure(event, input, Some(&ctx), env, &panic_reason(panic.as_ref()), &fail),
    }
}

fn failure(
    event: HookEvent,
    input: &HookInput,
    ctx: Option<&Ctx>,
    env: &EnvFacts,
    reason: &str,
    fail: &dyn Fn(Option<&Ctx>, &HookInput, &str) -> HookOutput,
) -> HookOutput {
    catch_unwind(AssertUnwindSafe(|| fail(ctx, input, reason)))
        .unwrap_or_else(|_| fallback(event, input, caster_hooks::engine_step(env).is_some(), reason))
}

/// The failure policy without role resolution: PreToolUse denies when the session is an engine step's
/// (`engine_step`) or the input carries an `agent_id` (a subagent whose role could not be resolved), and allows
/// with a `systemMessage` otherwise; other events get a `systemMessage` only.
fn fallback(event: HookEvent, input: &HookInput, engine_step: bool, reason: &str) -> HookOutput {
    let message = format!("caster guard degraded: {reason}");
    if event != HookEvent::PreToolUse {
        return HookOutput::system_message(message);
    }
    let subagent = input.agent_id.as_deref().is_some_and(|a| !a.trim().is_empty());
    let mut answer = if subagent || engine_step {
        PreToolUseOutput::deny("caster could not check this tool call; it is denied until the guard works again")
    } else {
        PreToolUseOutput::allow()
    };
    answer.system_message = Some(message);
    answer.into()
}

fn context_reason(e: &CasterError) -> String {
    format!("no context ({})", e.code)
}

/// A panic's message, as a reason; the payload is a `&str` or a `String` for `panic!` and `todo!`.
fn panic_reason(panic: &(dyn Any + Send)) -> String {
    let msg = panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown".into());
    let msg: String = msg.chars().take(200).collect();
    format!("internal error: {msg}")
}

/// Nothing for an empty answer, else the JSON object and a newline.
fn render(out: &HookOutput) -> String {
    if *out == HookOutput::default() {
        return String::new();
    }
    match serde_json::to_string(out) {
        Ok(s) => s + "\n",
        Err(_) => {
            let e = CasterError::new(ErrorCode::Internal, "hook output does not serialise");
            format!("{{\"systemMessage\":\"caster guard degraded: {}\"}}\n", e.code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::hook::PermissionDecision;
    use caster_op::fakes;
    use std::collections::BTreeMap;

    fn input(agent: Option<&str>) -> HookInput {
        let mut i = HookInput::default();
        i.agent_id = agent.map(str::to_string);
        i
    }

    fn decision(out: &HookOutput) -> Option<PermissionDecision> {
        out.hook_specific_output.as_ref().and_then(|h| h.permission_decision)
    }

    /// The environment facts of a hook, with `CASTER_ENGINE_STEP` when `step` is given.
    fn env(step: Option<&str>) -> EnvFacts {
        let vars: BTreeMap<String, String> = step
            .map(|s| ("CASTER_ENGINE_STEP".to_string(), s.to_string()))
            .into_iter()
            .collect();
        EnvFacts::from_vars(vars, false, false)
    }

    fn ok_ctx(_: &HookInput) -> Result<Ctx, CasterError> {
        Ok(fakes::ctx(Path::new(".")))
    }

    #[test]
    fn guarded_hook_returns_the_handler_answer() {
        let out = run_guarded(
            HookEvent::PreToolUse,
            &input(None),
            &env(None),
            ok_ctx,
            |_, _| PreToolUseOutput::allow().into(),
            |_, _, _| unreachable!("no failure"),
        );
        assert_eq!(decision(&out), Some(PermissionDecision::Allow));
    }

    #[test]
    fn guarded_hook_sends_a_handler_panic_to_the_failure_policy_with_the_context() {
        let out = run_guarded(
            HookEvent::PreToolUse,
            &input(Some("a1")),
            &env(None),
            ok_ctx,
            |_, _| panic!("boom"),
            |ctx, _, reason| {
                assert!(ctx.is_some());
                HookOutput::system_message(reason.to_string())
            },
        );
        assert_eq!(out.system_message.as_deref(), Some("internal error: boom"));
    }

    #[test]
    fn guarded_hook_sends_a_context_error_to_the_failure_policy_without_context() {
        let out = run_guarded(
            HookEvent::SessionStart,
            &input(None),
            &env(None),
            |_| Err(CasterError::new(ErrorCode::ConfigInvalid, "bad")),
            |_, _| unreachable!("no handler without a context"),
            |ctx, _, reason| {
                assert!(ctx.is_none());
                HookOutput::system_message(reason.to_string())
            },
        );
        assert_eq!(out.system_message.as_deref(), Some("no context (CONFIG_INVALID)"));
    }

    #[test]
    fn guarded_hook_falls_back_when_the_failure_policy_panics_too() {
        let failing = |_: Option<&Ctx>, _: &HookInput, _: &str| -> HookOutput { panic!("policy down") };
        let plain = env(None);

        // A subagent's tool call is denied.
        let out = run_guarded(
            HookEvent::PreToolUse,
            &input(Some("a1")),
            &plain,
            ok_ctx,
            |_, _| panic!("x"),
            failing,
        );
        assert_eq!(decision(&out), Some(PermissionDecision::Deny));
        assert!(out.system_message.unwrap().starts_with("caster guard degraded: "));

        // The main session's tool call is allowed, with the degradation said.
        let out = run_guarded(
            HookEvent::PreToolUse,
            &input(None),
            &plain,
            ok_ctx,
            |_, _| panic!("x"),
            failing,
        );
        assert_eq!(decision(&out), Some(PermissionDecision::Allow));
        assert!(out.system_message.is_some());

        // Other events only say it.
        let out = run_guarded(
            HookEvent::SubagentStop,
            &input(Some("a1")),
            &plain,
            ok_ctx,
            |_, _| panic!("x"),
            failing,
        );
        assert_eq!(decision(&out), None);
        assert!(out.system_message.is_some());
    }

    /// Engine §5: an engine step's session (`CASTER_ENGINE_STEP` in the facts the hook captured) never resolves
    /// to the interactive default, on the failure paths either: a context error, a panic, a failure policy that
    /// panics too, and stdin that is not JSON all deny its tool calls, and the other events grant nothing.
    #[test]
    fn an_engine_step_is_denied_on_every_failure_path() {
        let step = env(Some("build"));
        let policy = |event: HookEvent| {
            let step = step.clone();
            move |ctx: Option<&Ctx>, input: &HookInput, reason: &str| {
                caster_hooks::on_failure(event, input, ctx, &step, reason)
            }
        };
        let step_ctx = |_: &HookInput| -> Result<Ctx, CasterError> {
            let mut ctx = fakes::ctx(Path::new("."));
            ctx.env = env(Some("build"));
            Ok(ctx)
        };
        let no_handler = |_: &Ctx, _: &HookInput| -> HookOutput { unreachable!("no handler without a context") };

        // A context that cannot be built, then one that panics.
        let out = run_guarded(
            HookEvent::PreToolUse,
            &input(None),
            &step,
            |_| Err(CasterError::new(ErrorCode::Io, "no cwd")),
            no_handler,
            policy(HookEvent::PreToolUse),
        );
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
        let out = run_guarded(
            HookEvent::PreToolUse,
            &input(None),
            &step,
            |_| panic!("ctx down"),
            no_handler,
            policy(HookEvent::PreToolUse),
        );
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");

        // A handler that panics.
        let out = run_guarded(
            HookEvent::PreToolUse,
            &input(None),
            &step,
            step_ctx,
            |_, _| panic!("boom"),
            policy(HookEvent::PreToolUse),
        );
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");

        // The failure policy panics too: the fixed fallback reads the engine step as well.
        let failing = |_: Option<&Ctx>, _: &HookInput, _: &str| -> HookOutput { panic!("policy down") };
        let out = run_guarded(
            HookEvent::PreToolUse,
            &input(None),
            &step,
            step_ctx,
            |_, _| panic!("x"),
            failing,
        );
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");

        // Other events only say it: no decision, nothing granted.
        let out = run_guarded(
            HookEvent::SessionStart,
            &input(None),
            &step,
            |_| Err(CasterError::new(ErrorCode::Io, "no cwd")),
            no_handler,
            policy(HookEvent::SessionStart),
        );
        assert!(out.hook_specific_output.is_none() && out.decision.is_none(), "{out:?}");
        assert!(out.system_message.is_some());

        // Stdin that is not JSON: denied for the engine step; a plain session keeps the degraded answer.
        let raw = hook_main_with("pre-tool-use", b"not json", env(Some("build")));
        let out: HookOutput = serde_json::from_str(&raw).unwrap();
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{raw}");
        let raw = hook_main_with("pre-tool-use", b"not json", env(None));
        let out: HookOutput = serde_json::from_str(&raw).unwrap();
        assert_eq!(decision(&out), None, "{raw}");
        assert!(out.system_message.is_some());
        let raw = hook_main_with("session-start", b"[1]", env(Some("build")));
        let out: HookOutput = serde_json::from_str(&raw).unwrap();
        assert!(out.hook_specific_output.is_none() && out.decision.is_none(), "{raw}");
    }

    #[test]
    fn hook_output_renders_nothing_when_empty() {
        assert_eq!(render(&HookOutput::default()), "");
        let s = render(&HookOutput::system_message("m"));
        assert_eq!(s, "{\"systemMessage\":\"m\"}\n");
    }

    #[test]
    fn unknown_hook_handlers_answer_nothing() {
        assert_eq!(hook_main("no-such-handler", b"{}"), "");
    }
}
