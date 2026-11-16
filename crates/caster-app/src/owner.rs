//! The owner check (docs/design/app.md §4.1): whether this app may record owner acts. D1a computes and shows it;
//! no command of D1a writes anything, and D5a enforces it for every act.
//!
//! The conditions: no agent or executor marker in the environment, no agent host among the ancestors, not
//! confined (a sandbox, or a working directory under an executor clone), the `caster` CLI beside the app or on
//! PATH at the app's major.minor when present, and the launch proof of [`crate::launch`]. Each failed condition
//! adds one fixed reason.

use crate::ipc::types::OwnerCheck;
use crate::launch::LaunchProof;
use crate::version::same_major_minor;
use caster_contracts::config::UserConfig;
use caster_op::{Capabilities, EnvFacts};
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
    /// The facts of this process: markers from `env`, confinement as `Capabilities::compute` sees it for `cwd`,
    /// the ancestor walk (always run for the app: it has no terminal to gate it), and the given CLI version and
    /// launch proof.
    pub fn gather(
        env: &EnvFacts,
        cwd: &Path,
        user: &UserConfig,
        cli_version: Option<String>,
        launch: LaunchProof,
    ) -> Self {
        // `compute` grants `read_claude_data` exactly when the process is not confined.
        let confined = !Capabilities::compute(env, cwd, user).read_claude_data;
        Self {
            agent_markers: env.agent_markers.clone(),
            agent_ancestor: caster_io::proc::agent_ancestor(),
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
