//! Environment facts and capabilities (architecture §2, §7.2).
//!
//! [`EnvFacts::detect`] is the one place outside the `caster` lib, xtask and the testkit that reads the process
//! environment. Tests never touch it: they build [`EnvFacts::from_vars`].

use caster_contracts::config::UserConfig;
use caster_contracts::ledger::Role;
use caster_contracts::{CasterError, ErrorCode};
use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::path::{Component, Path, PathBuf};

/// Variables that mark an agent's, a sandbox's or the engine's environment. Any of them, set to any value, removes
/// `owner_act` (architecture §7.2): `CASTER_ENGINE` is set on the engine process and everything it runs, so no
/// owner act is ever made from inside the engine (docs/design/engine.md §5).
pub const AGENT_MARKERS: &[&str] = &["CLAUDECODE", "CASTER_AGENT_SHELL", "CASTER_SANDBOX", "CASTER_ENGINE"];

/// Variables that sandboxed CLIs set. They confine the environment like `CASTER_SANDBOX` does.
/// `CODEX_SANDBOX_NETWORK_DISABLED` signals a no-network policy rather than a full sandbox; it still counts as a
/// marker on purpose, so confinement fails closed.
pub const EXECUTOR_MARKERS: &[&str] = &["CODEX_SANDBOX", "CODEX_SANDBOX_NETWORK_DISABLED"];

/// The variables of an engine step's session (docs/design/engine.md §5): the engine sets them on each step it spawns
/// and never takes them into its own environment.
pub const STEP_MARKERS: &[&str] = &["CASTER_ENGINE_STEP", "CASTER_STEP_TOKEN"];

/// The variable that names an agent's role, which the engine sets on each step it spawns: a role other than the
/// orchestrator's marks the environment as an agent's to [`EnvFacts::agent_writer`] (and to `caster push`).
pub const ROLE_VAR: &str = "CASTER_ROLE";

/// Every variable whose presence or value marks an agent's environment to an owner act or a writer:
/// [`AGENT_MARKERS`], [`EXECUTOR_MARKERS`], [`STEP_MARKERS`] and [`ROLE_VAR`]. The hooks' policy refuses an agent's
/// command that removes or sets one, or that starts a program without them (SEC.c2), because these checks read the
/// environment the program gets.
pub fn marker_vars() -> Vec<&'static str> {
    AGENT_MARKERS
        .iter()
        .chain(EXECUTOR_MARKERS)
        .chain(STEP_MARKERS)
        .copied()
        .chain([ROLE_VAR])
        .collect()
}

/// The process environment, captured once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EnvFacts {
    /// Every variable, with names and values decoded lossily. The only environment access (§2).
    pub vars: BTreeMap<String, String>,
    /// The agent and executor markers present, by name, in the order of [`AGENT_MARKERS`] then
    /// [`EXECUTOR_MARKERS`].
    pub agent_markers: Vec<String>,
    pub stdin_tty: bool,
    pub stdout_tty: bool,
    /// `CASTER_SANDBOX` or an executor marker is present.
    pub sandbox: bool,
    /// `digest` in a sandbox, else the role `CASTER_ROLE` names. A hint only: it registers nothing (§10.4).
    pub role_hint: Option<Role>,
    /// An agent host (`claude`, `codex` ...) found among the process's ancestors, which removes `owner_act` like
    /// a marker does. The `caster` lib fills it when an owner act is otherwise possible; tests set it.
    pub agent_ancestor: Option<String>,
    /// The ancestor walk ran, so `agent_ancestor` is its answer rather than "not looked". The desktop owner check
    /// ([`Capabilities::compute_desktop`]) requires it in place of a terminal (app.md §4.1); set it with
    /// [`EnvFacts::with_ancestry`].
    pub ancestry_checked: bool,
}

impl EnvFacts {
    /// Captures the process environment and whether stdin and stdout are terminals.
    pub fn detect() -> Self {
        let vars = std::env::vars_os()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
            .collect();
        Self::from_vars(vars, std::io::stdin().is_terminal(), std::io::stdout().is_terminal())
    }

    /// Facts from explicit variables, for tests and for hook inputs.
    pub fn from_vars(vars: BTreeMap<String, String>, stdin_tty: bool, stdout_tty: bool) -> Self {
        let mut facts = Self {
            vars,
            stdin_tty,
            stdout_tty,
            ..Self::default()
        };
        facts.agent_markers = AGENT_MARKERS
            .iter()
            .chain(EXECUTOR_MARKERS)
            .filter(|k| facts.get(k).is_some())
            .map(|k| (*k).to_string())
            .collect();
        facts.sandbox =
            facts.get("CASTER_SANDBOX").is_some() || EXECUTOR_MARKERS.iter().any(|k| facts.get(k).is_some());
        facts.role_hint = if facts.sandbox {
            Some(Role::Digest)
        } else {
            facts.get(ROLE_VAR).and_then(|r| Role::from_name(r.trim()))
        };
        facts
    }

    /// Records the answer of the ancestor walk (`caster_io::proc::agent_ancestor`): the agent host found, or
    /// `None` when the chain holds none. Marks the walk as run.
    pub fn with_ancestry(mut self, agent_ancestor: Option<String>) -> Self {
        self.agent_ancestor = agent_ancestor;
        self.ancestry_checked = true;
        self
    }

    /// What marks this environment as an agent's that records no review, decision, plan or lane report itself
    /// (docs/design/engine.md §5, E3), by name: an engine step's variable ([`STEP_MARKERS`], set to any value), a
    /// sandbox or executor marker, or a role other than the orchestrator's in `CASTER_ROLE`. `None` for the owner's
    /// shell, the orchestrator's session and the engine: the orchestrator's Claude Code markers (`CLAUDECODE`,
    /// `CASTER_AGENT_SHELL`) stay allowed, since the 0.1 flow records reviews and decisions there and the hooks keep
    /// its subagents from those commands; the engine (`CASTER_ENGINE`) applies its steps' outputs in its own process.
    pub fn agent_writer(&self) -> Option<String> {
        if let Some(k) = self.engine_step_marker() {
            return Some(k.to_string());
        }
        if self.sandbox {
            let marker = self
                .agent_markers
                .iter()
                .find(|m| m.as_str() == "CASTER_SANDBOX" || EXECUTOR_MARKERS.contains(&m.as_str()))
                .cloned();
            return Some(marker.unwrap_or_else(|| "CASTER_SANDBOX".to_string()));
        }
        match self.role_hint {
            Some(Role::Orchestrator | Role::Owner | Role::Interactive) => None,
            Some(role) => Some(format!("CASTER_ROLE={}", role.as_str())),
            // A name that is no known role (`executor`, a typo) fails closed: only the three non-agent roles
            // and an absent or blank variable leave the writer unmarked.
            None => self
                .get(ROLE_VAR)
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(|r| format!("CASTER_ROLE={r}")),
        }
    }

    /// The engine step's variable set in this environment ([`STEP_MARKERS`], any value, even an empty one), by name;
    /// `None` outside an engine step's session. The engine never carries one: `engine start` drops both.
    pub fn engine_step_marker(&self) -> Option<&'static str> {
        STEP_MARKERS.iter().copied().find(|k| self.get(k).is_some())
    }

    /// A variable's value. Names compare case-insensitively on Windows, as the OS does.
    pub fn get(&self, k: &str) -> Option<&str> {
        if let Some(v) = self.vars.get(k) {
            return Some(v);
        }
        if cfg!(windows) {
            return self
                .vars
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(k))
                .map(|(_, v)| v.as_str());
        }
        None
    }

    /// The user's home directory: `HOME`, else `USERPROFILE`.
    pub fn home(&self) -> Option<PathBuf> {
        ["HOME", "USERPROFILE"]
            .iter()
            .filter_map(|k| self.get(k))
            .find(|v| !v.trim().is_empty())
            .map(PathBuf::from)
    }
}

/// A capability an op may require.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Capability {
    /// Read Claude Code data (sessions, transcripts, quota).
    ReadClaudeData,
    /// Act for the owner.
    OwnerAct,
    /// Use the network.
    Network,
    /// Write outside the repository and the ops dir: the user config, the plugin.
    WriteMachine,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::ReadClaudeData => "read_claude_data",
            Capability::OwnerAct => "owner_act",
            Capability::Network => "network",
            Capability::WriteMachine => "write_machine",
        }
    }
}

/// What this invocation may do. The default grants nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Capabilities {
    pub read_claude_data: bool,
    pub owner_act: bool,
    pub network: bool,
    pub write_machine: bool,
}

impl Capabilities {
    /// Every capability, for tests that exercise an op's body rather than the wrappers.
    pub fn all() -> Self {
        Self {
            read_claude_data: true,
            owner_act: true,
            network: true,
            write_machine: true,
        }
    }

    /// The capabilities of architecture §7.2:
    ///
    /// - in a sandbox, nothing but plain reads;
    /// - `owner_act` also needs no agent marker, no agent host among the ancestors, and a terminal on both stdin
    ///   and stdout.
    pub fn compute(env: &EnvFacts, cwd: &Path, user: &UserConfig) -> Self {
        let mut caps = Self::unconfined_or_none(env, cwd, user);
        caps.owner_act = caps.owner_act
            && env.agent_markers.is_empty()
            && env.agent_ancestor.is_none()
            && env.stdin_tty
            && env.stdout_tty;
        caps
    }

    /// The capabilities of the desktop app (app.md §4.1): the same as [`Capabilities::compute`] for every
    /// capability, except that `owner_act` needs the ancestor walk to have run ([`EnvFacts::ancestry_checked`])
    /// instead of a terminal on stdin and stdout, which a GUI process never has. No agent marker, no agent host
    /// among the ancestors and no confinement are required as before. [`desktop_refusal`] says why it is off.
    pub fn compute_desktop(env: &EnvFacts, cwd: &Path, user: &UserConfig) -> Self {
        let mut caps = Self::unconfined_or_none(env, cwd, user);
        caps.owner_act =
            caps.owner_act && env.agent_markers.is_empty() && env.agent_ancestor.is_none() && env.ancestry_checked;
        caps
    }

    /// Every capability, or none at all in a sandbox.
    fn unconfined_or_none(env: &EnvFacts, cwd: &Path, user: &UserConfig) -> Self {
        if confinement(env, cwd, user).is_some() {
            Self::default()
        } else {
            Self::all()
        }
    }

    pub fn has(&self, c: Capability) -> bool {
        match c {
            Capability::ReadClaudeData => self.read_claude_data,
            Capability::OwnerAct => self.owner_act,
            Capability::Network => self.network,
            Capability::WriteMachine => self.write_machine,
        }
    }

    /// `OWNER_ONLY` for a missing owner capability, `CAPABILITY_DENIED` for the others.
    pub fn require(&self, c: Capability) -> Result<(), CasterError> {
        if self.has(c) {
            return Ok(());
        }
        Err(match c {
            Capability::OwnerAct => CasterError::new(
                ErrorCode::OwnerOnly,
                "an owner act: the owner runs it in their own terminal, with no agent marker in the environment",
            ),
            other => CasterError::new(
                ErrorCode::CapabilityDenied,
                format!("capability {} is not available here (sandbox)", other.as_str()),
            ),
        })
    }
}

/// What confines an invocation to plain reads: a sandbox.
fn confinement(env: &EnvFacts, _cwd: &Path, _user: &UserConfig) -> Option<&'static str> {
    env.sandbox.then_some("it runs in a sandbox")
}

/// Refuses `what`, an op that writes review, decision, plan or lane-report state, in an agent's environment
/// ([`EnvFacts::agent_writer`]): `POLICY_DENIED`. The engine applies its steps' outputs in its own process, and the
/// orchestrator records the rest; an engine step or a confined agent never does it from its shell or its MCP server.
pub fn refuse_agent_writer(env: &EnvFacts, what: &str) -> Result<(), CasterError> {
    match env.agent_writer() {
        None => Ok(()),
        Some(marker) => Err(CasterError::new(
            ErrorCode::PolicyDenied,
            format!(
                "{what} is not an agent's to run ({marker} is set): the engine applies its steps' outputs itself, and \
                 the orchestrator records the rest"
            ),
        )),
    }
}

/// Refuses `what`, a merge op (`merge stage`, `merge finish`, `merge abort`), in an engine step's session
/// ([`EnvFacts::engine_step_marker`]): `POLICY_DENIED`. The engine stages, finishes and aborts its merges in its own
/// process, which carries no step variable, so no step agent needs them; only the step variables count, so the 0.1
/// flow's merger subagent and the orchestrator keep these ops.
pub fn refuse_engine_step(env: &EnvFacts, what: &str) -> Result<(), CasterError> {
    match env.engine_step_marker() {
        None => Ok(()),
        Some(marker) => Err(CasterError::new(
            ErrorCode::PolicyDenied,
            format!("{what} is not an engine step's to run ({marker} is set): the engine runs its merges itself"),
        )),
    }
}

/// Why the desktop app may not record owner acts here, as one banner sentence (app.md §4.1), or `None` when
/// [`Capabilities::compute_desktop`] grants `owner_act`. Every reason that holds is named, in a fixed order; the
/// text holds marker and program names only, never a variable's value.
pub fn desktop_refusal(env: &EnvFacts, cwd: &Path, user: &UserConfig) -> Option<String> {
    let mut reasons: Vec<String> = Vec::new();
    if !env.agent_markers.is_empty() {
        reasons.push(format!(
            "an agent or executor marker is set in its environment ({})",
            env.agent_markers.join(", ")
        ));
    }
    if let Some(why) = confinement(env, cwd, user) {
        reasons.push(why.to_string());
    }
    if let Some(host) = &env.agent_ancestor {
        reasons.push(format!("an agent host ({host}) is among its ancestors"));
    } else if !env.ancestry_checked {
        reasons.push("its ancestors were not checked for an agent host".to_string());
    }
    if reasons.is_empty() {
        return None;
    }
    Some(format!(
        "Owner acts are off in this app: {}. It shows the project read-only.",
        reasons.join("; ")
    ))
}

/// An absolute path from a configured one (a project repo): `~` and `~/x` expand against `home`; an empty or
/// relative path, or `~` without a home, gives `None`. The caller trims.
pub fn expand_home(raw: &str, home: Option<&Path>) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    let path = if raw == "~" {
        home?.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        home?.join(rest)
    } else {
        PathBuf::from(raw)
    };
    path.is_absolute().then_some(path)
}

/// Whether `path` and `other` name the same directory, compared as [`is_within`] compares.
pub fn same_path(path: &Path, other: &Path) -> bool {
    let (a, b) = (comparable(path), comparable(other));
    a.components().count() == b.components().count()
        && a.components().zip(b.components()).all(|(x, y)| same_component(x, y))
}

/// Whether `path` is `root` or inside it, comparing canonical forms when they exist and lexically cleaned forms
/// otherwise, case-insensitively on Windows.
pub fn is_within(path: &Path, root: &Path) -> bool {
    let (p, r) = (comparable(path), comparable(root));
    let mut p = p.components();
    for rc in r.components() {
        match p.next() {
            Some(pc) if same_component(pc, rc) => {}
            _ => return false,
        }
    }
    true
}

fn comparable(p: &Path) -> PathBuf {
    let base = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let base = strip_verbatim(&base);
    let mut out = PathBuf::new();
    for c in base.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `\\?\C:\x` to `C:\x`, and `\\?\UNC\server\share` to `\\server\share`.
fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

fn same_component(a: Component<'_>, b: Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str().to_string_lossy().to_lowercase() == b.as_os_str().to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn env_facts_find_agent_and_executor_markers() {
        let f = EnvFacts::from_vars(vars(&[("CLAUDECODE", "1"), ("PATH", "/bin")]), true, true);
        assert_eq!(f.agent_markers, vec!["CLAUDECODE"]);
        assert!(!f.sandbox);

        let f = EnvFacts::from_vars(vars(&[("CODEX_SANDBOX", "seatbelt")]), true, true);
        assert_eq!(f.agent_markers, vec!["CODEX_SANDBOX"]);
        assert!(f.sandbox);
        assert_eq!(f.role_hint, Some(Role::Digest));

        // Any value counts, even an empty one.
        let f = EnvFacts::from_vars(vars(&[("CASTER_AGENT_SHELL", "")]), true, true);
        assert_eq!(f.agent_markers, vec!["CASTER_AGENT_SHELL"]);
    }

    /// SEC.c2: the marker variables the policy keeps an agent from removing are every variable an owner act or a
    /// writer reads to know an agent's environment, each of which alone marks it.
    #[test]
    fn marker_vars_are_every_variable_that_marks_an_agent() {
        let all = marker_vars();
        for k in AGENT_MARKERS.iter().chain(EXECUTOR_MARKERS).chain(STEP_MARKERS) {
            assert!(all.contains(k), "{k}");
            let f = EnvFacts::from_vars(vars(&[(k, "1")]), true, true);
            let marked = !f.agent_markers.is_empty() || f.agent_writer().is_some();
            assert!(marked, "{k} alone marks an agent");
        }
        assert!(all.contains(&ROLE_VAR));
        let f = EnvFacts::from_vars(vars(&[(ROLE_VAR, "lane")]), true, true);
        assert!(f.agent_writer().is_some());
        assert_eq!(
            all.len(),
            AGENT_MARKERS.len() + EXECUTOR_MARKERS.len() + STEP_MARKERS.len() + 1
        );
    }

    /// Engine §5 (E3): an engine step's, a sandbox's or a subagent role's environment records no review, decision,
    /// plan or lane report itself; the owner's shell, the orchestrator's Claude Code session and the engine do.
    #[test]
    fn agent_writer_names_step_sandbox_and_subagent_markers() {
        let writer = |pairs: &[(&str, &str)]| EnvFacts::from_vars(vars(pairs), false, false).agent_writer();
        assert_eq!(writer(&[]), None);
        assert_eq!(writer(&[("CLAUDECODE", "1"), ("CASTER_AGENT_SHELL", "1")]), None);
        assert_eq!(writer(&[("CASTER_ROLE", "orchestrator"), ("CLAUDECODE", "1")]), None);
        assert_eq!(
            writer(&[("CASTER_ENGINE", "1")]),
            None,
            "the engine applies outputs in process"
        );
        assert_eq!(
            writer(&[
                ("CASTER_ENGINE_STEP", "20261121-0004-fix-G1-S1"),
                ("CASTER_ROLE", "fixer")
            ])
            .as_deref(),
            Some("CASTER_ENGINE_STEP")
        );
        assert_eq!(
            writer(&[("CASTER_ENGINE_STEP", "")]).as_deref(),
            Some("CASTER_ENGINE_STEP")
        );
        assert_eq!(
            writer(&[("CASTER_STEP_TOKEN", "n")]).as_deref(),
            Some("CASTER_STEP_TOKEN")
        );
        assert_eq!(writer(&[("CASTER_SANDBOX", "1")]).as_deref(), Some("CASTER_SANDBOX"));
        assert_eq!(
            writer(&[("CODEX_SANDBOX", "seatbelt")]).as_deref(),
            Some("CODEX_SANDBOX")
        );
        assert_eq!(writer(&[("CASTER_ROLE", "lane")]).as_deref(), Some("CASTER_ROLE=lane"));
        assert_eq!(
            writer(&[("CASTER_ROLE", "executor")]).as_deref(),
            Some("CASTER_ROLE=executor"),
            "an unknown role fails closed"
        );
        assert_eq!(writer(&[("CASTER_ROLE", "  ")]), None, "a blank role is no role");
        let env = EnvFacts::from_vars(vars(&[("CASTER_ENGINE_STEP", "s")]), false, false);
        let e = refuse_agent_writer(&env, "review record").unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied);
        assert!(
            e.message
                .starts_with("review record is not an agent's to run (CASTER_ENGINE_STEP is set)"),
            "{e:?}"
        );
        assert!(refuse_agent_writer(&EnvFacts::default(), "review record").is_ok());
    }

    /// Engine §5 (E3): only an engine step's variables refuse a merge op; the 0.1 merger subagent's and the
    /// orchestrator's sessions keep it.
    #[test]
    fn merge_ops_refuse_only_an_engine_steps_variables() {
        let refuse = |pairs: &[(&str, &str)]| {
            refuse_engine_step(&EnvFacts::from_vars(vars(pairs), false, false), "merge finish").map_err(|e| e.message)
        };
        for pairs in [
            &[][..],
            &[
                ("CASTER_ROLE", "merger"),
                ("CLAUDECODE", "1"),
                ("CASTER_AGENT_SHELL", "1"),
            ][..],
            &[("CASTER_ROLE", "orchestrator")][..],
            &[("CASTER_ENGINE", "1")][..],
        ] {
            assert_eq!(refuse(pairs), Ok(()), "{pairs:?}");
        }
        for (pairs, marker) in [
            (
                &[("CASTER_ENGINE_STEP", "20261121-0004-fix-G1-S1")][..],
                "CASTER_ENGINE_STEP",
            ),
            (&[("CASTER_ENGINE_STEP", "")][..], "CASTER_ENGINE_STEP"),
            (&[("CASTER_STEP_TOKEN", "n")][..], "CASTER_STEP_TOKEN"),
        ] {
            let e = refuse_engine_step(&EnvFacts::from_vars(vars(pairs), false, false), "merge finish").unwrap_err();
            assert_eq!(e.code, ErrorCode::PolicyDenied);
            assert!(
                e.message.starts_with(&format!(
                    "merge finish is not an engine step's to run ({marker} is set)"
                )),
                "{e:?}"
            );
        }
    }

    #[test]
    fn env_facts_role_hint_reads_caster_role_outside_a_sandbox() {
        let f = EnvFacts::from_vars(vars(&[("CASTER_ROLE", "orchestrator")]), false, false);
        assert_eq!(f.role_hint, Some(Role::Orchestrator));
        let f = EnvFacts::from_vars(
            vars(&[("CASTER_ROLE", "orchestrator"), ("CASTER_SANDBOX", "1")]),
            false,
            false,
        );
        assert_eq!(f.role_hint, Some(Role::Digest));
        let f = EnvFacts::from_vars(vars(&[("CASTER_ROLE", "nonsense")]), false, false);
        assert_eq!(f.role_hint, None);
    }

    #[test]
    fn capabilities_need_both_terminals_and_no_marker_for_owner_acts() {
        let user = UserConfig::default();
        let cwd = Path::new("/");
        let clean = EnvFacts::from_vars(BTreeMap::new(), true, true);
        assert_eq!(Capabilities::compute(&clean, cwd, &user), Capabilities::all());

        for (stdin, stdout) in [(false, true), (true, false), (false, false)] {
            let e = EnvFacts::from_vars(BTreeMap::new(), stdin, stdout);
            let c = Capabilities::compute(&e, cwd, &user);
            assert!(!c.owner_act);
            assert!(c.network && c.read_claude_data && c.write_machine);
        }

        let agent = EnvFacts::from_vars(vars(&[("CLAUDECODE", "1")]), true, true);
        let c = Capabilities::compute(&agent, cwd, &user);
        assert!(!c.owner_act);
        assert!(c.network);
        assert_eq!(c.require(Capability::OwnerAct).unwrap_err().code, ErrorCode::OwnerOnly);
    }

    #[test]
    fn owner_act_refused_below_an_agent_host_without_markers() {
        // A console an agent's child opened, with the markers stripped and both terminals present.
        let mut e = EnvFacts::from_vars(BTreeMap::new(), true, true);
        e.agent_ancestor = Some("claude".into());
        let c = Capabilities::compute(&e, Path::new("/"), &UserConfig::default());
        assert!(!c.owner_act);
        assert!(c.network && c.read_claude_data && c.write_machine);
    }

    #[test]
    fn capabilities_in_a_sandbox_allow_nothing() {
        let e = EnvFacts::from_vars(vars(&[("CASTER_SANDBOX", "1")]), true, true);
        let c = Capabilities::compute(&e, Path::new("/"), &UserConfig::default());
        assert_eq!(c, Capabilities::default());
        assert_eq!(
            c.require(Capability::Network).unwrap_err().code,
            ErrorCode::CapabilityDenied
        );
    }

    #[test]
    fn configured_paths_expand_home_and_skip_relative_ones() {
        let home = Path::new(if cfg!(windows) {
            r"C:\Users\someone"
        } else {
            "/home/someone"
        });
        assert_eq!(expand_home("~/clones/x", Some(home)), Some(home.join("clones/x")));
        assert_eq!(expand_home("~", Some(home)), Some(home.to_path_buf()));
        assert_eq!(expand_home("~/x", None), None);
        assert_eq!(expand_home("relative/x", Some(home)), None);
        assert_eq!(expand_home("", Some(home)), None);
    }

    #[test]
    fn same_path_ignores_dot_segments_and_separators() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        std::fs::create_dir_all(&a).unwrap();
        assert!(same_path(&a, &a.join("..").join("a")));
        assert!(!same_path(&a, tmp.path()));
        assert!(!same_path(tmp.path(), &a));
        // Paths that do not exist compare lexically.
        let gone = tmp.path().join("gone");
        assert!(same_path(&gone.join("x").join(".."), &gone));
        assert!(!same_path(&gone.join("x"), &gone.join("xy")));
    }

    #[test]
    fn env_lookup_ignores_case_on_windows_only() {
        let f = EnvFacts::from_vars(vars(&[("Path", "x")]), false, false);
        assert_eq!(f.get("Path"), Some("x"));
        assert_eq!(f.get("PATH").is_some(), cfg!(windows));
    }
}
