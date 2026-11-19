//! The owner check (docs/design/app.md §4.1): whether this app may record owner acts. It is computed at start and
//! shown, and [`act_refusal`] evaluates it again before every act (the environment cannot change, but the CLI's
//! version and a project's config can).
//!
//! The conditions: no agent or executor marker in the environment, no agent host among the ancestors (the walk
//! always runs for the app: it has no terminal to gate it), not confined (a sandbox, or a working directory under an
//! executor clone), the `caster` CLI beside the app or on PATH at the app's major.minor when present, and the launch
//! proof of [`crate::launch`]. Before an act, also `Capabilities::compute_desktop` on the act's own context and the
//! project's config loaded (not "universal rules only"). Each failed condition adds one fixed reason.

use crate::ipc::types::OwnerCheck;
use crate::launch::LaunchProof;
use crate::version::same_major_minor;
use caster_contracts::config::UserConfig;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Capabilities, ConfigSource, Ctx, EnvFacts};
use std::path::Path;

/// The facts the check reads, gathered once at start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerFacts {
    pub agent_markers: Vec<String>,
    pub agent_ancestor: Option<String>,
    pub confined: bool,
    pub app_version: String,
    /// The CLI's version, when a CLI was found and answered.
    pub cli_version: Option<String>,
    pub launch: LaunchProof,
}

impl OwnerFacts {
    /// The facts of this process: markers and the ancestor walk's answer from `env` (the app runs the walk once at
    /// start, `EnvFacts::with_ancestry`), confinement as `Capabilities::compute_desktop` sees it for `cwd`, and the
    /// given CLI version and launch proof.
    pub fn gather(
        env: &EnvFacts,
        cwd: &Path,
        user: &UserConfig,
        cli_version: Option<String>,
        launch: LaunchProof,
    ) -> Self {
        // `compute_desktop` grants `read_claude_data` exactly when the process is not confined.
        let confined = !Capabilities::compute_desktop(env, cwd, user).read_claude_data;
        Self {
            agent_markers: env.agent_markers.clone(),
            agent_ancestor: env.agent_ancestor.clone(),
            confined,
            app_version: crate::version::APP_VERSION.to_string(),
            cli_version,
            launch,
        }
    }
}

/// The check: `acts` when no condition failed, else one reason per failed condition.
pub fn check(f: &OwnerFacts) -> OwnerCheck {
    let mut reasons = Vec::new();
    if !f.agent_markers.is_empty() {
        reasons.push(format!(
            "agent markers in the environment: {}",
            f.agent_markers.join(", ")
        ));
    }
    if let Some(host) = &f.agent_ancestor {
        reasons.push(format!("an agent host among the app's ancestors: {host}"));
    }
    if f.confined {
        reasons.push("confined: a sandbox or an executor clone".to_string());
    }
    if let Some(cli) = &f.cli_version
        && !same_major_minor(&f.app_version, cli)
    {
        reasons.push(format!(
            "the caster CLI is {cli} and the app is {}: their major.minor must match",
            f.app_version
        ));
    }
    if let Some(r) = f.launch.reason() {
        reasons.push(r.to_string());
    }
    OwnerCheck {
        acts: reasons.is_empty(),
        reasons,
        launch: f.launch.word().to_string(),
    }
}

/// Why an act may not run on `ctx` (a context of the app's surface for the act's project), or `None`: the start
/// check of `facts` (with a fresh CLI version), `Capabilities::compute_desktop` on the context, and the project's
/// config loaded. Every act command refuses with [`refused`] when this says why.
pub fn act_refusal(facts: &OwnerFacts, ctx: &Ctx) -> Option<String> {
    let mut reasons = check(facts).reasons;
    if !Capabilities::compute_desktop(&ctx.env, &ctx.cwd, &ctx.user).owner_act && reasons.is_empty() {
        // The banner sentence names the reasons between a fixed head and tail; the reasons alone go into the list.
        let why = caster_op::desktop_refusal(&ctx.env, &ctx.cwd, &ctx.user).map(|t| {
            let t = t.strip_prefix("Owner acts are off in this app: ").unwrap_or(&t);
            t.strip_suffix(". It shows the project read-only.")
                .unwrap_or(t)
                .to_string()
        });
        reasons.push(why.unwrap_or_else(|| "the desktop owner check refused".to_string()));
    }
    let config_loaded = ctx.project_error.is_none()
        && ctx
            .project
            .as_ref()
            .is_some_and(|p| !matches!(p.config_source, ConfigSource::Defaults));
    if !config_loaded {
        reasons.push("the project's config did not load (universal rules only)".to_string());
    }
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

/// The owner check for a folder that is not a project yet: every condition of [`act_refusal`] except a loaded
/// project config, with `folder` as the working directory of the desktop capability check.
pub fn setup_refusal(
    facts: &OwnerFacts,
    env: &caster_op::EnvFacts,
    folder: &Path,
    user: &UserConfig,
) -> Option<String> {
    let mut reasons = check(facts).reasons;
    if !Capabilities::compute_desktop(env, folder, user).owner_act && reasons.is_empty() {
        let why = caster_op::desktop_refusal(env, folder, user).map(|t| {
            let t = t.strip_prefix("Owner acts are off in this app: ").unwrap_or(&t);
            t.strip_suffix(". It shows the project read-only.")
                .unwrap_or(t)
                .to_string()
        });
        reasons.push(why.unwrap_or_else(|| "the desktop owner check refused".to_string()));
    }
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

/// The refusal of an act: `OWNER_ONLY` with the reasons.
pub fn refused(reasons: &str) -> CasterError {
    CasterError::new(
        ErrorCode::OwnerOnly,
        format!("owner acts are off in this app: {reasons}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> OwnerFacts {
        OwnerFacts {
            agent_markers: Vec::new(),
            agent_ancestor: None,
            confined: false,
            app_version: "0.1.0".into(),
            cli_version: Some("0.1.3".into()),
            launch: LaunchProof::Caster { owner: true },
        }
    }

    #[test]
    fn owner_check_names_every_failed_condition() {
        let ok = check(&facts());
        assert!(ok.acts && ok.reasons.is_empty(), "{ok:?}");
        assert_eq!(ok.launch, "caster app");

        let mut f = facts();
        f.agent_markers = vec!["CLAUDECODE".into()];
        f.agent_ancestor = Some("claude".into());
        f.confined = true;
        f.cli_version = Some("0.2.0".into());
        f.launch = LaunchProof::None(crate::launch::OUTSIDE);
        let c = check(&f);
        assert!(!c.acts);
        assert_eq!(c.reasons.len(), 5, "{:?}", c.reasons);
        assert!(c.reasons[0].contains("CLAUDECODE"));
        assert_eq!(c.launch, "other");

        let mut f = facts();
        f.cli_version = None;
        f.launch = LaunchProof::Explorer;
        assert!(check(&f).acts, "no CLI found is no skew; Explorer is a launch proof");
    }
}
