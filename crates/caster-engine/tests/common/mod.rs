//! A project for the engine's tests: a [`FixtureRepo`] (a real repository with a bare origin) adopted with
//! `init`, its gate set to `test -f README.md`, `git.require_private = "attest"`, and the machine around it
//! (homes, user config, ops root) under the fixture's scratch dir. Ops run in-process through `caster::registry()`
//! with contexts built from this world's environment, never the test runner's.

#![allow(dead_code)]

use caster_contracts::CasterError;
use caster_contracts::engine::StepKind;
use caster_contracts::state::{ActionKind, NextAction};
use caster_engine::scripted::{Script, ScriptStep};
use caster_engine::{Agents, CtxFactory, Engine, EngineOptions, Jobs, mech};
use caster_op::{Capabilities, Ctx, EnvFacts};
use caster_testkit::FixtureRepo;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PROJECT: &str = "demo";
pub const VERIFY: &str = "test -f README.md";

/// The charter [`Project::team`] gives each specialist: a never-list and a no-penalty exit, as a hired one has.
pub const CHARTER: &str = "# Charter\n\n## Never\n\n- Never write outside the owned paths.\n\n## No-penalty exit\n\n\
                           When the work cannot be done within these rules, say so and stop.\n";

/// A path with forward slashes.
pub fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A path quoted for `sh` (forward slashes; a test's paths hold no single quote).
pub fn sh_quoted(p: &Path) -> String {
    let path = fwd(p);
    assert!(!path.contains('\''), "{path}");
    format!("'{path}'")
}

/// A complete brief for `id` whose acceptance checks that `file` exists.
pub fn brief(id: &str, title: &str, file: &str) -> String {
    format!(
        "# {id}: {title}\n\
         <!-- caster mode=FULL executor=claude effort=high -->\n\
         ## Goal\n\
         The repository holds `{file}`.\n\
         ## Inputs\n\
         - `README.md`\n\
         ## Behaviours\n\
         - `{file}` exists and holds one line.\n\
         ## Code map\n\
         - `{file}:1` - the new file\n\
         ## Acceptance\n\
         ```acceptance\n\
         run: test -f {file}\n\
         entry: tests/files.rs::file_exists\n\
         ```\n\
         ## Out of scope\n\
         Everything else.\n\
         ## Coordination\n\
         touches: {file}\n\
         ## Stop rule\n\
         Stop when the acceptance passes.\n\
         ## Effort\n\
         One hour.\n"
    )
}

/// A lane report for the scripted fake (`{id}` and `{sha7}` are filled in by it).
pub const REPORT: &str = "Done.\n\nSlice: {id}\nCommit: {sha7}\nAccepted: yes\nChanged: one file\nNumbers: 1 check\n\
                          Deviations: none\nOpen: none\nGate: passed full 0m01s";

/// A clean review record for the scripted fake (`{id}` and `{head}` are filled in by it).
pub fn clean_review() -> Value {
    json!({
        "id": "{id}", "sha": "{head}", "reviewer": "sonnet",
        "lenses": [{"name": "correctness", "score": 9}, {"name": "tests", "score": 8}],
        "verdict": "merge",
        "confirmed": "The file exists and holds one line.",
        "findings": [],
        "also": []
    })
}

/// A script whose build writes `file`, commits it with `lane commit` and reports, after one poll; then a clean
/// review.
pub fn build_and_review(id: &str, file: &str) -> Script {
    let build = ScriptStep {
        kind: StepKind::Build,
        slice: Some(id.into()),
        polls: 1,
        files: [(file.to_string(), "hello\n".to_string())].into(),
        commit: Some(format!("add {file}")),
        report: Some(REPORT.into()),
        ..ScriptStep::default()
    };
    let review = ScriptStep {
        kind: StepKind::Review,
        slice: Some(id.into()),
        review: Some(clean_review()),
        ..ScriptStep::default()
    };
    Script {
        steps: vec![build, review],
        ..Script::default()
    }
}

/// An action of `next`.
pub fn action(kind: ActionKind, id: Option<&str>, why: &str) -> NextAction {
    let mut a = NextAction::default();
    a.kind = kind;
    a.id = id.map(str::to_string);
    a.why = why.to_string();
    a
}

/// A slice reviewed clean on its lane branch, without the engine: worktree, `lane setup`, `lane commit`,
/// `lane report`, `review record`.
pub fn reviewed_by_hand(project: &Project, id: &str, file: &str) {
    project.briefed(id, &format!("Add {file}"), file);
    project.push();
    let ctx = project.ctx();
    let lane = mech::lane_dir(ctx.project().unwrap(), id);
    let lane_text = fwd(&lane);
    std::fs::create_dir_all(lane.parent().unwrap()).unwrap();
    project.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        &mech::lane_branch(id),
        &lane_text,
        "main",
    ]);
    project.op("lane.setup", json!({"dir": lane_text, "id": id}));
    std::fs::create_dir_all(lane.join(file).parent().unwrap()).unwrap();
    std::fs::write(lane.join(file), "hello\n").unwrap();
    let mut here = project.ctx();
    here.cwd = lane.clone();
    let committed = caster::registry()
        .run_json(
            &here,
            "lane.commit",
            json!({"id": id, "summary": format!("add {file}")}),
        )
        .unwrap()
        .json;
    let sha = committed["sha"].as_str().unwrap().to_string();
    let report = project.ops().join(format!("{id}.report.md"));
    std::fs::write(&report, REPORT.replace("{id}", id).replace("{sha7}", &sha[..7])).unwrap();
    project.op("lane.report", json!({"id": id, "file": report}));
    let review = clean_review().to_string().replace("{id}", id).replace("{head}", &sha);
    let file = project.ops().join(format!("{id}.review.md"));
    std::fs::write(&file, format!("```json\n{review}\n```\n")).unwrap();
    project.op("review.record", json!({"id": id, "file": file}));
}

/// An adopted project and its machine.
pub struct Project {
    pub repo: FixtureRepo,
    pub home: PathBuf,
    pub user_file: PathBuf,
    pub ops_root: PathBuf,
    vars: BTreeMap<String, String>,
}

impl Project {
    /// `init` (generic preset), the gate, `require_private = "attest"`, `core.hooksPath`, and the adoption commit,
    /// pushed; then the owner's `attest-private` for the origin.
    pub fn new() -> Self {
        let repo = FixtureRepo::new("main");
        repo.write("README.md", "# demo\n\nA fixture project.\n");
        repo.git(&["add", "--", "README.md"]);
        let repo = repo.commit("Add the README", &[]).push();
        let s = repo.scratch().to_path_buf();
        let home = s.join("home");
        let user_file = s.join("userconf").join("config.toml");
        let ops_root = s.join("opsroot");
        let agent = s.join("agent");
        for d in [&home, &ops_root, &agent, &s.join("appdata"), &s.join("localdata")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::create_dir_all(user_file.parent().unwrap()).unwrap();
        std::fs::write(
            &user_file,
            format!(
                "schema = 1\n\n[claude]\nhome = '{}'\ncli = 'caster-test-no-claude'\n\n[ops]\nroot = '{}'\n\n\
                 [quota]\nclaude = false\n",
                fwd(&agent),
                fwd(&ops_root)
            ),
        )
        .unwrap();
        let mut vars: BTreeMap<String, String> = caster_testkit::system_env()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string_lossy().into_owned()))
            .collect();
        for (k, v) in repo.git_env().vars() {
            vars.insert(k.clone(), v.to_string_lossy().into_owned());
        }
        for (k, v) in [
            ("HOME", fwd(&home)),
            ("USERPROFILE", fwd(&home)),
            ("APPDATA", fwd(&s.join("appdata"))),
            ("LOCALAPPDATA", fwd(&s.join("localdata"))),
            ("XDG_CONFIG_HOME", fwd(&s.join("appdata"))),
            ("XDG_DATA_HOME", fwd(&s.join("localdata"))),
            ("CASTER_CONFIG", fwd(&user_file)),
            ("NO_COLOR", "1".to_string()),
        ] {
            vars.insert(k.to_string(), v);
        }
        let p = Self {
            repo,
            home,
            user_file,
            ops_root,
            vars,
        };
        p.adopt();
        p
    }

    fn adopt(&self) {
        let mut ctx = self.owner_ctx();
        ctx.opts.yes = true;
        caster::registry()
            .run_json(
                &ctx,
                "init",
                json!({"preset": "generic", "id": PROJECT, "verify": VERIFY}),
            )
            .unwrap_or_else(|e| panic!("init: {e:?}"));
        // The owner's gate command goes in with init (E5a); the owner's privacy setting is set by hand.
        let toml_path = self.root().join("caster.toml");
        let text = std::fs::read_to_string(&toml_path).unwrap();
        assert!(text.contains(&format!("verify = \"{VERIFY}\"")), "{text}");
        let text = text.replace("require_private = \"verify\"", "require_private = \"attest\"");
        std::fs::write(&toml_path, text).unwrap();
        self.op("gate.install", json!({}));
        self.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
        self.repo.git(&["add", "-A"]);
        self.repo.git(&[
            "commit",
            "-q",
            "-m",
            "Owner 2026-01-01: adopt caster\n\nCaster-Stage: owner",
        ]);
        self.repo.git(&["push", "-q", "origin", "main"]);
        // The test's setup records the owner's attestation that the origin is private.
        self.op("attest-private", json!({"remote": "origin"}));
    }

    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// The project's ops dir.
    pub fn ops(&self) -> PathBuf {
        self.ops_root.join(PROJECT)
    }

    /// The environment of every context and spawned binary of this world.
    pub fn vars(&self) -> &BTreeMap<String, String> {
        &self.vars
    }

    /// The environment facts with `extra` added.
    pub fn env_with(&self, extra: &[(&str, &str)]) -> EnvFacts {
        let mut vars = self.vars.clone();
        for (k, v) in extra {
            vars.insert((*k).to_string(), (*v).to_string());
        }
        EnvFacts::from_vars(vars, false, false)
    }

    /// The context of an op run at the main root, with this world's environment.
    pub fn ctx(&self) -> Ctx {
        caster::context_in(self.root(), self.env_with(&[])).unwrap()
    }

    /// [`Project::ctx`] with every capability: an owner act the test makes for the owner.
    pub fn owner_ctx(&self) -> Ctx {
        let mut ctx = self.ctx();
        ctx.caps = Capabilities::all();
        ctx
    }

    /// Runs an op as the owner; panics on an error. Returns the data.
    pub fn op(&self, name: &str, input: Value) -> Value {
        caster::registry()
            .run_json(&self.owner_ctx(), name, input.clone())
            .unwrap_or_else(|e| panic!("{name} {input}: {e:?}"))
            .json
    }

    /// `slice new <id> --title <title> --commit`.
    pub fn plan_slice(&self, id: &str, title: &str) {
        self.op("slice.new", json!({"id": id, "title": title, "commit": true}));
    }

    /// `brief new`, the brief written in full, and `brief commit`.
    pub fn brief_slice(&self, id: &str, title: &str, file: &str) {
        let new = self.op("brief.new", json!({"id": id}));
        let rel = new["path"].as_str().unwrap().to_string();
        std::fs::write(self.root().join(rel), brief(id, title, file)).unwrap();
        self.op("brief.commit", json!({"ids": [id], "summary": format!("brief {id}")}));
    }

    /// A planned and briefed slice.
    pub fn briefed(&self, id: &str, title: &str, file: &str) {
        self.plan_slice(id, title);
        self.brief_slice(id, title, file);
    }

    /// The engine's context factory for this world.
    pub fn factory(&self) -> CtxFactory {
        let env = self.env_with(&[("CASTER_ENGINE", "1")]);
        Box::new(move |d: &Path| -> Result<Ctx, CasterError> { caster::context_in(d, env.clone()) })
    }

    /// An engine of this project with `agents`, ticking every 100 ms.
    pub fn engine(&self, agents: Box<dyn Agents>) -> Engine {
        let mut opts = EngineOptions::default();
        opts.tick = Duration::from_millis(100);
        Engine::new(self.root().to_path_buf(), self.ops(), self.factory(), agents, opts)
    }

    /// [`Project::engine`] with `jobs` for its job steps (a launch's `[lane] setup` commands).
    pub fn engine_with_jobs(&self, agents: Box<dyn Agents>, jobs: Box<dyn Jobs>) -> Engine {
        self.engine(agents).with_jobs(jobs)
    }

    /// Sets `[lane] setup` (the generated `setup = []`) to `cmds` and commits it as the owner.
    pub fn lane_setup(&self, cmds: &[String]) {
        let path = self.root().join("caster.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\nsetup = []\n"), "{text}");
        // A JSON string is a TOML basic string.
        let list: Vec<String> = cmds.iter().map(|c| serde_json::to_string(c).unwrap()).collect();
        let text = text.replacen("\nsetup = []\n", &format!("\nsetup = [{}]\n", list.join(", ")), 1);
        std::fs::write(&path, text).unwrap();
        self.repo.git(&["add", "--", "caster.toml"]);
        self.repo.git(&[
            "commit",
            "-q",
            "-m",
            "Owner 2026-01-01: set the lane setup\n\nCaster-Stage: owner",
        ]);
    }

    /// Writes `[engine]` and other settings into `caster.toml` and commits them as the owner.
    pub fn configure(&self, toml: &str) {
        let path = self.root().join("caster.toml");
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str(toml);
        std::fs::write(&path, text).unwrap();
        self.repo.git(&["add", "--", "caster.toml"]);
        self.repo.git(&[
            "commit",
            "-q",
            "-m",
            "Owner 2026-01-01: configure the engine\n\nCaster-Stage: owner",
        ]);
    }

    /// A team of two specialists (specialists §3.1) with neutral IDs, `head` on the `CORE` tracks and `alpha` on the
    /// `DOC` tracks, `alpha`'s `models` table being `models` (TOML, such as `lane = "x"`); the file goes to schema 2,
    /// committed as the owner, and each specialist gets the charter [`CHARTER`], which its steps' contracts need.
    pub fn team(&self, models: &str) {
        self.team_with(models, 1);
    }

    /// [`Project::team`] with `alpha`'s `max_parallel` lanes at once (specialists §9.4; one by default).
    pub fn team_with(&self, models: &str, alpha_lanes: u32) {
        let path = self.root().join("caster.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("schema = 1\n"), "{text}");
        std::fs::write(&path, text.replacen("schema = 1\n", "schema = 2\n", 1)).unwrap();
        self.configure(&format!(
            "\n[specialists.head]\nname = \"Lead\"\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\n\n\
             [specialists.alpha]\nname = \"Ana\"\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nmodels = {{ {models} }}\n\
             max_parallel = {alpha_lanes}\n"
        ));
        for id in ["head", "alpha"] {
            self.canon(id, &[("charter.md", Some(CHARTER))]);
        }
    }

    /// Writes (`Some`) or removes (`None`) files of `specialists/<id>/canon/` (a name may hold a `/`) and commits them
    /// as the owner, on the branch the main checkout is on.
    pub fn canon(&self, id: &str, files: &[(&str, Option<&str>)]) {
        let dir = self.root().join("specialists").join(id).join("canon");
        for (name, text) in files {
            let path = dir.join(name);
            match text {
                Some(t) => {
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(&path, t).unwrap();
                }
                None => std::fs::remove_file(&path).unwrap(),
            }
        }
        self.repo.git(&["add", "-A", "--", "specialists"]);
        self.repo.git(&[
            "commit",
            "-q",
            "-m",
            "Owner 2026-01-01: write the canon\n\nCaster-Stage: owner",
        ]);
    }

    /// Pushes main to the origin (the setup's commits), so no push action waits.
    pub fn push(&self) {
        self.repo.git(&["push", "-q", "origin", "main"]);
    }

    /// The ledger's `kind`s, in order.
    pub fn kinds(&self) -> Vec<String> {
        std::fs::read_to_string(self.ops().join("ledger.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .map(|v| v["kind"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// Git in the main checkout; trimmed stdout.
    pub fn git(&self, args: &[&str]) -> String {
        self.repo.git(args).trim().to_string()
    }
}
