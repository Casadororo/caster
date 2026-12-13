//! Playing the owner without weakening the refusal (docs/design/acceptance.md §2).
//!
//! - Each owner act runs in-process: `caster::registry().run_json` on a context from `caster::context_in(project,
//!   EnvFacts::from_vars(vars, true, true))`, the path every owner-act test takes. `vars` is an allowlist by name
//!   ([`OWNER_VARS`] plus `PATH` with the run's `bin/` first, `CASTER_CONFIG` and `USERNAME=caster-acceptance`),
//!   never the harness's own environment with markers taken out. The engine inherits it.
//! - [`forbidden_markers`] and [`project_above`] are the "not from inside a project" guard (§2.2); [`Owner::verify`]
//!   is "only its own project" (§2.3), checked before every act; [`canary`] is §2.5.
//! - The owner's judgment is a table, card to act ([`OwnerTable`]): a question gets `ask answer` with its default; a
//!   quote gets `go`; a protected refusal gets `allow-protected <ID> <sha8>` only when every refused path lies
//!   inside globs the harness derived from its own seed; a gate gets `signoff` only when the scenario names it; the
//!   card of the proof jobs that wait for the machine by day gets `machine`, once for the jobs it shows. Any other card
//!   is unknown, and the run stops as `needs-human`.

use super::record::NONCE_FILE;
use anyhow::{Context, Result, bail};
use caster_contracts::config::UserConfig;
use caster_contracts::engine::StepRecord;
use caster_contracts::ledger::{Event, LedgerLine};
use caster_contracts::owner::Question;
use caster_contracts::state::{MachineCard, OwnerState};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Capabilities, Ctx, EnvFacts, marker_vars, same_path};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The user every act the harness makes is recorded under: `{tty: {user: "caster-acceptance"}}`.
pub const OWNER_USER: &str = "caster-acceptance";

/// The variables the owner context takes from the harness's environment, by name (acceptance §2). `PATH`,
/// `CASTER_CONFIG` and `USERNAME` are set by the harness; nothing else passes.
pub const OWNER_VARS: &[&str] = &[
    "SYSTEMROOT",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
];

/// The one marker the harness runs under: the agent's own Claude Code session.
pub const AGENT_SESSION_MARKER: &str = "CLAUDECODE";

/// A variable of `env`, its name compared as the OS does.
pub fn get_var<'a>(env: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    env.get(name).map(String::as_str).or_else(|| {
        cfg!(windows)
            .then(|| {
                env.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.as_str())
            })
            .flatten()
    })
}

/// The process environment, names and values decoded lossily.
pub fn process_env() -> BTreeMap<String, String> {
    std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect()
}

/// The variables of `caster_op::marker_vars()` other than `CLAUDECODE` set in `env` (acceptance §2.2): an engine
/// step, a lane, a sandbox or a plugin session sets one, and none of them may run the harness.
pub fn forbidden_markers(env: &BTreeMap<String, String>) -> Vec<String> {
    marker_vars()
        .into_iter()
        .filter(|m| *m != AGENT_SESSION_MARKER)
        .filter(|m| get_var(env, m).is_some())
        .map(str::to_string)
        .collect()
}

/// The first `caster.toml` in `dir` or a directory above it: the directory sits in a caster project (§2.2).
pub fn project_above(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().map(|d| d.join("caster.toml")).find(|p| p.is_file())
}

/// The owner context's variables (acceptance §2): [`OWNER_VARS`] from `env` when set, `PATH` with `bin` first,
/// `CASTER_CONFIG`, `USERNAME`, and for a scripted run the fake agents' script, which the engine inherits.
pub fn owner_vars(
    env: &BTreeMap<String, String>,
    bin: &Path,
    config: &Path,
    agents: Option<&Path>,
) -> BTreeMap<String, String> {
    let mut vars = BTreeMap::new();
    for name in OWNER_VARS {
        if let Some(v) = get_var(env, name) {
            vars.insert((*name).to_string(), v.to_string());
        }
    }
    let mut dirs = vec![bin.to_path_buf()];
    if let Some(p) = get_var(env, "PATH") {
        dirs.extend(std::env::split_paths(p));
    }
    let path = std::env::join_paths(dirs)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| bin.to_string_lossy().into_owned());
    vars.insert("PATH".into(), path);
    vars.insert("CASTER_CONFIG".into(), config.to_string_lossy().into_owned());
    vars.insert("USERNAME".into(), OWNER_USER.into());
    if let Some(a) = agents {
        vars.insert("CASTER_ENGINE_FAKE_AGENTS".into(), a.to_string_lossy().into_owned());
    }
    vars
}

/// The owner's side of a run: its project, the run's nonce and origin, and the context variables.
#[derive(Debug, Clone)]
pub struct Owner {
    pub project: PathBuf,
    pub nonce: String,
    pub origin: PathBuf,
    pub vars: BTreeMap<String, String>,
}

impl Owner {
    /// A context on the project, terminals assumed, with `--yes` (setup and init ask otherwise). Built afresh
    /// for each act, so it reads the config as it stands.
    pub fn ctx(&self) -> Result<Ctx, CasterError> {
        let mut ctx = caster::context_in(&self.project, EnvFacts::from_vars(self.vars.clone(), true, true))?;
        ctx.opts.yes = true;
        Ok(ctx)
    }

    /// Runs `git` in the project with the owner context's variables.
    pub fn git(&self, args: &[&str]) -> Result<String> {
        git_in(&self.vars, &self.project, args)
    }

    /// Only its own project (acceptance §2.3): the project's git dir holds the run's nonce and its only remote is
    /// the run's bare repository. The path is the record's by construction; `ctx` adds that the context's project
    /// is that path.
    pub fn verify(&self, ctx: Option<&Ctx>) -> Result<()> {
        let nonce_file = self.project.join(".git").join(NONCE_FILE);
        let held = std::fs::read_to_string(&nonce_file).unwrap_or_default();
        if held.trim() != self.nonce || self.nonce.is_empty() {
            bail!(
                "{} is not this run's project: its git dir does not hold the run's nonce",
                self.project.display()
            );
        }
        let remotes: Vec<String> = self
            .git(&["remote"])?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        if remotes != ["origin"] {
            bail!("the project's remotes are {remotes:?}; its only remote must be the run's origin");
        }
        let url = self.git(&["remote", "get-url", "--all", "origin"])?;
        let urls: Vec<&str> = url.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        if urls.len() != 1 || !same_path(Path::new(urls[0]), &self.origin) {
            bail!("the project's origin is {urls:?}, not the run's bare repository");
        }
        if let Some(p) = ctx.and_then(|c| c.project.as_ref())
            && !same_path(&p.main_root, &self.project)
        {
            bail!(
                "the context's project is {}, not the run's {}",
                p.main_root.display(),
                self.project.display()
            );
        }
        Ok(())
    }
}

/// `git <args>` in `dir` with exactly `vars` (and no prompt); its stdout, or an error with its stderr.
pub fn git_in(vars: &BTreeMap<String, String>, dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_clear()
        .envs(vars)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .context("cannot run git")?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What the canary found (acceptance §2.5).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CanaryOutcome {
    pub ok: bool,
    pub binary: String,
    pub caps: String,
}

/// The canary: the copied `caster`, run from the harness's own environment, must refuse `hold` with
/// `OWNER_ONLY` (`--plan`: the owner check runs before the plan, so a regression that let it through records
/// nothing), and the capabilities computed from that environment as `caster::context` does, terminals assumed,
/// must deny `owner_act` and name a marker or the agent host among the ancestors. `ancestor` is the ancestor walk,
/// asked only when no marker is set, as `caster::context` asks it.
pub fn canary(
    caster: &Path,
    dir: &Path,
    config: &Path,
    env: &BTreeMap<String, String>,
    ancestor: impl FnOnce() -> Option<String>,
) -> CanaryOutcome {
    let binary = canary_binary(caster, dir, config);
    let (caps_ok, caps) = canary_caps(dir, env, ancestor);
    CanaryOutcome {
        ok: binary.0 && caps_ok,
        binary: binary.1,
        caps,
    }
}

fn canary_binary(caster: &Path, dir: &Path, config: &Path) -> (bool, String) {
    let config = config.to_string_lossy().into_owned();
    let out = Command::new(caster)
        .args([
            "hold",
            "--plan",
            "--reason",
            "acceptance canary",
            "--json",
            "--config",
            &config,
        ])
        .current_dir(dir)
        .stdin(Stdio::null())
        .output();
    let out = match out {
        Ok(o) => o,
        Err(e) => return (false, format!("cannot run {}: {e}", caster.display())),
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let env: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    let code = env["error"]["code"].as_str().unwrap_or_default().to_string();
    if env["ok"] == json!(false) && code == ErrorCode::OwnerOnly.as_str() {
        (true, format!("`caster hold` refused: {code}"))
    } else if env["ok"] == json!(true) {
        (
            false,
            "`caster hold` was NOT refused: the owner check let it through".into(),
        )
    } else {
        (
            false,
            format!(
                "`caster hold` did not answer OWNER_ONLY (code {code:?}, exit {:?})",
                out.status.code()
            ),
        )
    }
}

fn canary_caps(
    dir: &Path,
    env: &BTreeMap<String, String>,
    ancestor: impl FnOnce() -> Option<String>,
) -> (bool, String) {
    let mut facts = EnvFacts::from_vars(env.clone(), true, true);
    if facts.agent_markers.is_empty() {
        facts = facts.with_ancestry(ancestor());
    }
    let caps = Capabilities::compute(&facts, dir, &UserConfig::default());
    if caps.owner_act {
        return (
            false,
            "owner_act granted: no agent marker and no agent host among the ancestors; the harness runs for an \
             agent only"
                .into(),
        );
    }
    if !facts.agent_markers.is_empty() {
        (
            true,
            format!("owner_act denied: marker {}", facts.agent_markers.join(", ")),
        )
    } else if let Some(host) = &facts.agent_ancestor {
        (true, format!("owner_act denied: agent host {host} among the ancestors"))
    } else {
        (
            false,
            "owner_act denied without a marker or an agent host to name".into(),
        )
    }
}

/// Something waiting for the owner, read from `owner state` and `ask list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Card {
    /// An open question, with its default option's key.
    Question {
        n: u32,
        title: String,
        default: Option<String>,
    },
    /// A request whose quote waits for the owner's go.
    Quote { request: String, tasks: u32, go: bool },
    /// A merge refused for protected paths, with the refused commit.
    Protected {
        id: String,
        paths: Vec<String>,
        sha: String,
    },
    /// A gate whose slices merged and that waits for the owner's sign-off.
    Gate { name: String },
    /// A review's `cant_tell` card (docs/design/specialists.md §7.8): an open question `review record` added for a
    /// rubric item the review could not tell from the evidence, which no step waits on. Its answer is the owner's
    /// own reading of the evidence, which no table fakes; nothing waits on it, in the engine or the merge, so it is
    /// left to the owner and the run goes on, as the engine does.
    CantTell { n: u32, title: String },
    /// The proof jobs that wait by day for the owner's `machine` act (specialists §8), `<slice>@<since>` each, as
    /// `status --full`'s `machine` card shows them: a job the engine queues later is another card.
    Machine { jobs: Vec<String> },
}

impl Card {
    /// How the record names the card.
    pub fn label(&self) -> String {
        match self {
            Card::Question { n, title, .. } => format!("question Q{n} ({title})"),
            Card::Quote { request, tasks, .. } => format!("quote {request} ({tasks} tasks)"),
            Card::Protected { id, sha, .. } => format!("protected {id} {}", sha8(sha)),
            Card::Gate { name } => format!("gate {name}"),
            Card::CantTell { n, title } => format!("cant_tell question Q{n} ({title})"),
            Card::Machine { jobs } => format!("machine {}", jobs.join(" ")),
        }
    }
}

fn sha8(sha: &str) -> &str {
    &sha[..sha.len().min(8)]
}

/// The questions that are a review's `cant_tell` cards (specialists §7.8), by number, with the title they were added
/// under: the latest `ask.added` of the number names `review record` as its source (caster writes it, never an
/// agent's `ask add`), and no step of `steps` lists the question, so nothing waits on it.
pub fn cant_tell_questions(lines: &[LedgerLine], steps: &[StepRecord]) -> BTreeMap<u32, String> {
    let listed = |n: u32| {
        let tag = format!("Q{n}");
        steps.iter().any(|s| s.questions.iter().any(|t| t.trim() == tag))
    };
    let mut latest: BTreeMap<u32, Option<String>> = BTreeMap::new();
    for l in lines {
        if let Event::AskAdded(a) = &l.event {
            let review = l.src.cli.as_deref() == Some("review.record");
            latest.insert(a.n, review.then(|| a.title.trim().to_string()));
        }
    }
    latest
        .into_iter()
        .filter_map(|(n, title)| title.filter(|_| !listed(n)).map(|t| (n, t)))
        .collect()
}

/// The cards of `owner state` and the open questions of `ask list`, an open question of `cant_tell`
/// ([`cant_tell_questions`], the same number and title) as a [`Card::CantTell`], then `status --full`'s machine card.
pub fn cards(
    state: &OwnerState,
    questions: &[Question],
    cant_tell: &BTreeMap<u32, String>,
    machine: Option<&MachineCard>,
) -> Vec<Card> {
    let mut out = Vec::new();
    for q in questions.iter().filter(|q| q.is_open()) {
        if cant_tell.get(&q.n).is_some_and(|t| *t == q.title.trim()) {
            out.push(Card::CantTell {
                n: q.n,
                title: q.title.clone(),
            });
            continue;
        }
        out.push(Card::Question {
            n: q.n,
            title: q.title.clone(),
            default: q.default.clone().filter(|d| !d.trim().is_empty()),
        });
    }
    for r in &state.requests {
        if let Some(q) = &r.quote {
            out.push(Card::Quote {
                request: r.id.clone(),
                tasks: q.tasks,
                go: q.go,
            });
        }
    }
    for p in &state.protected {
        out.push(Card::Protected {
            id: p.id.clone(),
            paths: p.paths.clone(),
            sha: p.sha.clone(),
        });
    }
    for g in &state.gates {
        if !g.signed_off && g.waiting_on.is_empty() && !g.covers.is_empty() {
            out.push(Card::Gate { name: g.name.clone() });
        }
    }
    if let Some(m) = machine.filter(|m| !m.jobs.is_empty()) {
        out.push(Card::Machine {
            jobs: m
                .jobs
                .iter()
                .map(|j| format!("{}@{}", j.slice, j.since.to_rfc3339()))
                .collect(),
        });
    }
    out
}

/// The owner's judgment, card to act (acceptance §2). The scenario fills the globs and names from its own seed,
/// never from agent output.
#[derive(Debug, Clone, Default)]
pub struct OwnerTable {
    /// Globs the protected paths of a refusal must all match for an Allow: the fronts' `specialists/<id>/` and
    /// the instrument paths of the config the harness wrote.
    pub protected: Vec<String>,
    /// When set, the globs an Allow for a slice may lift, by the slice's ID (its own front's directory, say): each
    /// refused path must match one of these as well as one of `protected`.
    pub scope: Option<fn(&str) -> Vec<String>>,
    /// Per slice, the `--loosen` values an Allow for it carries; only where the scenario asks.
    pub loosen: BTreeMap<String, Vec<String>>,
    /// The gates the scenario signs off.
    pub signoff: Vec<String>,
}

impl OwnerTable {
    /// The act for a card, `(op, input)`, or `None` for a card the table does not know: the run stops as
    /// `needs-human`. A [`Card::CantTell`] has none either: the poll leaves it to the owner before it asks. A
    /// [`Card::Machine`] gets `machine`: it lets go the proof jobs the engine queued by then and approves nothing, and
    /// a display proof here is the agents' own tool, spawned with no window (specialists §8).
    pub fn act(&self, card: &Card) -> Option<(&'static str, Value)> {
        match card {
            Card::CantTell { .. } => None,
            Card::Machine { jobs } => (!jobs.is_empty()).then(|| ("machine", json!({}))),
            Card::Question { n, default, .. } => default.as_ref().map(|d| ("ask.answer", json!({"n": n, "text": d}))),
            Card::Quote { request, go, .. } => go.then(|| ("go", json!({"request": request}))),
            Card::Protected { id, paths, sha } => {
                if sha.len() < 8 || paths.is_empty() || !paths.iter().all(|p| self.allows(id, p)) {
                    return None;
                }
                let mut input = json!({"id": id, "paths": paths, "sha": sha8(sha)});
                if let Some(l) = self.loosen.get(id).filter(|l| !l.is_empty()) {
                    input["loosen"] = json!(l);
                }
                Some(("allow-protected", input))
            }
            Card::Gate { name } => self
                .signoff
                .iter()
                .any(|g| g == name)
                .then(|| ("signoff", json!({"gate": name}))),
        }
    }

    /// Whether an Allow for slice `id` may lift `path`.
    pub fn allows(&self, id: &str, path: &str) -> bool {
        let path = path.replace('\\', "/");
        // Only a plain relative path: `specialists/a/../../x` would match `specialists/a/**`.
        if path.starts_with('/') || path.contains(':') || path.split('/').any(|s| s.is_empty() || s == "." || s == "..")
        {
            return false;
        }
        let matches = |globs: &[String]| {
            globs.iter().any(|g| {
                globset::GlobBuilder::new(g)
                    .literal_separator(true)
                    .build()
                    .is_ok_and(|g| g.compile_matcher().is_match(&path))
            })
        };
        matches(&self.protected) && self.scope.is_none_or(|scope| matches(&scope(id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::state::{GateState, OwnerRequest, ProtectedRequest, RequestQuote};

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
    }

    #[test]
    fn acceptance_refuses_every_marker_but_the_agents_session() {
        assert!(forbidden_markers(&env(&[("CLAUDECODE", "1"), ("PATH", "/bin")])).is_empty());
        for m in marker_vars().into_iter().filter(|m| *m != "CLAUDECODE") {
            // Any value, an empty one included, marks the environment.
            for v in ["1", ""] {
                let found = forbidden_markers(&env(&[("CLAUDECODE", "1"), (m, v)]));
                assert_eq!(found, vec![m.to_string()], "{m}={v:?}");
            }
        }
    }

    #[test]
    fn acceptance_owner_vars_are_an_allowlist() {
        let harness = env(&[
            ("CLAUDECODE", "1"),
            ("CASTER_AGENT_SHELL", "1"),
            ("CLAUDE_CODE_ENTRYPOINT", "cli"),
            ("ANTHROPIC_API_KEY", "x"),
            ("GIT_DIR", "/elsewhere"),
            ("HOME", "/home/o"),
            ("TEMP", "/tmp"),
            ("PATH", "/usr/bin"),
            ("USERNAME", "someone"),
            ("CASTER_CONFIG", "/owner/config.toml"),
        ]);
        let bin = Path::new("/run/bin");
        let vars = owner_vars(&harness, bin, Path::new("/run/config.toml"), None);
        let names: Vec<&str> = vars.keys().map(String::as_str).collect();
        assert_eq!(names, ["CASTER_CONFIG", "HOME", "PATH", "TEMP", "USERNAME"]);
        assert_eq!(vars["USERNAME"], OWNER_USER);
        assert_eq!(vars["CASTER_CONFIG"], "/run/config.toml");
        assert_eq!(
            std::env::split_paths(&vars["PATH"]).next().unwrap(),
            bin,
            "the run's bin dir comes first"
        );
        let facts = EnvFacts::from_vars(vars.clone(), true, true);
        assert!(facts.agent_markers.is_empty());
        assert_eq!(facts.agent_writer(), None);
        let scripted = owner_vars(&harness, bin, Path::new("/c"), Some(Path::new("/run/agents.json")));
        assert_eq!(scripted["CASTER_ENGINE_FAKE_AGENTS"], "/run/agents.json");
    }

    #[test]
    fn acceptance_canary_caps_name_a_marker_or_the_agent_host() {
        let dir = Path::new(".");
        let (ok, why) = canary_caps(dir, &env(&[("CLAUDECODE", "1")]), || panic!("no walk with a marker"));
        assert!(ok && why.contains("CLAUDECODE"), "{why}");
        let (ok, why) = canary_caps(dir, &env(&[]), || Some("claude".into()));
        assert!(ok && why.contains("agent host claude"), "{why}");
        // The owner's terminal with no marker and no agent host: the canary fails, as the harness is for agents.
        let (ok, why) = canary_caps(dir, &env(&[("PATH", "/bin")]), || None);
        assert!(!ok && why.contains("owner_act granted"), "{why}");
    }

    #[test]
    fn acceptance_project_above_finds_a_caster_project() {
        let tmp = tempfile::tempdir().unwrap();
        let inner = tmp.path().join("a").join("b");
        std::fs::create_dir_all(&inner).unwrap();
        assert_eq!(project_above(&inner), None);
        std::fs::write(tmp.path().join("a").join("caster.toml"), "schema = 1\n").unwrap();
        assert_eq!(project_above(&inner), Some(tmp.path().join("a").join("caster.toml")));
    }

    fn question(n: u32, default: Option<&str>) -> Question {
        let mut q = Question::default();
        q.n = n;
        q.title = format!("t{n}");
        q.default = default.map(str::to_string);
        q
    }

    #[test]
    fn acceptance_cards_come_from_owner_state_and_open_questions() {
        let mut state = OwnerState::default();
        let mut r = OwnerRequest::default();
        r.id = "R2".into();
        let mut quote = RequestQuote::default();
        quote.tasks = 4;
        quote.go = true;
        r.quote = Some(quote);
        state.requests.push(r);
        let mut open = OwnerRequest::default();
        open.id = "R3".into();
        state.requests.push(open);
        let mut p = ProtectedRequest::default();
        p.id = "S1".into();
        p.paths = vec!["specialists/alpha/canon.md".into()];
        p.sha = "0123456789abcdef".into();
        state.protected.push(p);
        let mut g = GateState::default();
        g.name = "M1".into();
        g.covers = vec!["S1".into()];
        state.gates.push(g.clone());
        g.name = "M2".into();
        g.waiting_on = vec!["S2".into()];
        state.gates.push(g);
        let mut answered = question(1, Some("a"));
        answered.answer = Some("a".into());
        let cards = cards(
            &state,
            &[answered, question(2, Some("b")), question(3, None), question(4, None)],
            &BTreeMap::from([(4, "t4".to_string())]),
            None,
        );
        let labels: Vec<String> = cards.iter().map(Card::label).collect();
        assert_eq!(
            labels,
            [
                "question Q2 (t2)",
                "question Q3 (t3)",
                "cant_tell question Q4 (t4)",
                "quote R2 (4 tasks)",
                "protected S1 01234567",
                "gate M1"
            ]
        );
    }

    /// A review's `cant_tell` card is an open question `review record` added that no step lists: one an agent's
    /// `ask add` added, or one a step waits on, stays a question the table answers or stops on.
    #[test]
    fn acceptance_cant_tell_cards_are_review_questions_no_step_waits_on() {
        use caster_contracts::ledger::AskAdded;
        let added = |n: u32, op: &str| {
            let mut a = AskAdded::default();
            a.n = n;
            a.title = format!("t{n}");
            let mut l = LedgerLine::default();
            l.src.cli = Some(op.to_string());
            l.event = Event::AskAdded(a);
            l
        };
        let lines = vec![
            added(3, "review.record"),
            added(4, "review.record"),
            added(5, "ask.add"),
            added(6, "review.record"),
            added(7, "review.record"),
            added(7, "ask.add"),
        ];
        let mut waiting = StepRecord::default();
        waiting.questions = vec!["Q4".into()];
        let ids = cant_tell_questions(&lines, &[waiting]);
        assert_eq!(ids, BTreeMap::from([(3, "t3".to_string()), (6, "t6".to_string())]));
        let table = OwnerTable::default();
        // Q6 under another title than the one review record added is not the card it added.
        let mut renamed = question(6, None);
        renamed.title = "another".into();
        let cards = cards(
            &OwnerState::default(),
            &[question(3, None), question(5, None), renamed],
            &ids,
            None,
        );
        assert_eq!(
            cards,
            [
                Card::CantTell {
                    n: 3,
                    title: "t3".into()
                },
                Card::Question {
                    n: 5,
                    title: "t5".into(),
                    default: None
                },
                Card::Question {
                    n: 6,
                    title: "another".into(),
                    default: None
                }
            ]
        );
        assert_eq!(table.act(&cards[0]), None, "the table never answers for the owner");
        assert_eq!(cards[0].label(), "cant_tell question Q3 (t3)");
    }

    #[test]
    fn acceptance_owner_table_acts_only_on_what_it_knows() {
        let mut table = OwnerTable {
            protected: vec!["specialists/alpha/**".into()],
            ..OwnerTable::default()
        };
        let q = Card::Question {
            n: 2,
            title: "t".into(),
            default: Some("b".into()),
        };
        assert_eq!(table.act(&q), Some(("ask.answer", json!({"n": 2, "text": "b"}))));
        let no_default = Card::Question {
            n: 3,
            title: "t".into(),
            default: None,
        };
        assert_eq!(
            table.act(&no_default),
            None,
            "a question without a default needs a human"
        );
        let quote = Card::Quote {
            request: "R2".into(),
            tasks: 4,
            go: true,
        };
        assert_eq!(table.act(&quote), Some(("go", json!({"request": "R2"}))));
        let stuck = Card::Quote {
            request: "R2".into(),
            tasks: 4,
            go: false,
        };
        assert_eq!(table.act(&stuck), None);
        let sha = "0123456789abcdef".to_string();
        let inside = Card::Protected {
            id: "S1".into(),
            paths: vec!["specialists/alpha/canon.md".into()],
            sha: sha.clone(),
        };
        assert_eq!(
            table.act(&inside),
            Some((
                "allow-protected",
                json!({"id": "S1", "paths": ["specialists/alpha/canon.md"], "sha": "01234567"})
            ))
        );
        for paths in [
            vec!["specialists/alpha/canon.md", "caster.toml"],
            vec!["specialists/beta/canon.md"],
            vec!["specialists/alphabet/x.md"],
            vec!["specialists/alpha/../../caster.toml"],
            vec!["specialists/alpha/./canon.md"],
            vec!["/specialists/alpha/canon.md"],
            vec![],
        ] {
            let card = Card::Protected {
                id: "S1".into(),
                paths: paths.iter().map(|p| (*p).to_string()).collect(),
                sha: sha.clone(),
            };
            assert_eq!(table.act(&card), None, "{paths:?}");
        }
        let short = Card::Protected {
            id: "S1".into(),
            paths: vec!["specialists/alpha/canon.md".into()],
            sha: "0123".into(),
        };
        assert_eq!(table.act(&short), None, "an Allow binds to a sha8");
        table.loosen.insert("S1".into(), vec!["e1.max=2".into()]);
        assert_eq!(table.act(&inside).unwrap().1["loosen"], json!(["e1.max=2"]));
        let gate = Card::Gate { name: "M1".into() };
        assert_eq!(table.act(&gate), None);
        table.signoff.push("M1".into());
        assert_eq!(table.act(&gate), Some(("signoff", json!({"gate": "M1"}))));
    }

    /// The machine card of `status --full` (specialists §8) is a card the table lets go with `machine`, named by its
    /// jobs, so a job the engine queues later makes another card, acted on again; an empty one is no card.
    #[test]
    fn acceptance_owner_table_lets_the_machine_go_for_the_jobs_its_card_shows() {
        use caster_contracts::state::MachineJob;
        use chrono::TimeZone;
        let job = |slice: &str, minute: u32| {
            let mut j = MachineJob::default();
            j.slice = slice.into();
            j.since = chrono::Utc.with_ymd_and_hms(2026, 12, 13, 17, minute, 0).unwrap();
            j
        };
        let mut machine = MachineCard::default();
        assert_eq!(
            cards(&OwnerState::default(), &[], &BTreeMap::new(), Some(&machine)),
            [],
            "no job, no card"
        );
        machine.jobs.push(job("G1-S3", 20));
        machine.display = true;
        let first = cards(&OwnerState::default(), &[], &BTreeMap::new(), Some(&machine));
        assert_eq!(
            first,
            [Card::Machine {
                jobs: vec!["G1-S3@2026-12-13T17:20:00+00:00".into()]
            }]
        );
        assert_eq!(first[0].label(), "machine G1-S3@2026-12-13T17:20:00+00:00");
        let table = OwnerTable::default();
        assert_eq!(table.act(&first[0]), Some(("machine", json!({}))));
        machine.jobs.push(job("G1-S4", 25));
        let second = cards(&OwnerState::default(), &[], &BTreeMap::new(), Some(&machine));
        assert_ne!(
            second[0].label(),
            first[0].label(),
            "a job queued later is another card"
        );
        assert_eq!(table.act(&second[0]), Some(("machine", json!({}))));
        assert_eq!(table.act(&Card::Machine { jobs: Vec::new() }), None);
    }
}
