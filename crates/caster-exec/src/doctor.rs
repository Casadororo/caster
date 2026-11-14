//! The EXE doctor checks (architecture §8.3 `doctor`, §12), over every executor the project allows and this
//! machine configures. With none, each check is skipped.
//!
//! | ID | Checks |
//! |---|---|
//! | EXE001 | the install: the guard copy, its policy (current with the config), and the vendor block |
//! | EXE002 | the CLI was logged in with its executor home (a credential file exists; never read) |
//! | EXE003 | the leak lint over the clone's visible tree |
//! | EXE004 | the clone: separate, push URL disabled, no alternates, hooks path, sparse checkout |
//! | EXE005 | the PATH shim holds no primary tool, and every `tools` entry is in it |

use crate::adapters::{AdapterOpts, adapter_with};
use crate::paths::{Resolved, policy_path, resolve, shim_dir};
use crate::sandbox::{DISABLED_PUSH_URL, clone_facts, guard_spec, sparse_patterns};
use crate::shim::{denied_hashes, is_denied, read_manifest};
use crate::{Check, leak};
use caster_contracts::adopt::CheckStatus;
use caster_op::{Ctx, DoctorCheck};

/// The EXE checks.
pub(crate) fn checks() -> Vec<Box<dyn DoctorCheck>> {
    vec![
        Box::new(Exe {
            id: "EXE001",
            run: install,
        }),
        Box::new(Exe {
            id: "EXE002",
            run: login,
        }),
        Box::new(Exe {
            id: "EXE003",
            run: tree_leaks,
        }),
        Box::new(Exe {
            id: "EXE004",
            run: clone_hygiene,
        }),
        Box::new(Exe {
            id: "EXE005",
            run: shim,
        }),
    ]
}

/// One finding of one executor: `Err((status, message, fix))`.
type Outcome = Result<String, (CheckStatus, String, Option<String>)>;

struct Exe {
    id: &'static str,
    run: fn(&Ctx, &Resolved) -> Outcome,
}

impl DoctorCheck for Exe {
    fn id(&self) -> &'static str {
        self.id
    }

    fn family(&self) -> &'static str {
        "EXE"
    }

    fn run(&self, ctx: &Ctx) -> Check {
        let execs = executors(ctx);
        if execs.is_empty() {
            return Check::new(
                self.id,
                "EXE",
                CheckStatus::Skip,
                "no executor is configured for this project",
            );
        }
        let mut status = CheckStatus::Pass;
        let mut evidence = Vec::new();
        let mut fix = None;
        let mut passes = Vec::new();
        for r in &execs {
            match r {
                Err(e) => {
                    status = worst(status, CheckStatus::Fail);
                    evidence.push(e.clone());
                }
                Ok(r) => match (self.run)(ctx, r) {
                    Ok(m) => passes.push(m),
                    Err((s, m, f)) => {
                        status = worst(status, s);
                        evidence.push(m);
                        if fix.is_none() {
                            fix = f;
                        }
                    }
                },
            }
        }
        let message = if status == CheckStatus::Pass {
            passes.join("; ")
        } else {
            format!("{} of {} executors need attention", evidence.len(), execs.len())
        };
        let mut c = Check::new(self.id, "EXE", status, message);
        c.evidence = evidence;
        c.fix = fix;
        c
    }
}

fn worst(a: CheckStatus, b: CheckStatus) -> CheckStatus {
    let rank = |s: CheckStatus| match s {
        CheckStatus::Fail => 3,
        CheckStatus::Warn => 2,
        CheckStatus::Pass => 1,
        _ => 0,
    };
    if rank(b) > rank(a) { b } else { a }
}

/// The executors to check: every name the project allows that this machine configures, resolved (an error when
/// the machine entry is invalid).
fn executors(ctx: &Ctx) -> Vec<Result<Resolved, String>> {
    let Some(p) = &ctx.project else {
        return Vec::new();
    };
    p.config
        .executors
        .iter()
        .filter(|(_, x)| x.enabled)
        .filter(|(name, _)| crate::paths::machine_entry(ctx, name).is_some())
        .map(|(name, _)| resolve(ctx, name).map_err(|e| format!("{name}: {}", e.message)))
        .collect()
}

fn install(ctx: &Ctx, r: &Resolved) -> Outcome {
    let name = &r.env.name;
    let fix = Some(format!("caster executor install {name}"));
    let Some(a) = adapter_with(&r.kind, AdapterOpts::default()) else {
        return Err((CheckStatus::Fail, format!("{name}: unknown kind {}", r.kind), None));
    };
    let failed: Vec<String> = a
        .preflight(&r.env)
        .into_iter()
        .filter(|c| c.id == "EXE001" && c.status != CheckStatus::Pass)
        .map(|c| c.message)
        .collect();
    if !failed.is_empty() {
        return Err((CheckStatus::Fail, failed.join("; "), fix));
    }
    let current = serde_json::to_value(guard_spec(ctx, &r.env)).ok();
    let written: Option<serde_json::Value> = caster_io::opsfs::read_json(&policy_path(&r.env.home));
    if current != written {
        return Err((
            CheckStatus::Warn,
            format!("{name}: the guard policy differs from the current config"),
            fix,
        ));
    }
    Ok(format!("{name}: installed"))
}

fn login(_ctx: &Ctx, r: &Resolved) -> Outcome {
    let Some(a) = adapter_with(&r.kind, AdapterOpts::default()) else {
        return Err((
            CheckStatus::Fail,
            format!("{}: unknown kind {}", r.env.name, r.kind),
            None,
        ));
    };
    match a.preflight(&r.env).into_iter().find(|c| c.id == "EXE002") {
        Some(c) if c.status != CheckStatus::Pass => Err((CheckStatus::Warn, c.message, c.fix)),
        Some(c) => Ok(c.message),
        None => Ok(format!("{}: login not checked for this kind", r.env.name)),
    }
}

fn tree_leaks(ctx: &Ctx, r: &Resolved) -> Outcome {
    let name = &r.env.name;
    if !r.env.clone.join(".git").is_dir() {
        return Err((
            CheckStatus::Warn,
            format!("{name}: no clone yet"),
            Some(format!("caster executor clone {name}")),
        ));
    }
    match leak::scan_tree(ctx, &r.env) {
        Ok(f) if f.is_empty() => Ok(format!("{name}: the visible tree passes the leak lint")),
        Ok(f) => {
            let list: Vec<String> = f
                .iter()
                .take(8)
                .map(|x| match x.line {
                    Some(n) => format!("{} (line {n})", x.message),
                    None => x.message.clone(),
                })
                .collect();
            Err((
                CheckStatus::Fail,
                format!("{name}: {}", list.join("; ")),
                Some(format!(
                    "hide the files with [executors.{name}] hide, or remove the terms, then caster executor clone {name}"
                )),
            ))
        }
        Err(e) => Err((CheckStatus::Fail, format!("{name}: {}", e.message), None)),
    }
}

fn clone_hygiene(ctx: &Ctx, r: &Resolved) -> Outcome {
    let name = &r.env.name;
    let fix = Some(format!("caster executor clone {name}"));
    let f = clone_facts(ctx, &r.env);
    let mut bad = Vec::new();
    if !f.separate {
        return Err((CheckStatus::Warn, format!("{name}: no separate clone yet"), fix));
    }
    if f.push_url.as_deref() != Some(DISABLED_PUSH_URL) {
        bad.push("the push URL is not disabled");
    }
    if f.alternates {
        bad.push("it borrows objects (alternates)");
    }
    let cfg = crate::paths::project_config(ctx);
    if f.hooks_path.as_deref().map(str::trim) != Some(cfg.git.hooks_path.trim()) {
        bad.push("its hooks path is not the project's");
    }
    let want = sparse_patterns(&cfg, &r.env.project.hide);
    if f.sparse != want {
        bad.push("its sparse checkout differs from the current patterns");
    }
    if bad.is_empty() {
        Ok(format!("{name}: the clone is sandboxed"))
    } else {
        Err((CheckStatus::Fail, format!("{name}: {}", bad.join(", ")), fix))
    }
}

fn shim(ctx: &Ctx, r: &Resolved) -> Outcome {
    let name = &r.env.name;
    let fix = Some(format!("caster executor install {name}"));
    let hashes = denied_hashes(ctx);
    let dir = shim_dir(&r.env.home);
    let primary: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| is_denied(n, &hashes))
                .collect()
        })
        .unwrap_or_default();
    if !primary.is_empty() {
        return Err((
            CheckStatus::Fail,
            format!("{name}: the shim holds {} of the primary's own tools", primary.len()),
            fix,
        ));
    }
    let manifest = read_manifest(&r.env.home);
    let missing: Vec<&str> = r
        .env
        .tools
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty() && !manifest.tools.iter().any(|m| m.name == *t))
        .collect();
    if !missing.is_empty() {
        return Err((
            CheckStatus::Warn,
            format!("{name}: tools not in the shim yet: {}", missing.join(", ")),
            fix,
        ));
    }
    Ok(format!("{name}: the shim holds exactly its tools"))
}
