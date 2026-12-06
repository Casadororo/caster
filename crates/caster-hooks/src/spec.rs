//! The Claude-side policy specs (architecture §4.3, §11): [`build`] fills a `PolicySpec` from the trusted config
//! for a project with a valid one, and [`universal`] fills the degraded-mode spec of a known project whose config
//! is missing or invalid.
//!
//! The policy crate names no tool: every deny list comes from here. This is the one place outside caster-claude
//! that names Claude Code paths and commands, and only to deny them (architecture §2): the session commands of
//! R-CLAUDE-01 ([`SESSION_FLAGS`], and caster's own [`HOOK_COMMAND`] and [`MCP_COMMAND`]), the owner commands of
//! R-OWN-01 ([`OWNER_COMMANDS`]) and the credential paths of R-PATH-01 ([`builtin_secret_paths`], and the engine's
//! step tokens for every agent).

use crate::files;
use crate::util::{self, canon_or, join_rel};
use caster_contracts::config::{ContextGuard, ProjectConfig};
use caster_contracts::ledger::Role;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{Project, Trusted};
use caster_op::{ConfigSource, Ctx, Effect, ProjectHandle, Registry};
use caster_policy::{Actor, BashRule, CommandMatch, FailMode, GlobalFlag, GuardMode, PolicySpec, Roots};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// The `claude` arguments that start, attach to or resume a session (R-CLAUDE-01): print, background, attach,
/// respawn, resume, continue, and the job commands `rm` and `stop`.
pub const SESSION_FLAGS: &[&str] = &[
    "-p",
    "--print",
    "--bg",
    "attach",
    "respawn",
    "resume",
    "--resume",
    "-r",
    "--continue",
    "-c",
    "rm",
    "stop",
    "--remote",
    "--teleport",
    "remote-control",
];

/// The names a Claude Code session starts under besides `claude`: the npm package's (`npx
/// @anthropic-ai/claude-code`, which the policy unwraps to the package's name).
const SESSION_NAMES: &[&str] = &["claude", "claude-code"];

/// caster's hook entry, which Claude Code runs with the hook input on stdin (R-CLAUDE-01): an agent that ran it by
/// hand could forge a session's start, and with a step token register or spend a session's role (engine §5).
pub const HOOK_COMMAND: &[&str] = &["caster", "hook"];

/// caster's MCP server entry, which Claude Code starts with the session's environment (R-CLAUDE-01): an agent that
/// ran it by hand could serve itself `ask_add` with an engine step it names, which only the session's own server
/// may record (engine §7).
pub const MCP_COMMAND: &[&str] = &["caster", "mcp", "serve"];

/// The owner commands as argv prefixes (R-OWN-01). `decision add --from-question N` is the policy engine's one
/// exception: it records an answer the owner already gave. Starting and stopping the engine are the owner's, like
/// `caster up` (docs/design/engine.md §9); `caster engine status` is a read.
pub const OWNER_COMMANDS: &[&[&str]] = &[
    &["caster", "hold"],
    &["caster", "go"],
    &["caster", "signoff"],
    &["caster", "up"],
    &["caster", "engine", "start"],
    &["caster", "engine", "stop"],
    &["caster", "ask", "answer"],
    &["caster", "ask", "release"],
    &["caster", "allow-protected"],
    &["caster", "attest-private"],
    // Specialists §5.1: asking a specialist and withdrawing the request are the owner's words.
    &["caster", "request"],
    &["caster", "cancel"],
    // Specialists §9.3: a charter slice, the one kind that may change a specialist's canon and exam, opens only by
    // the owner's act.
    &["caster", "charter", "open"],
    // Specialists §6.1: a hire writes the protected config and a specialist's directory, by the owner's act only.
    &["caster", "specialist", "hire"],
    // Specialists §6.5: the accept of a slice's candidate goldens is the owner's, bound to the commit refused. Not
    // `caster accept`, the acceptance check agents run.
    &["caster", "baseline", "accept"],
    // Specialists §8: only the owner lets the proof jobs that wait for the machine take it by day.
    &["caster", "machine"],
    &["caster", "decision", "add"],
    // Kept one release after the cockpit was removed, so an old `caster-cockpit` binary on PATH stays owner-only.
    &["caster-cockpit"],
];

/// The Read ops kept off the reviewer's allowlist, by op name (specialists §9.3, R-REV-01): a review is blind, so
/// no reviewer runs the specialists' reads: their config and directory (`specialist list`, `specialist show`), a
/// slice's proof receipts (`proof show`) and the evidence under the ops dir (`evidence file`; a review reads the
/// engine's staged copy, §7.4, R-REV-02). The ops only: the files `specialist` reads (`caster.toml`,
/// `specialists/**`) stay as readable as any other file, and the ops dir stays R-REV-02's. Keyed on the registry's
/// op name, never on CLI words, so renaming a command cannot put it back on the allowlist; their argv prefixes are
/// also denied to reviewers before the allowlist ([`caster_policy::PolicySpec::withheld_commands`]). A test of the
/// `caster` crate fails while a Read op under `specialist`, `proof` or `evidence` is missing from this list, or a
/// name here is not a registered Read op.
pub const REVIEWER_WITHHELD: &[&str] = &["specialist.list", "specialist.show", "proof.show", "evidence.file"];

/// The Claude Code home's directory name under a user home, named only for the deny list.
const CLAUDE_DIR: &str = ".claude";

/// The built-in credential paths (R-PATH-01): the Claude Code credential file (under `claude_home`, or the
/// default home dir when it is not known, and by its name anywhere), the Claude Code user file, other agent CLIs'
/// logins, SSH and cloud keys, the git, forge and registry credential stores, and `.env` files anywhere.
/// `[policy] secret_paths` adds to them.
pub fn builtin_secret_paths(claude_home: Option<&Path>) -> Vec<String> {
    let claude_credentials = match claude_home {
        Some(h) => util::display(&h.join(".credentials.json")),
        None => format!("~/{CLAUDE_DIR}/.credentials.json"),
    };
    let mut out = vec![claude_credentials];
    out.extend(
        [
            "~/.ssh/**",
            "~/.aws/**",
            "~/.azure/**",
            "~/.config/gcloud/**",
            "~/.gnupg/**",
            "~/.config/gh/**",
            "~/AppData/Roaming/GitHub CLI/**",
            "~/.docker/config.json",
            "~/.kube/config",
            "~/.netrc",
            "~/_netrc",
            "~/.git-credentials",
            "~/.npmrc",
            "~/.pypirc",
            "~/.cargo/credentials",
            "~/.cargo/credentials.toml",
            "~/.config/git/credentials",
            "~/.codex/**",
            "~/.kimi/**",
            "**/.credentials.json",
            "**/.env",
            "**/.env.local",
            "**/.env.*.local",
            "**/.env.production",
            "**/.envrc",
            "**/id_rsa",
            "**/id_ed25519",
            "**/id_ecdsa",
        ]
        .iter()
        .map(|s| (*s).to_string()),
    );
    // The Claude Code user file, which holds the account's OAuth state.
    out.push(format!("~/{CLAUDE_DIR}.json"));
    out
}

/// What a spec needs besides the config: the user's home, the Claude Code home and the ops dir.
#[derive(Debug, Clone, Default)]
pub(crate) struct Facts {
    pub home: Option<PathBuf>,
    pub claude_home: Option<PathBuf>,
    pub ops: Option<PathBuf>,
}

impl Facts {
    pub fn of(ctx: &Ctx, project: Option<&ProjectHandle>) -> Self {
        let home = ctx.env.home();
        Self {
            claude_home: ctx.claude_home.clone(),
            ops: project.and_then(util::ops_dir).map(canon_or),
            home: home.map(|h| canon_or(&h)),
        }
    }
}

/// The hook call a spec is built for, as the charter exemption reads it (specialists §9.3): the input's session, the
/// session's engine step (`CASTER_ENGINE_STEP`), and the input's agent ID and agent type.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Caller<'a> {
    pub session: &'a str,
    pub engine_step: Option<&'a str>,
    pub agent_id: Option<&'a str>,
    pub agent_type: Option<&'a str>,
}

/// The spec of `actor` for `project` (the trusted one of the call): [`full`] from its config, or [`universal`] when
/// there is no project or its config did not load (`degraded`). `registry` puts its Read ops on the reviewer
/// allowlist, except those of [`REVIEWER_WITHHELD`], which it denies to reviewers. `caller` is the hook call the spec
/// is for; only a full spec built for one can carry the charter exemption ([`charter_exemption`]).
pub(crate) fn build(
    ctx: &Ctx,
    project: Option<&ProjectHandle>,
    registry: Option<&Registry>,
    actor: Actor,
    worktree: Option<&Path>,
    degraded: bool,
    caller: Option<&Caller>,
) -> PolicySpec {
    let facts = Facts::of(ctx, project);
    let mut spec = match project {
        Some(p) if !degraded => {
            let mut s = full(p, actor, worktree, &facts);
            if let Some(c) = caller {
                s.protected_exempt = charter_exemption(p, actor, c);
            }
            s
        }
        Some(p) => universal(&p.main_root, actor, worktree, &facts),
        None => {
            let root = caster_io::fsx::worktree_root(&ctx.cwd).unwrap_or_else(|| ctx.cwd.clone());
            universal(&main_root_of(&root), actor, worktree, &facts)
        }
    };
    if let Some(r) = registry {
        spec.read_commands = read_commands(r);
        spec.withheld_commands = withheld_commands(r);
    }
    spec.global_flags = global_flags();
    spec
}

/// caster's global options ([`caster_op::GLOBAL_FLAGS`]), with which the policy reads the op a `caster` command runs
/// for the reviewer's allowlist (R-REV-01).
fn global_flags() -> Vec<GlobalFlag> {
    caster_op::GLOBAL_FLAGS
        .iter()
        .map(|(flag, value)| GlobalFlag::new(*flag, *value))
        .collect()
}

/// The protected paths a charter step's lane or fixer may change after all (`PolicySpec.protected_exempt`,
/// specialists §9.3 and §7.7 lock 1, R-SPEC-02): the globs [`caster_core::config::charter_exempt`] gives the
/// registered slice, when every one of these holds, and none otherwise:
///
/// - `actor` is the lane's or the fixer's;
/// - the input carries no `agent_id` (a subagent's call never gets it), and its `agent_type`, if any, is the
///   registered role's own `caster:<role>` (the main thread of an `--agent caster:<role>` session may carry it);
/// - the session is an engine step's (`CASTER_ENGINE_STEP`) that a step token registered for that step as a lane or
///   fixer acting as `actor` ([`files::step_slice`], on exactly [`files::step_role`]'s conditions);
/// - the registered slice is a charter `S` slice of `p`'s config (a trusted one that loaded: [`build`] never calls
///   this for a degraded spec), and the registration found that an owner act opened it for the same specialist
///   ([`files::charter_opened`]: its `charter.opened` record and the act it names).
fn charter_exemption(p: &ProjectHandle, actor: Actor, caller: &Caller) -> Vec<String> {
    let globs = || -> Option<Vec<String>> {
        if !matches!(actor, Actor::Lane | Actor::Fixer) || caller.agent_id.is_some() {
            return None;
        }
        let session = caller.session.trim();
        let step = caller.engine_step.map(str::trim).filter(|s| !s.is_empty())?;
        if session.is_empty() {
            return None;
        }
        let reg = files::step_slice(util::ops_dir(p)?, session, step)?;
        if !matches!(reg.role, Role::Lane | Role::Fixer) || crate::role::actor_of(reg.role) != actor {
            return None;
        }
        if caller
            .agent_type
            .is_some_and(|t| crate::role::caster_agent(t) != Some(reg.role))
        {
            return None;
        }
        let (specialist, globs) = caster_core::config::charter_exempt(&p.config, &reg.slice)?;
        (reg.charter.as_deref() == Some(specialist)).then_some(globs)
    };
    globs().unwrap_or_default()
}

/// The trusted project for a handle whose config is a worktree's own copy (§4.3): the main root's config, read
/// without spawning git, with its ops dir; or built-in defaults and the load error when the main root's config is
/// missing or invalid. The defaults keep the project ID only when the user config lists the main root under that
/// ID, so a copy edited in a lane cannot point the records at another project's ops dir.
pub(crate) fn retrust<'a>(ctx: &Ctx, p: &ProjectHandle) -> (Cow<'a, ProjectHandle>, Option<CasterError>) {
    let ops_root = p.ops_dir.parent().map(Path::to_path_buf).unwrap_or_default();
    let defaults = |main_root: PathBuf| -> ProjectHandle {
        let mut cfg = ProjectConfig::default();
        if let Some((id, _)) = ctx
            .user
            .projects
            .iter()
            .find(|(_, e)| !e.repo.trim().is_empty() && caster_op::same_path(Path::new(e.repo.trim()), &main_root))
        {
            cfg.project.id = id.clone();
        }
        let ops = if cfg.project.id.is_empty() {
            PathBuf::new()
        } else {
            ops_root.join(&cfg.project.id)
        };
        ProjectHandle::new(cfg, ConfigSource::Defaults, main_root.clone(), main_root, ops)
    };
    match Project::discover_trusted(&p.root) {
        Ok(Trusted::Project(t)) => {
            let ops = ops_root.join(&t.cfg.project.id);
            let handle = ProjectHandle::new(t.cfg, ConfigSource::MainRoot, t.root, t.main_root, ops);
            (Cow::Owned(handle), None)
        }
        Ok(Trusted::KnownInvalid { main_root, error }) => (Cow::Owned(defaults(main_root)), Some(error)),
        _ => (
            Cow::Owned(defaults(p.main_root.clone())),
            Some(CasterError::new(
                ErrorCode::ConfigMissing,
                "the main checkout has no trusted caster.toml",
            )),
        ),
    }
}

/// The main checkout of the repository whose worktree is rooted at `root`: the parent of its `.git` common dir.
fn main_root_of(root: &Path) -> PathBuf {
    util::git_dir(root)
        .map(|g| util::common_dir(&g))
        .and_then(|c| {
            (c.file_name().and_then(|n| n.to_str()) == Some(".git"))
                .then(|| c.parent().map(Path::to_path_buf))
                .flatten()
        })
        .unwrap_or_else(|| root.to_path_buf())
}

/// The full spec of a project with a valid trusted config.
pub(crate) fn full(p: &ProjectHandle, actor: Actor, worktree: Option<&Path>, facts: &Facts) -> PolicySpec {
    let cfg = &p.config;
    let integ = util::integration_dir(p);
    let mut s = common(cfg, actor, worktree, &p.main_root, &integ, facts);
    s.secret_paths.extend(
        cfg.policy
            .secret_paths
            .iter()
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty()),
    );
    let mut tests: Vec<String> = cfg.gate.verify.steps().iter().map(|x| (*x).to_string()).collect();
    tests.push(cfg.gate.fast.clone());
    tests.extend(cfg.review.test_commands.iter().cloned());
    tests.retain(|t| !t.trim().is_empty());
    tests.dedup();
    s.test_commands = tests;
    s.deny_bash = cfg
        .policy
        .deny_bash
        .iter()
        .enumerate()
        .map(|(i, r)| {
            BashRule::new(
                format!("R-PROJ-{}", i + 1),
                r.pattern.clone(),
                r.unless.clone(),
                r.reason.clone(),
            )
        })
        .collect();
    s.orchestrator_guard = match cfg.orchestrator.context_guard {
        ContextGuard::Warn => GuardMode::Warn,
        ContextGuard::Off => GuardMode::Off,
        _ => GuardMode::Deny,
    };
    s.max_read_lines = cfg.orchestrator.max_read_lines;
    s
}

/// The universal spec of a known project whose trusted config is missing or invalid (§4.3): R-GIT-01, R-GIT-02,
/// R-PATH-01, R-OWN-01, R-CLAUDE-01 and R-LANE-04 with the default protected paths, with `remote = "origin"` and
/// integration `main`. The actor's own built-in rules stay (they need no config); the context guard is off and
/// no project rule or test command is known.
pub(crate) fn universal(main_root: &Path, actor: Actor, worktree: Option<&Path>, facts: &Facts) -> PolicySpec {
    let cfg = ProjectConfig::default();
    let mut s = common(&cfg, actor, worktree, main_root, main_root, facts);
    s.orchestrator_guard = GuardMode::Off;
    s.max_read_lines = cfg.orchestrator.max_read_lines;
    s
}

/// The parts every spec shares: git facts, protected paths, roots, credential paths and the denied commands.
fn common(
    cfg: &ProjectConfig,
    actor: Actor,
    worktree: Option<&Path>,
    main_root: &Path,
    integ: &Path,
    facts: &Facts,
) -> PolicySpec {
    let mut s = PolicySpec::default();
    s.actor = actor;
    s.remote = non_empty(&cfg.git.remote, "origin");
    s.integration = non_empty(&cfg.git.integration_branch, "main");
    s.push_refs = cfg.git.push_refs.clone();
    s.protected = cfg.git.protected.clone();
    s.protected_paths = caster_core::config::protected_paths(cfg);
    s.hooks_path = non_empty(&cfg.git.hooks_path, ".caster/hooks");
    s.roots = roots(cfg, worktree, main_root, integ, facts);
    s.secret_paths = builtin_secret_paths(facts.claude_home.as_deref());
    // The engine's step tokens are credentials (engine §5): an agent that read one could forge the start of the
    // step's session. The owner's interactive session is a person's.
    if actor != Actor::Interactive
        && let Some(ops) = &facts.ops
    {
        s.secret_paths
            .push(glob_escape(&util::display(&ops.join(crate::files::ENGINE_TOKENS_DIR))));
    }
    s.denied_commands = session_commands(actor);
    s.owner_commands = OWNER_COMMANDS
        .iter()
        .map(|c| c.iter().map(|w| (*w).to_string()).collect())
        .collect();
    // SEC.c2: the variables that mark an agent's environment to an owner act or a writer, which no agent removes.
    s.marker_vars = caster_op::marker_vars().into_iter().map(String::from).collect();
    // An interactive session is a person's: a command the lexer cannot read is theirs to run. Every agent fails
    // closed.
    s.fail = if actor == Actor::Interactive {
        FailMode::Open
    } else {
        FailMode::Closed
    };
    s
}

/// A literal path as a glob pattern: its glob metacharacters each in a class of its own.
fn glob_escape(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for ch in path.chars() {
        if matches!(ch, '*' | '?' | '[' | ']' | '{' | '}') {
            out.push('[');
            out.push(ch);
            out.push(']');
        } else {
            out.push(ch);
        }
    }
    out
}

fn non_empty(v: &str, default: &str) -> String {
    let v = v.trim();
    if v.is_empty() {
        default.to_string()
    } else {
        v.to_string()
    }
}

/// The roots of a spec, in canonical form so they compare with the canonicalised paths of the checks.
fn roots(cfg: &ProjectConfig, worktree: Option<&Path>, main_root: &Path, integ: &Path, facts: &Facts) -> Roots {
    let repo = canon_or(main_root);
    let integ = canon_or(integ);
    let under_integ = |rel: &str| -> Option<PathBuf> {
        let rel = rel.trim();
        (!rel.is_empty() && !rel.starts_with("@ops/")).then(|| canon_or(&join_rel(&integ, rel)))
    };
    let mut r = Roots::default();
    r.worktree = worktree.map(canon_or);
    r.integration = (!caster_op::same_path(&integ, &repo)).then(|| integ.clone());
    r.briefs = under_integ(&cfg.paths.briefs);
    r.reviews = under_integ(&cfg.paths.reviews);
    r.decisions = under_integ(&cfg.paths.decisions);
    r.status = under_integ(&cfg.paths.status);
    r.git_common = Some(canon_or(
        &util::git_dir(&repo)
            .map(|g| util::common_dir(&g))
            .unwrap_or_else(|| repo.join(".git")),
    ));
    r.repo = repo;
    r.ops = facts.ops.clone();
    r.home = facts.home.clone();
    r
}

/// The session commands denied to an actor (R-CLAUDE-01): Claude Code's session modes and caster's hook and MCP
/// server entries, for every agent; an interactive session is a person's.
fn session_commands(actor: Actor) -> Vec<CommandMatch> {
    if actor == Actor::Interactive {
        return Vec::new();
    }
    let mut out: Vec<CommandMatch> = SESSION_NAMES
        .iter()
        .flat_map(|name| {
            SESSION_FLAGS.iter().map(move |flag| CommandMatch::Name {
                name: (*name).into(),
                args: vec![(*flag).to_string()],
            })
        })
        .collect();
    for entry in [HOOK_COMMAND, MCP_COMMAND] {
        out.push(CommandMatch::Name {
            name: entry[0].into(),
            args: entry[1..].iter().map(|w| (*w).to_string()).collect(),
        });
    }
    out
}

/// The argv prefixes of the registry's Read ops (`caster status`, `caster slice show` ...), for the reviewer
/// allowlist (R-REV-01), without those of [`REVIEWER_WITHHELD`], and without a Read op whose words begin another
/// op's (`x` beside `x y`): the policy takes the words after an allowlisted op's for its arguments, while the CLI
/// may read them as the longer op.
fn read_commands(r: &Registry) -> Vec<Vec<String>> {
    r.iter()
        .filter(|e| e.effect == Effect::Read && !REVIEWER_WITHHELD.contains(&e.name))
        .filter(|e| !r.iter().any(|o| o.cli.len() > e.cli.len() && o.cli.starts_with(e.cli)))
        .map(argv_prefix)
        .collect()
}

/// The argv prefixes of the registry's ops named in [`REVIEWER_WITHHELD`], whatever their effect, denied to
/// reviewers before the allowlist.
fn withheld_commands(r: &Registry) -> Vec<Vec<String>> {
    r.iter()
        .filter(|e| REVIEWER_WITHHELD.contains(&e.name))
        .map(argv_prefix)
        .collect()
}

/// `caster <CLI words>` of an op.
fn argv_prefix(e: &caster_op::OpEntry) -> Vec<String> {
    let mut v = vec!["caster".to_string()];
    v.extend(e.cli.iter().map(|w| (*w).to_string()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_commands_spare_the_interactive_session() {
        assert!(session_commands(Actor::Interactive).is_empty());
        let lane = session_commands(Actor::Lane);
        assert_eq!(lane.len(), SESSION_FLAGS.len() * SESSION_NAMES.len() + 2);
        assert!(lane.contains(&CommandMatch::Name {
            name: "claude".into(),
            args: vec!["--bg".into()],
        }));
        assert!(lane.contains(&CommandMatch::Name {
            name: "caster".into(),
            args: vec!["hook".into()],
        }));
        assert!(lane.contains(&CommandMatch::Name {
            name: "caster".into(),
            args: vec!["mcp".into(), "serve".into()],
        }));
    }

    #[test]
    fn the_step_tokens_are_a_credential_path_to_every_agent() {
        let tmp = tempfile::tempdir().unwrap();
        let facts = Facts {
            ops: Some(PathBuf::from("/ops/p[1]")),
            ..Facts::default()
        };
        let tokens = "/ops/p[[]1[]]/engine/tokens".to_string();
        for actor in [
            Actor::Lane,
            Actor::Reviewer,
            Actor::Orchestrator,
            Actor::Digest,
            Actor::Subagent,
        ] {
            let s = universal(tmp.path(), actor, None, &facts);
            assert!(s.secret_paths.contains(&tokens), "{actor:?}: {:?}", s.secret_paths);
        }
        let s = universal(tmp.path(), Actor::Interactive, None, &facts);
        assert!(!s.secret_paths.iter().any(|p| p.contains("engine/tokens")));
        let s = universal(tmp.path(), Actor::Lane, None, &Facts::default());
        assert!(
            !s.secret_paths.iter().any(|p| p.contains("engine/tokens")),
            "no ops dir"
        );
    }

    #[test]
    fn builtin_secrets_name_the_claude_credentials() {
        let with_home = builtin_secret_paths(Some(Path::new("/h/cc")));
        assert_eq!(with_home[0], "/h/cc/.credentials.json");
        let without = builtin_secret_paths(None);
        assert!(without[0].ends_with("/.credentials.json") && without[0].starts_with("~/"));
        assert!(without.iter().any(|p| p == "**/.env"));
    }

    /// SEC.c2: every spec names caster-op's marker variables, and the policy tables' base spec names the same ones, so
    /// the tables test what the hook builds.
    #[test]
    fn specs_name_the_marker_variables_of_caster_op() {
        let tmp = tempfile::tempdir().unwrap();
        let want: Vec<String> = caster_op::marker_vars().into_iter().map(String::from).collect();
        for actor in [Actor::Lane, Actor::Reviewer, Actor::Orchestrator, Actor::Interactive] {
            assert_eq!(universal(tmp.path(), actor, None, &Facts::default()).marker_vars, want);
        }
        let fixture: toml::Table = include_str!("../../../fixtures/policy/_spec.toml").parse().unwrap();
        let listed: Vec<String> = fixture["marker_vars"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(listed, want, "fixtures/policy/_spec.toml marker_vars");
    }

    #[test]
    fn universal_spec_uses_the_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let s = universal(tmp.path(), Actor::Lane, None, &Facts::default());
        assert_eq!(s.remote, "origin");
        assert_eq!(s.integration, "main");
        assert!(s.protected_paths.iter().any(|p| p == "caster.toml"));
        assert!(s.protected_paths.iter().any(|p| p == "docs/process/STATUS.md"));
        assert_eq!(s.orchestrator_guard, GuardMode::Off);
        assert!(s.test_commands.is_empty() && s.deny_bash.is_empty());
        assert_eq!(s.fail, FailMode::Closed);
    }
}
