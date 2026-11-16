//! The desktop owner check (app.md §4.1): `Capabilities::compute_desktop` and `desktop_refusal`, driven with real
//! `EnvFacts` built from explicit variables (no test reads the process environment, architecture §2).
//!
//! The app has no terminal, so its `owner_act` rests on the ancestor walk having run and found no agent host, on no
//! agent or executor marker, and on no confinement. Every other capability is what the CLI's `compute` gives.

use caster_contracts::ErrorCode;
use caster_contracts::config::{UserConfig, UserExecutor};
use caster_op::{AGENT_MARKERS, Capabilities, Capability, EXECUTOR_MARKERS, EnvFacts, Surface, desktop_refusal, fakes};
use std::collections::BTreeMap;
use std::path::Path;

fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

/// The app's facts: no terminal on either stream, as for a GUI process.
fn gui(pairs: &[(&str, &str)]) -> EnvFacts {
    EnvFacts::from_vars(vars(pairs), false, false)
}

fn here() -> &'static Path {
    Path::new("/")
}

/// The desktop check and the refusal agree: `owner_act` exactly when there is no reason to refuse.
fn check(env: &EnvFacts, cwd: &Path, user: &UserConfig) -> (Capabilities, Option<String>) {
    let caps = Capabilities::compute_desktop(env, cwd, user);
    let why = desktop_refusal(env, cwd, user);
    assert_eq!(
        caps.owner_act,
        why.is_none(),
        "compute_desktop and desktop_refusal agree: {why:?}"
    );
    (caps, why)
}

#[test]
fn desktop_owner_check_passes_without_a_terminal_after_the_ancestor_walk() {
    let user = UserConfig::default();
    let env = gui(&[("PATH", "/bin"), ("USERNAME", "owner")]).with_ancestry(None);
    assert!(env.ancestry_checked);
    let (caps, why) = check(&env, here(), &user);
    assert_eq!(caps, Capabilities::all(), "the owner's app may act");
    assert_eq!(why, None);
    // The CLI's check still wants a terminal: the same facts grant it no owner act.
    let cli = Capabilities::compute(&env, here(), &user);
    assert!(!cli.owner_act);
    assert!(cli.network && cli.read_claude_data && cli.write_machine);
}

#[test]
fn desktop_owner_check_refuses_without_the_ancestor_walk() {
    let user = UserConfig::default();
    // Terminals do not stand in for the walk: the app's check is about ancestry, not ttys.
    for (stdin, stdout) in [(false, false), (true, true)] {
        let env = EnvFacts::from_vars(BTreeMap::new(), stdin, stdout);
        assert!(!env.ancestry_checked, "from_vars does not walk");
        let (caps, why) = check(&env, here(), &user);
        assert!(!caps.owner_act);
        assert!(caps.network && caps.read_claude_data && caps.write_machine);
        assert!(why.unwrap().contains("ancestors were not checked"));
        assert_eq!(
            caps.require(Capability::OwnerAct).unwrap_err().code,
            ErrorCode::OwnerOnly
        );
    }
}

#[test]
fn desktop_owner_check_refuses_agent_and_executor_markers() {
    let user = UserConfig::default();
    for marker in AGENT_MARKERS.iter().chain(EXECUTOR_MARKERS) {
        // Any value counts, even an empty one; the walk ran and found nothing.
        for value in ["1", ""] {
            let env = gui(&[(marker, value)]).with_ancestry(None);
            let (caps, why) = check(&env, here(), &user);
            assert!(!caps.owner_act, "{marker}={value:?} grants no owner act");
            let why = why.unwrap();
            assert!(why.contains(marker), "the banner names {marker}: {why}");
            assert!(!why.contains("=1"), "the banner never carries a value: {why}");
        }
    }
}

#[test]
fn desktop_owner_check_refuses_an_agent_host_among_the_ancestors() {
    let user = UserConfig::default();
    // A console an agent's child opened, with the markers stripped: only the walk sees the agent.
    for host in ["claude", "codex", "node"] {
        let env = gui(&[]).with_ancestry(Some(host.to_string()));
        let (caps, why) = check(&env, here(), &user);
        assert!(!caps.owner_act, "{host} among the ancestors grants no owner act");
        assert!(caps.network && caps.read_claude_data && caps.write_machine);
        assert!(why.unwrap().contains(&format!("agent host ({host})")));
    }
}

#[test]
fn desktop_owner_check_refuses_a_sandbox_and_an_executor_clone() {
    let user = UserConfig::default();
    let sandbox = gui(&[("CASTER_SANDBOX", "1")]).with_ancestry(None);
    let (caps, why) = check(&sandbox, here(), &user);
    assert_eq!(caps, Capabilities::default(), "a sandbox allows nothing");
    assert!(why.unwrap().contains("sandbox"));

    let tmp = tempfile::tempdir().unwrap();
    let clone = tmp.path().join("exec-clone");
    std::fs::create_dir_all(clone.join("src")).unwrap();
    let mut user = UserConfig::default();
    let mut exec = UserExecutor::default();
    exec.name = "x".into();
    exec.clone = clone.to_string_lossy().into_owned();
    user.executors.push(exec);
    let env = gui(&[]).with_ancestry(None);
    let (caps, why) = check(&env, &clone.join("src"), &user);
    assert_eq!(
        caps,
        Capabilities::default(),
        "under an executor clone nothing is allowed"
    );
    assert!(why.unwrap().contains("executor clone"));
    // Beside the clone, the app may act.
    let sibling = tmp.path().join("exec-clone-2");
    std::fs::create_dir_all(&sibling).unwrap();
    let (caps, why) = check(&env, &sibling, &user);
    assert_eq!(caps, Capabilities::all());
    assert_eq!(why, None);
}

#[test]
fn desktop_owner_check_names_every_reason_that_holds() {
    let env = gui(&[("CLAUDECODE", "1"), ("CASTER_SANDBOX", "1")]).with_ancestry(Some("claude".into()));
    let (_, why) = check(&env, here(), &UserConfig::default());
    let why = why.unwrap();
    for part in ["CLAUDECODE, CASTER_SANDBOX", "sandbox", "agent host (claude)"] {
        assert!(why.contains(part), "{part} in {why}");
    }
    assert!(why.starts_with("Owner acts are off in this app: "), "{why}");
}

#[test]
fn desktop_owner_check_keeps_every_other_capability_of_compute() {
    let user = UserConfig::default();
    let cases = [
        gui(&[]),
        gui(&[]).with_ancestry(None),
        gui(&[("CLAUDECODE", "1")]).with_ancestry(None),
        gui(&[("CODEX_SANDBOX", "seatbelt")]).with_ancestry(None),
        gui(&[]).with_ancestry(Some("kimi".into())),
        EnvFacts::from_vars(BTreeMap::new(), true, true).with_ancestry(None),
    ];
    for env in &cases {
        let cli = Capabilities::compute(env, here(), &user);
        let app = Capabilities::compute_desktop(env, here(), &user);
        assert_eq!(
            (app.read_claude_data, app.network, app.write_machine),
            (cli.read_claude_data, cli.network, cli.write_machine),
            "{env:?}"
        );
    }
}

#[test]
fn desktop_owner_check_follows_the_context_surface() {
    let mut ctx = fakes::ctx(here());
    assert_eq!(ctx.surface, Surface::Cli, "a context serves the CLI by default");
    ctx.env = gui(&[]).with_ancestry(None);
    ctx.set_surface(Surface::App);
    assert_eq!(ctx.surface, Surface::App);
    assert_eq!(ctx.caps, Capabilities::compute_desktop(&ctx.env, &ctx.cwd, &ctx.user));
    assert!(ctx.caps.owner_act);
    // Back on the CLI, the same facts lack a terminal.
    ctx.set_surface(Surface::Cli);
    assert!(!ctx.caps.owner_act);
    // An agent marker turns the app's acts off too.
    ctx.env = gui(&[("CASTER_AGENT_SHELL", "1")]).with_ancestry(None);
    ctx.set_surface(Surface::App);
    assert!(!ctx.caps.owner_act);
}
