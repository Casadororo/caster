//! BIN001: another `caster` executable earlier on PATH, as `which -a` would list them. An unrelated program can
//! share the name, so a shadowing one is named and never run.

use super::{Shared, pass, warn};
use crate::site;
use caster_contracts::adopt::CheckResult;
use caster_op::{Ctx, same_path};

/// BIN001: the first `caster` on PATH is this one.
pub(crate) fn shadowed(ctx: &Ctx, sh: &Shared) -> CheckResult {
    let windows = sh.machine.windows();
    let all = site::which_all(&ctx.env, "caster", windows, false);
    let exe = sh.machine.exe();
    let here = exe
        .as_ref()
        .map(|p| site::shown(p))
        .unwrap_or_else(|| "(unknown)".into());
    let dir = exe
        .as_ref()
        .and_then(|p| p.parent())
        .map(site::shown)
        .unwrap_or_else(|| "the caster install dir".into());
    let listed: Vec<String> = all.iter().map(|p| site::shown(p)).collect();
    let Some(first) = all.first() else {
        return warn(
            "caster is not on PATH: an agent's `caster` command does not resolve",
            vec![format!("this caster is {here}")],
            format!("add {dir} to PATH"),
        );
    };
    match &exe {
        Some(me) if same_path(first, me) => {
            if all.len() > 1 {
                pass(format!(
                    "this caster is first on PATH ({} more after it)",
                    all.len() - 1
                ))
            } else {
                pass("this caster is the one on PATH")
            }
        }
        _ => {
            let mut evidence = vec![format!("this caster is {here}")];
            evidence.extend(listed.iter().enumerate().map(|(i, p)| format!("PATH #{}: {p}", i + 1)));
            warn(
                format!(
                    "another caster is earlier on PATH ({}); it may be an unrelated program",
                    site::shown(first)
                ),
                evidence,
                format!(
                    "put {dir} before {} in PATH, or remove the other one",
                    first.parent().map(site::shown).unwrap_or_default()
                ),
            )
        }
    }
}
