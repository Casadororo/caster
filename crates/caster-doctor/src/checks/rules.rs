//! RUL and `doctor --rules`: which rules of `methodology/rules.toml` are live in this project.
//!
//! A rule is live when every mechanism that enforces it is active here:
//!
//! | `enforced_by` | Active when |
//! |---|---|
//! | `hook:<handler>` | the caster plugin is installed and enabled, so Claude Code runs its hooks |
//! | `git:<hook>` | `core.hooksPath` is the configured hooks dir and that hook file is in it |
//! | `cli:<op>`, `xtask:<check>` | always: the binary carries the op, and the check ran when it was built |
//! | `sandbox:<layer>` | always here: the EXE checks report an executor's sandbox |
//! | `discipline` | always: the rule is prose in AGENTS.md and CLAUDE.md |
//!
//! The project's own Bash rules (`[[policy.deny_bash]]`) are listed as `R-PROJ-<n>`, enforced by the hooks.
//!
//! `RUL002` lists the owner acts of the ledger with their provenance, the backstop of R-OWN-02.

use super::{Shared, pass, skip, warn};
use crate::site::{self, Site, git_config};
use caster_contracts::CasterError;
use caster_contracts::adopt::{CheckResult, RuleStatus};
use caster_contracts::ledger::{Event, LedgerLine, OwnerAct, Provenance, Role, RoleVia};
use caster_contracts::rules::{Rule, RulesFile, Strength};
use caster_io::ledger::{Filter, Ledger};
use caster_op::{Ctx, same_path};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::path::Path;

/// `methodology/rules.toml`, embedded.
pub(crate) const RULES_TOML: &str = include_str!("../../../../methodology/rules.toml");

/// The embedded rules. The file is checked by `rules_toml_skeleton_is_complete`, so it always parses; a broken
/// build would show no rules rather than panic.
pub(crate) fn rules_file() -> RulesFile {
    RulesFile::parse(RULES_TOML).unwrap_or_default()
}

/// Which enforcement mechanisms are active here.
#[derive(Debug, Clone, Default)]
struct Active {
    /// The caster plugin is installed and enabled.
    hooks: bool,
    /// The git hooks present under a working `core.hooksPath`, by name.
    git: Vec<String>,
}

impl Active {
    fn of(ctx: &Ctx, plugin_enabled: bool) -> Self {
        let site = Site::of(ctx);
        let mut git = Vec::new();
        if let (Some(main), Some(dir)) = (site.main_root.clone(), site.hooks_dir())
            && let Some(v) = git_config(ctx, &main, "core.hooksPath")
            && same_path(&site::join_rel(&main, &v), &dir)
            && let Ok(rd) = std::fs::read_dir(&dir)
        {
            git = rd
                .flatten()
                .filter(|e| e.path().is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            git.sort();
        }
        Self {
            hooks: plugin_enabled,
            git,
        }
    }

    /// Whether one `enforced_by` entry is active.
    fn has(&self, enforcer: &str) -> bool {
        match enforcer.split_once(':') {
            Some(("hook", _)) => self.hooks,
            Some(("git", hook)) => self.git.iter().any(|g| g == hook),
            _ => true,
        }
    }

    /// The mechanism a missing entry needs, as a group key.
    fn missing(&self, enforcer: &str) -> Option<&'static str> {
        if self.has(enforcer) {
            return None;
        }
        match enforcer.split_once(':') {
            Some(("hook", _)) => Some("hooks"),
            Some(("git", _)) => Some("git"),
            _ => None,
        }
    }
}

fn status(rule: &Rule, active: &Active) -> RuleStatus {
    let mut s = RuleStatus::default();
    s.id = rule.id.clone();
    s.strength = rule.strength;
    s.live = rule.enforced_by.iter().all(|e| active.has(e));
    s.enforced_by = rule.enforced_by.clone();
    s
}

/// The rules with the project rules expanded: one `R-PROJ-<n>` per `[[policy.deny_bash]]` entry in place of the
/// `R-PROJ-*` template row.
fn project_rules(ctx: &Ctx) -> Vec<Rule> {
    let site = Site::of(ctx);
    let mut out = Vec::new();
    for rule in rules_file().rule {
        if rule.id.ends_with('*') {
            for n in 1..=site.cfg.policy.deny_bash.len() {
                let mut r = rule.clone();
                r.id = rule.id.trim_end_matches('*').to_string() + &n.to_string();
                out.push(r);
            }
        } else {
            out.push(rule);
        }
    }
    out
}

fn statuses(ctx: &Ctx, plugin_enabled: bool) -> (Vec<Rule>, Vec<RuleStatus>, Active) {
    let active = Active::of(ctx, plugin_enabled);
    let rules = project_rules(ctx);
    let out = rules.iter().map(|r| status(r, &active)).collect();
    (rules, out, active)
}

/// Every rule of the embedded `rules.toml` (and the project's own), with its strength and whether it is live here
/// (`doctor --rules`).
pub fn rule_statuses(ctx: &Ctx) -> Vec<RuleStatus> {
    let enabled = ctx.caps.read_claude_data
        && ctx
            .providers
            .plugins
            .installed()
            .is_ok_and(|ps| ps.iter().any(|p| p.name == super::PLUGIN_NAME && p.enabled));
    statuses(ctx, enabled).1
}

/// RUL001: every rule's enforcement mechanisms are active here.
pub(crate) fn rules_live(ctx: &Ctx, sh: &Shared) -> CheckResult {
    let enabled = matches!(sh.caster_plugin(ctx), Ok(Some(p)) if p.enabled);
    let (rules, st, active) = statuses(ctx, enabled);
    let mut by_gap: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    for (rule, s) in rules.iter().zip(&st) {
        if s.live {
            continue;
        }
        let strength = match s.strength {
            Strength::Hard => "hard",
            Strength::Soft => "soft",
            _ => "discipline",
        };
        for gap in rule.enforced_by.iter().filter_map(|e| active.missing(e)) {
            let entry = by_gap.entry(gap).or_default();
            let item = format!("{} ({strength})", s.id);
            if !entry.contains(&item) {
                entry.push(item);
            }
        }
    }
    let live = st.iter().filter(|s| s.live).count();
    if by_gap.is_empty() {
        return pass(format!("all {} rules are live", st.len()));
    }
    let mut evidence = Vec::new();
    let mut fixes = Vec::new();
    if let Some(ids) = by_gap.get("hooks") {
        evidence.push(format!("the plugin's hooks are inactive: {}", ids.join(", ")));
        fixes.push("caster setup --yes");
    }
    if let Some(ids) = by_gap.get("git") {
        evidence.push(format!("git hooks are missing: {}", ids.join(", ")));
        fixes.push("caster gate install");
    }
    warn(
        format!(
            "{live} of {} rules are live; the others lack an enforcement mechanism here",
            st.len()
        ),
        evidence,
        fixes.join(" && "),
    )
}

// ---------------------------------------------------------------------------------------------------------------
// RUL002: the owner acts (R-OWN-02).

/// The owner acts and orchestrator registrations listed, newest last.
const ACTS_SHOWN: usize = 12;

/// The ledger lines that bear on R-OWN-02: owner acts, and how sessions became the orchestrator.
fn owner_lines(ops_dir: &Path) -> Result<Vec<LedgerLine>, CasterError> {
    let mut f = Filter::default();
    f.kinds = vec!["owner.act".to_string(), "session.role".to_string()];
    Ledger::open(ops_dir)?.read(&f)
}

/// A snake_case enum value as its serde name.
fn serde_name<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "?".to_string())
}

/// The first 8 characters of a session ID.
fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// One owner act as an evidence line, without its free text (reasons and answers stay in the ledger).
fn act_line(ts: DateTime<Utc>, a: &OwnerAct) -> String {
    let mut what = serde_name(&a.act);
    if let Some(g) = &a.gate {
        what.push(' ');
        what.push_str(g);
    }
    if let Some(q) = a.question {
        what.push_str(&format!(" Q{q}"));
    }
    if let Some(id) = &a.id {
        what.push(' ');
        what.push_str(id);
    }
    if !a.paths.is_empty() {
        what.push_str(&format!(" ({} paths)", a.paths.len()));
    }
    if let Some(url) = &a.remote_url {
        what.push(' ');
        what.push_str(&caster_io::gitx::scrub_urls(url));
    }
    let via = match &a.provenance {
        Some(Provenance::Tty(_)) => "at a terminal".to_string(),
        Some(Provenance::UserPrompt(p)) => format!("by owner prompt in session {}", short(&p.session_id)),
        Some(Provenance::CockpitKey(_)) => "by a legacy terminal key".to_string(),
        Some(Provenance::App(_)) => "in the desktop app".to_string(),
        Some(_) => "with a provenance".to_string(),
        None => "WITHOUT provenance: ignored".to_string(),
    };
    format!("{} {what} {via}", ts.format("%Y-%m-%d %H:%M UTC"))
}

/// RUL002: every owner act in the ledger, with its provenance, and every orchestrator registration (R-OWN-02:
/// owner acts exist only with provenance). An `owner.act` line without one is no act: every reader ignores it,
/// and its presence means something other than caster wrote to the ledger.
pub(crate) fn owner_acts(ctx: &Ctx, _: &Shared) -> CheckResult {
    let Some(p) = &ctx.project else {
        return skip("no project ledger here (see CFG001)");
    };
    let lines = match owner_lines(&p.ops_dir) {
        Ok(l) => l,
        Err(e) => {
            return warn(
                "the ledger cannot be read",
                vec![site::brief_error(&e)],
                "caster config paths",
            );
        }
    };
    let mut acts = 0usize;
    let mut forged: Vec<String> = Vec::new();
    let mut listed: Vec<String> = Vec::new();
    let mut registrations = 0usize;
    for l in &lines {
        match &l.event {
            Event::OwnerAct(a) => {
                let line = act_line(l.ts, a);
                if a.provenance.is_none() {
                    forged.push(line.clone());
                } else {
                    acts += 1;
                }
                listed.push(line);
            }
            Event::SessionRole(r) if r.role == Role::Orchestrator => {
                registrations += 1;
                let via = match r.via {
                    RoleVia::UserPrompt => "an owner prompt",
                    _ => "the up token",
                };
                listed.push(format!(
                    "{} session {} became the orchestrator by {via}",
                    l.ts.format("%Y-%m-%d %H:%M UTC"),
                    short(&r.session_id)
                ));
            }
            _ => {}
        }
    }
    if !forged.is_empty() {
        return warn(
            format!(
                "{} owner.act line(s) carry no provenance: they are not owner acts, and caster never writes such a line",
                forged.len()
            ),
            super::capped(forged, ACTS_SHOWN),
            "caster owner state",
        );
    }
    if listed.is_empty() {
        return pass("no owner act or orchestrator registration recorded yet");
    }
    let earlier = listed.len().saturating_sub(ACTS_SHOWN);
    let mut r = pass(format!(
        "{acts} owner act(s), each with its provenance; {registrations} orchestrator registration(s)"
    ));
    r.evidence = listed.into_iter().skip(earlier).collect();
    if earlier > 0 {
        r.evidence.insert(0, format!("... {earlier} earlier line(s) not shown"));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_act_lines_show_the_provenance_not_the_text() {
        let mut a = OwnerAct::default();
        a.act = caster_contracts::ledger::ActKind::Answer;
        a.question = Some(3);
        a.answer = Some("the private plan".into());
        let mut p = caster_contracts::ledger::UserPromptProvenance::default();
        p.session_id = "abcdef0123456789".into();
        a.provenance = Some(Provenance::UserPrompt(p));
        let line = act_line(caster_op::fakes::epoch(), &a);
        assert!(
            line.ends_with("answer Q3 by owner prompt in session abcdef01"),
            "{line}"
        );
        assert!(!line.contains("private plan"), "{line}");
        a.provenance = Some(Provenance::App(caster_contracts::ledger::AppProvenance::default()));
        let line = act_line(caster_op::fakes::epoch(), &a);
        assert!(line.ends_with("answer Q3 in the desktop app"), "{line}");
        a.provenance = None;
        assert!(act_line(caster_op::fakes::epoch(), &a).ends_with("WITHOUT provenance: ignored"));
    }

    #[test]
    fn doctor_embedded_rules_parse_with_strengths() {
        let f = rules_file();
        assert!(f.rule.len() >= 25, "{} rules", f.rule.len());
        let scope = f.get("R-SCOPE-01").expect("R-SCOPE-01 is a rule");
        assert_eq!(scope.strength, Strength::Hard);
    }

    #[test]
    fn doctor_enforcer_activity_follows_the_mechanism() {
        let a = Active {
            hooks: false,
            git: vec!["pre-commit".into()],
        };
        assert!(!a.has("hook:pre-tool-use"));
        assert!(a.has("git:pre-commit"));
        assert!(!a.has("git:pre-push"));
        assert!(a.has("cli:push") && a.has("xtask:capabilities") && a.has("discipline") && a.has("sandbox:guard"));
        assert_eq!(a.missing("hook:user-prompt"), Some("hooks"));
        assert_eq!(a.missing("git:pre-push"), Some("git"));
        assert_eq!(a.missing("cli:doctor"), None);
    }
}
