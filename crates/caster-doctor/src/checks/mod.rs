//! The doctor checks of this crate: every family of architecture §8.3 except EXE.
//!
//! A check is a function from the context to one [`CheckResult`]: its ID, a status (the severity when it does
//! not pass), a message, evidence lines and a fix command. Checks share the [`Machine`] facts and a short-lived
//! memo of the installed plugins, so one doctor run asks Claude Code for its plugin list once.

mod bin;
mod cfg;
mod facts;
mod git;
mod plugin;
mod repo;
mod rules;

pub(crate) use cfg::lint_files;
pub(crate) use plugin::binary_plugin_tree;
pub use rules::rule_statuses;

use crate::site;
use caster_contracts::CasterError;
use caster_contracts::adopt::{CheckResult, CheckStatus, PluginInfo};
use caster_op::{Ctx, DoctorCheck};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Facts about this machine that the checks look up, given instead for tests. `None` looks the fact up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Machine {
    /// `<data_local_dir>/caster`, where `caster setup` materialises the plugin.
    pub data_dir: Option<PathBuf>,
    /// The running `caster` executable.
    pub exe: Option<PathBuf>,
    /// Whether the Windows checks apply (and executables need a Windows extension).
    pub windows: Option<bool>,
}

impl Machine {
    pub(crate) fn data_dir(&self) -> Option<PathBuf> {
        self.data_dir.clone().or_else(site::default_data_dir)
    }

    pub(crate) fn exe(&self) -> Option<PathBuf> {
        self.exe.clone().or_else(|| std::env::current_exe().ok())
    }

    pub(crate) fn windows(&self) -> bool {
        self.windows.unwrap_or(cfg!(windows))
    }
}

/// How long a plugin list stays fresh: one doctor run, not a long-lived MCP server's lifetime.
const PLUGIN_MEMO: Duration = Duration::from_secs(10);

/// A remembered plugin list: the provider it came from (by address), when, and the answer.
type PluginMemo = (usize, Instant, Result<Vec<PluginInfo>, CasterError>);

/// What the checks of one [`all`] call share.
pub(crate) struct Shared {
    pub machine: Machine,
    plugins: Mutex<Option<PluginMemo>>,
}

impl Shared {
    pub(crate) fn new(machine: Machine) -> Self {
        Self {
            machine,
            plugins: Mutex::new(None),
        }
    }

    /// The installed plugins, asked of `ctx.providers.plugins` at most once per [`PLUGIN_MEMO`] and provider.
    pub(crate) fn installed(&self, ctx: &Ctx) -> Result<Vec<PluginInfo>, CasterError> {
        let key = Arc::as_ptr(&ctx.providers.plugins) as *const () as usize;
        let mut memo = self.plugins.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((k, at, answer)) = memo.as_ref()
            && *k == key
            && at.elapsed() < PLUGIN_MEMO
        {
            return answer.clone();
        }
        let answer = ctx.providers.plugins.installed();
        *memo = Some((key, Instant::now(), answer.clone()));
        answer
    }

    /// The caster plugin as Claude Code lists it: `Ok(None)` when it is not installed, `Err` when the list could
    /// not be read (no Claude Code CLI, or Claude Code data is not readable here).
    pub(crate) fn caster_plugin(&self, ctx: &Ctx) -> Result<Option<PluginInfo>, CasterError> {
        if !ctx.caps.read_claude_data {
            return Err(CasterError::new(
                caster_contracts::ErrorCode::CapabilityDenied,
                "Claude Code data is not readable here (sandbox)",
            ));
        }
        let list = self.installed(ctx)?;
        let mut found: Vec<PluginInfo> = list.into_iter().filter(|p| p.name == PLUGIN_NAME).collect();
        // An enabled install wins over a disabled one in another scope.
        found.sort_by_key(|p| !p.enabled);
        Ok(found.into_iter().next())
    }
}

/// The plugin's name in Claude Code.
pub(crate) const PLUGIN_NAME: &str = "caster";

/// One check: an ID, its family and the function that runs it.
struct Check {
    id: &'static str,
    family: &'static str,
    run: fn(&Ctx, &Shared) -> CheckResult,
    shared: Arc<Shared>,
}

impl DoctorCheck for Check {
    fn id(&self) -> &'static str {
        self.id
    }

    fn family(&self) -> &'static str {
        self.family
    }

    fn run(&self, ctx: &Ctx) -> CheckResult {
        let mut r = (self.run)(ctx, &self.shared);
        r.id = self.id.to_string();
        r.family = self.family.to_string();
        r
    }
}

type CheckFn = fn(&Ctx, &Shared) -> CheckResult;

/// Every check of this crate, in family order: (ID, family, function).
const TABLE: &[(&str, &str, CheckFn)] = &[
    ("CFG001", "CFG", cfg::cfg001),
    ("CFG002", "CFG", cfg::cfg002),
    ("CFG003", "CFG", cfg::cfg003),
    ("CFG004", "CFG", cfg::cfg004),
    ("CFG005", "CFG", cfg::cfg005),
    ("CFG006", "CFG", cfg::cfg006),
    ("CFG007", "CFG", cfg::cfg007),
    ("CFG008", "CFG", cfg::cfg008),
    ("CFG009", "CFG", cfg::cfg009),
    ("CFG010", "CFG", cfg::cfg010),
    ("CFG011", "CFG", cfg::cfg011),
    ("CFG012", "CFG", cfg::cfg012),
    ("CFG013", "CFG", cfg::cfg013),
    ("CFG014", "CFG", cfg::cfg014),
    ("CFG015", "CFG", cfg::cfg015),
    ("CFG016", "CFG", cfg::cfg016),
    ("CFG017", "CFG", cfg::cfg017),
    ("CFG020", "CFG", cfg::cfg020),
    ("CFG030", "CFG", cfg::cfg030),
    ("CFG031", "CFG", cfg::cfg031),
    ("CFG032", "CFG", cfg::cfg032),
    ("CFG033", "CFG", cfg::cfg033),
    ("CFG034", "CFG", cfg::cfg034),
    ("CFG035", "CFG", cfg::cfg035),
    ("GIT001", "GIT", git::hooks_path),
    ("GIT002", "GIT", git::hook_files),
    ("GIT003", "GIT", git::hooks_current),
    ("GIT004", "GIT", git::hook_managers),
    ("GIT005", "GIT", git::lfs_delegates),
    ("GIT006", "GIT", git::private_origin),
    ("PLG001", "PLG", plugin::installed),
    ("PLG002", "PLG", plugin::version),
    ("MCP001", "MCP", plugin::mcp_command),
    ("HK001", "HK", plugin::hook_commands),
    ("AGT001", "AGT", plugin::validates),
    ("AGT002", "AGT", plugin::agent_types),
    ("AGT003", "AGT", repo::vendored_binaries),
    ("WT001", "WT", repo::prunable_worktrees),
    ("WT002", "WT", repo::merged_lane_worktrees),
    ("WT003", "WT", repo::build_caches),
    ("WIN001", "WIN", repo::path_length),
    ("WIN002", "WIN", repo::long_paths),
    ("DEC001", "DEC", repo::decisions_append_only),
    ("CTX001", "CTX", repo::memory_size),
    ("CTX002", "CTX", repo::context_guard),
    ("RUL001", "RUL", rules::rules_live),
    ("RUL002", "RUL", rules::owner_acts),
    ("FCT001", "FCT", facts::unverified_facts),
    ("BIN001", "BIN", bin::shadowed),
];

/// The IDs of every check of this crate, in order.
pub const CHECK_IDS: &[&str] = &[
    "CFG001", "CFG002", "CFG003", "CFG004", "CFG005", "CFG006", "CFG007", "CFG008", "CFG009", "CFG010", "CFG011",
    "CFG012", "CFG013", "CFG014", "CFG015", "CFG016", "CFG017", "CFG020", "CFG030", "CFG031", "CFG032", "CFG033",
    "CFG034", "CFG035", "GIT001", "GIT002", "GIT003", "GIT004", "GIT005", "GIT006", "PLG001", "PLG002", "MCP001",
    "HK001", "AGT001", "AGT002", "AGT003", "WT001", "WT002", "WT003", "WIN001", "WIN002", "DEC001", "CTX001", "CTX002",
    "RUL001", "RUL002", "FCT001", "BIN001",
];

/// Every check of this crate, sharing one [`Shared`].
pub(crate) fn all(machine: Machine) -> Vec<Box<dyn DoctorCheck>> {
    let shared = Arc::new(Shared::new(machine));
    TABLE
        .iter()
        .map(|(id, family, run)| {
            Box::new(Check {
                id,
                family,
                run: *run,
                shared: shared.clone(),
            }) as Box<dyn DoctorCheck>
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Results.

/// A result under construction. The ID and family are filled in by the check wrapper.
pub(crate) fn outcome(status: CheckStatus, message: impl Into<String>) -> CheckResult {
    CheckResult::new("", "", status, message)
}

pub(crate) fn pass(message: impl Into<String>) -> CheckResult {
    outcome(CheckStatus::Pass, message)
}

pub(crate) fn skip(message: impl Into<String>) -> CheckResult {
    outcome(CheckStatus::Skip, message)
}

pub(crate) fn warn(message: impl Into<String>, evidence: Vec<String>, fix: impl Into<String>) -> CheckResult {
    with(outcome(CheckStatus::Warn, message), evidence, fix)
}

pub(crate) fn fail(message: impl Into<String>, evidence: Vec<String>, fix: impl Into<String>) -> CheckResult {
    with(outcome(CheckStatus::Fail, message), evidence, fix)
}

fn with(mut r: CheckResult, evidence: Vec<String>, fix: impl Into<String>) -> CheckResult {
    r.evidence = evidence;
    let fix = fix.into();
    r.fix = (!fix.trim().is_empty()).then_some(fix);
    r
}

/// At most `n` evidence lines, with a final line counting the rest.
pub(crate) fn capped(mut lines: Vec<String>, n: usize) -> Vec<String> {
    if lines.len() > n {
        let more = lines.len() - n;
        lines.truncate(n);
        lines.push(format!("... and {more} more"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_check_table_matches_the_id_list() {
        let ids: Vec<&str> = TABLE.iter().map(|(id, _, _)| *id).collect();
        assert_eq!(ids, CHECK_IDS);
        for (id, family, _) in TABLE {
            assert!(id.starts_with(family), "{id} is not in family {family}");
        }
        let mut sorted = ids.clone();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "a check ID is listed twice");
    }

    #[test]
    fn doctor_capped_counts_the_rest() {
        let lines: Vec<String> = (0..5).map(|i| i.to_string()).collect();
        assert_eq!(capped(lines.clone(), 10), lines);
        assert_eq!(capped(lines, 2), vec!["0", "1", "... and 3 more"]);
    }
}
