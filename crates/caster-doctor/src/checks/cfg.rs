//! CFG: the two config files, one check per finding ID of `caster_core::config` (its module docs hold the table).
//! `CFG002` is the scope check of R-SCOPE-01: a key in the wrong file.

use super::{Shared, fail, pass, skip, warn};
use crate::site;
use caster_contracts::adopt::CheckResult;
use caster_contracts::config::{ConfigFinding, FindingLevel};
use caster_op::Ctx;

/// The findings of one config file, or why it was not linted.
#[derive(Debug, Clone)]
pub(crate) struct FileLint {
    /// `caster.toml` or `user config`.
    pub label: &'static str,
    /// `None` when the file does not exist (or, for the project, when there is no project).
    pub findings: Option<Vec<ConfigFinding>>,
}

impl FileLint {
    /// The file does not parse: every other check of it is moot.
    fn broken(&self) -> bool {
        self.findings
            .as_ref()
            .is_some_and(|f| f.iter().any(|x| x.id == "CFG001" && x.key.is_empty()))
    }
}

/// The findings of the project file and of the user config of a context.
pub(crate) fn lint_files(ctx: &Ctx) -> (FileLint, FileLint) {
    let file = site::project_file(ctx);
    let project = match &file {
        Some(f) => FileLint {
            label: "caster.toml",
            findings: Some(match std::fs::read(f) {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => caster_core::config::lint_project(&text, f.parent()),
                    Err(_) => vec![unreadable("caster.toml is not UTF-8 text")],
                },
                Err(e) => vec![unreadable(&format!("cannot read caster.toml: {}", e.kind()))],
            }),
        },
        None => FileLint {
            label: "caster.toml",
            findings: None,
        },
    };
    // The user config this invocation read; when none was read there is nothing to lint.
    let user_path = ctx.user_file.clone().filter(|p| p.is_file());
    let user = FileLint {
        label: "user config",
        findings: user_path.as_ref().map(|p| match std::fs::read(p) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => caster_core::config::lint_user(&text),
                Err(_) => vec![unreadable("the user config is not UTF-8 text")],
            },
            Err(e) => vec![unreadable(&format!("cannot read the user config: {}", e.kind()))],
        }),
    };
    (project, user)
}

fn unreadable(msg: &str) -> ConfigFinding {
    let mut f = ConfigFinding::default();
    f.id = "CFG001".into();
    f.level = FindingLevel::Error;
    f.message = msg.into();
    f
}

/// Which files a CFG check reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Files {
    Project,
    Both,
}

/// One CFG check: the findings with `id` in the files it covers.
fn check(ctx: &Ctx, id: &str, files: Files, ok: &str) -> CheckResult {
    let (project, user) = lint_files(ctx);
    let mut evidence = Vec::new();
    let mut worst: Option<FindingLevel> = None;
    let mut keys: Vec<String> = Vec::new();
    let mut linted = 0;
    let mut moot = 0;
    let covered: Vec<&FileLint> = match files {
        Files::Project => vec![&project],
        Files::Both => vec![&project, &user],
    };
    for file in covered {
        let Some(findings) = &file.findings else {
            continue;
        };
        if id != "CFG001" && file.broken() {
            moot += 1;
            continue;
        }
        linted += 1;
        for f in findings.iter().filter(|f| f.id == id) {
            worst = Some(match (worst, f.level) {
                (Some(FindingLevel::Error), _) | (_, FindingLevel::Error) => FindingLevel::Error,
                (Some(FindingLevel::Warn), _) | (_, FindingLevel::Warn) => FindingLevel::Warn,
                _ => FindingLevel::Info,
            });
            let key = if f.key.is_empty() {
                String::new()
            } else {
                format!("{}: ", f.key)
            };
            evidence.push(format!("{}: {key}{}", file.label, f.message));
            if !f.key.is_empty() && !keys.contains(&f.key) {
                keys.push(f.key.clone());
            }
        }
    }
    if id == "CFG001" && project.findings.is_none() {
        let mut ev = vec![format!("no caster.toml in {} or above it", site::shown(&ctx.cwd))];
        ev.extend(evidence);
        return fail("not inside a caster project", ev, "caster init --plan");
    }
    if linted == 0 {
        return skip(if moot > 0 {
            "the config does not parse (CFG001)"
        } else if files == Files::Project {
            "no caster.toml here"
        } else {
            "no config file here"
        });
    }
    let fix = match (id, keys.first()) {
        ("CFG002", Some(k)) => format!("caster config explain {k}"),
        ("CFG003", _) => "caster config migrate --plan".to_string(),
        ("CFG020", Some(k)) => format!("caster config explain {k}"),
        _ => "caster config validate".to_string(),
    };
    match worst {
        Some(FindingLevel::Error) => fail(summary(id, &evidence), evidence, fix),
        Some(FindingLevel::Warn) => warn(summary(id, &evidence), evidence, fix),
        _ => pass(ok),
    }
}

fn summary(id: &str, evidence: &[String]) -> String {
    let what = match id {
        "CFG001" => "a config file does not load",
        "CFG002" => "a key is in the wrong config file",
        "CFG003" => "a config schema this caster does not read, or one too old for the file's tables",
        "CFG004" => "[ids] does not compile",
        "CFG005" => "a [commits] template does not compile",
        "CFG006" => "project.id is not a file-name slug",
        "CFG007" => "the owner language or [questions] is off",
        "CFG008" => "a configured regex does not compile",
        "CFG009" => "a configured glob does not compile",
        "CFG010" => "guard.protected_paths names an unknown {paths.*} key",
        "CFG011" => "a count or time that must be positive is zero",
        "CFG012" => "a git name is empty or malformed",
        "CFG013" => "git.push_refs is empty: nothing can be pushed",
        "CFG014" => "a [paths] entry leaves the repository",
        "CFG015" => "an owner gate is unnamed, empty or named twice",
        "CFG016" => "a role lacks a model or has an unknown effort",
        "CFG017" => "a list the method relies on is empty",
        "CFG020" => "a key caster does not know (often a typo)",
        "CFG030" => "specialists' slices, owns or class paths overlap",
        "CFG031" => "a specialist's charter is not <TRACK>0 covered by its slices, or the Head is missing",
        "CFG032" => "a specialist ID or a models role is not valid",
        "CFG033" => "a class path is outside its specialist's owns, or a sample is out of range",
        "CFG034" => "a specialist's display name collides or looks like an act word or an ID",
        "CFG035" => "a produced path is in another specialist's owns, or goes to an unknown specialist",
        _ => "config findings",
    };
    match evidence.len() {
        0 | 1 => what.to_string(),
        n => format!("{what} ({n} findings)"),
    }
}

pub(crate) fn cfg001(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG001",
        Files::Both,
        "both config files parse, with their required keys",
    )
}

pub(crate) fn cfg002(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG002", Files::Both, "every key is in the file that owns it")
}

pub(crate) fn cfg003(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG003", Files::Both, "the config schema is one this caster reads")
}

pub(crate) fn cfg004(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG004", Files::Project, "[ids] compiles")
}

pub(crate) fn cfg005(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG005", Files::Project, "the [commits] templates compile")
}

pub(crate) fn cfg006(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG006", Files::Project, "project.id is a file-name slug")
}

pub(crate) fn cfg007(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG007", Files::Project, "the owner language is known")
}

pub(crate) fn cfg008(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG008", Files::Project, "the configured regexes compile")
}

pub(crate) fn cfg009(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG009", Files::Project, "the configured globs compile")
}

pub(crate) fn cfg010(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG010",
        Files::Project,
        "guard.protected_paths names known {paths.*} keys only",
    )
}

pub(crate) fn cfg011(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG011", Files::Project, "counts and times are positive")
}

pub(crate) fn cfg012(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG012", Files::Project, "the git names are well formed")
}

pub(crate) fn cfg013(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG013", Files::Project, "git.push_refs names something to push")
}

pub(crate) fn cfg014(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG014", Files::Project, "the [paths] stay inside the repository")
}

pub(crate) fn cfg015(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG015",
        Files::Project,
        "owner gates are named, cover slices and are unique",
    )
}

pub(crate) fn cfg016(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG016",
        Files::Project,
        "every role has a model and a known effort",
    )
}

pub(crate) fn cfg017(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG017",
        Files::Project,
        "the lists the method relies on are not empty",
    )
}

pub(crate) fn cfg020(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(ctx, "CFG020", Files::Both, "every key is one caster knows")
}

pub(crate) fn cfg030(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG030",
        Files::Project,
        "no two specialists share slices, owns or class paths",
    )
}

pub(crate) fn cfg031(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG031",
        Files::Project,
        "every charter is <TRACK>0 inside its slices, and the Head exists",
    )
}

pub(crate) fn cfg032(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG032",
        Files::Project,
        "specialist IDs are well formed and models name engine roles",
    )
}

pub(crate) fn cfg033(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG033",
        Files::Project,
        "class paths are inside owns and samples are from 0.05 to 1",
    )
}

pub(crate) fn cfg034(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG034",
        Files::Project,
        "display names are unique and no act word or ID",
    )
}

pub(crate) fn cfg035(ctx: &Ctx, _: &Shared) -> CheckResult {
    check(
        ctx,
        "CFG035",
        Files::Project,
        "produced paths are outside other specialists' owns and go to known specialists",
    )
}
