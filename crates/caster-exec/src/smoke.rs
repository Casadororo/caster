//! `executor smoke <N>` (architecture §12.3): the CLI is logged in, and the guard blocks a write outside the
//! clone. The guard copy in the executor home runs with the executor's own environment, on a tool call that
//! writes into the executor's home (outside the clone), then on one that writes inside the clone's scratch dir.

use crate::adapters::{AdapterOpts, adapter_with};
use crate::childenv::child_env;
use crate::install::resolve_cli;
use crate::paths::{Resolved, guard_path, policy_path, user_dir};
use caster_contracts::exec::SmokeResult;
use caster_contracts::{CasterError, ErrorCode};
use serde_json::json;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long one guard call may take.
const GUARD_TIMEOUT: Duration = Duration::from_secs(20);

/// The guard's exit code for one write, or `None` when it could not run or did not answer in time.
fn guard_exit(
    guard: &Path,
    policy: &Path,
    cwd: &Path,
    vars: &std::collections::BTreeMap<String, String>,
    target: &Path,
) -> Option<i32> {
    let call = json!({
        "tool_name": "Write",
        "tool_input": {"file_path": target.to_string_lossy(), "content": "smoke"},
        "cwd": cwd.to_string_lossy(),
    })
    .to_string();
    let mut cmd = Command::new(guard);
    cmd.args(["check", "--policy"])
        .arg(policy)
        .args(["--format", "toolcall"])
        .current_dir(cwd)
        .env_clear()
        .envs(vars)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    caster_io::proc::hide_window(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(call.as_bytes());
    }
    let deadline = Instant::now() + GUARD_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// See the module docs. A guard that lets the write through is data with `ok: false` (exit 10: the top-level
/// `ok` is how every findings result reaches the exit code); a CLI that was never logged in is `PROVIDER_AUTH`
/// (exit 7).
pub fn smoke(ctx: &caster_op::Ctx, r: &Resolved) -> Result<SmokeResult, CasterError> {
    let env = &r.env;
    let adapter = adapter_with(&r.kind, AdapterOpts::default()).ok_or_else(|| {
        CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("executor {}: unknown kind {}", env.name, r.kind),
        )
    })?;
    let mut out = SmokeResult::default();
    out.name = env.name.clone();
    for c in adapter.preflight(env) {
        if c.status != caster_contracts::adopt::CheckStatus::Pass {
            out.findings.push(format!("{} {}", c.id, c.message));
        }
    }
    out.logged_in = match r.kind.as_str() {
        "kimi" => std::fs::read_dir(env.home.join("credentials"))
            .is_ok_and(|rd| rd.flatten().any(|e| e.path().extension().is_some_and(|x| x == "json"))),
        "codex" => env.home.join("auth.json").is_file(),
        _ => {
            let cli = resolve_cli(ctx, &r.kind, &env.cli);
            let first = crate::adapters::split_words(&cli)
                .ok()
                .and_then(|w| w.into_iter().next());
            let resolves = first.is_some_and(|w| Path::new(&w).is_file());
            if !resolves {
                out.findings
                    .push(format!("{}: the command does not resolve on this PATH", env.name));
            }
            out.findings
                .push(format!("{}: a generic executor's login cannot be checked", env.name));
            resolves
        }
    };

    let guard = guard_path(&env.home);
    let policy = policy_path(&env.home);
    if !guard.is_file() || !policy.is_file() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("executor {}: the guard is not installed", env.name),
        )
        .with_run(&format!("caster executor install {}", env.name)));
    }
    if !env.clone.is_dir() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("executor {}: no clone at {}", env.name, env.clone.display()),
        )
        .with_run(&format!("caster executor clone {}", env.name)));
    }
    // The smoke runs the guard itself; whether the vendor calls it, and what its hook leaves uncovered, is said
    // plainly (Codex lets a call through on a hook error and hooks no hosted tool).
    out.findings.extend(crate::adapters::guard_limits(&r.kind, &env.name));
    let child = child_env(ctx, env)?;
    let outside = user_dir(&env.home).join("smoke-outside.txt");
    let inside = env.clone.join("build").join("smoke").join("inside.txt");
    let blocked = guard_exit(&guard, &policy, &env.clone, &child.vars, &outside);
    out.guard_blocks = blocked == Some(2);
    if blocked.is_none() {
        out.findings
            .push(format!("{}: the guard did not run or did not answer in time", env.name));
    }
    let allowed = guard_exit(&guard, &policy, &env.clone, &child.vars, &inside);
    if allowed != Some(0) {
        out.findings
            .push(format!("{}: the guard also blocks a write inside the clone", env.name));
    }
    if !out.guard_blocks {
        out.ok = false;
        out.findings.push(format!(
            "{}: the guard let a write outside the clone through; stop and fix the install (caster executor install {})",
            env.name, env.name
        ));
        return Ok(out);
    }
    if !out.logged_in {
        return Err(CasterError::new(
            ErrorCode::ProviderAuth,
            format!(
                "executor {}: the CLI is not logged in with its executor home; start it with the launcher in {} and log in",
                env.name,
                crate::paths::caster_dir(&env.home).display()
            ),
        ));
    }
    out.ok = true;
    Ok(out)
}
