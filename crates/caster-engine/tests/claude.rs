//! The agent steps of brief E1c through `ClaudeAgents`: brief, build and review as `claude -p` sessions whose
//! `claude` is the `fake-exec` binary, playing a queue of scripted runs (`FAKE_EXEC_QUEUE`), with real ops in a
//! real repository. No test starts the real `claude`: every engine here is given `fake-exec` as its CLI.

mod common;

use caster_contracts::engine::{StepCost, StepKind, StepRecord, StepState};
use caster_contracts::ledger::Role;
use caster_engine::claude::{CONTINUE, role_tools};
use caster_engine::{ClaudeAgents, CtxFactory, Engine, EngineOptions, mech, process_matches};
use caster_state::engine as files;
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const S1: &str = "G1-S1";
const FILE: &str = "src/greeting.txt";

/// The fake `claude`.
fn fake_exec() -> String {
    fwd(&caster_testkit::built_bin("fake-exec"))
}

/// The runs the fake plays, in order: `<name>.jsonl` scripts and their `<name>.env` settings.
struct Queue {
    dir: PathBuf,
}

impl Queue {
    fn new(project: &Project) -> Self {
        let dir = project.repo.scratch().join("queue");
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn push(&self, name: &str, lines: &[Value], env: &[(&str, String)]) {
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        std::fs::write(self.dir.join(format!("{name}.jsonl")), text.join("\n") + "\n").unwrap();
        let env: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        std::fs::write(self.dir.join(format!("{name}.env")), env.join("\n")).unwrap();
    }

    /// The file the run `name` dumps its arguments and environment to (`FAKE_EXEC_ENV_FILE`).
    fn dump(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.dump.json"))
    }

    fn read_dump(&self, name: &str) -> Value {
        let path = self.dump(name);
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
            .unwrap()
    }

    fn left(&self) -> usize {
        std::fs::read_dir(&self.dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
            .count()
    }
}

fn init() -> Value {
    json!({"type": "system", "subtype": "init", "session_id": "{session}", "cwd": "{cwd}", "note": "{prompt}"})
}

fn said(text: &str) -> Value {
    json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
}

/// A successful result message: `text` as its final message, `structured` as its structured output.
fn result(text: &str, structured: Option<Value>) -> Value {
    let mut v = json!({
        "type": "result", "subtype": "success", "is_error": false, "session_id": "{session}", "num_turns": 3,
        "result": text, "total_cost_usd": 0.25,
        "usage": {"input_tokens": 1000, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 500,
                  "output_tokens": 200}
    });
    if let Some(s) = structured {
        v["structured_output"] = s;
    }
    v
}

const REPORT_AT_HEAD: &str = "Slice: G1-S1\nCommit: {head}\nAccepted: yes\nChanged: src/greeting.txt (+1 -0)\n\
                              Numbers: 1 check\nDeviations: none\nOpen: none\nGate: passed full 0m01s";

/// The settings of a build run that commits the greeting as a lane commit.
fn commit_env() -> Vec<(&'static str, String)> {
    vec![
        ("FAKE_EXEC_COMMIT", FILE.to_string()),
        ("FAKE_EXEC_COMMIT_MESSAGE", format!("{S1}: add the greeting")),
    ]
}

/// An engine of the project with `agents`, its environment pointing the fake at `queue`.
fn engine_for(project: &Project, agents: ClaudeAgents, queue: &Queue) -> Engine {
    let q = fwd(&queue.dir);
    let env = project.env_with(&[("CASTER_ENGINE", "1"), ("FAKE_EXEC_QUEUE", q.as_str())]);
    let factory: CtxFactory = Box::new(move |d: &Path| caster::context_in(d, env.clone()));
    let mut opts = EngineOptions::default();
    opts.tick = Duration::from_millis(100);
    Engine::new(
        project.root().to_path_buf(),
        project.ops(),
        factory,
        Box::new(agents),
        opts,
    )
}

fn agents() -> ClaudeAgents {
    ClaudeAgents::new(fake_exec())
}

fn summary(steps: &[StepRecord]) -> Vec<(String, StepState, Option<String>)> {
    steps
        .iter()
        .map(|s| (s.step.clone(), s.state, s.error.clone()))
        .collect()
}

/// Whether the `fake-exec` whose pid is in `pid_file` has ended, waiting up to 5 s. A process that holds the pid
/// now but is not `fake-exec` took the pid over: Windows reuses pids quickly.
fn fake_exec_gone(pid_file: &Path) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let pid: u32 = std::fs::read_to_string(pid_file).unwrap().trim().parse().unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let mut sys = System::new().unwrap();
        let p = Pid::from_u32(pid);
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), true, ProcessRefreshKind::nothing());
        let fake = sys
            .process(p)
            .is_some_and(|x| x.name().to_string_lossy().starts_with("fake-exec"));
        if !fake || !process_matches(Some(pid), None) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Ticks until `ok` holds for the step records (at most `secs`); the records.
fn tick_until(engine: &mut Engine, project: &Project, what: &str, secs: u64, ok: impl Fn(&[StepRecord]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        engine.tick().unwrap_or_else(|e| panic!("tick: {e:?}"));
        let steps = files::read_steps(&project.ops());
        if ok(&steps) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: {:#?}", summary(&steps));
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The first step of a kind.
fn first(project: &Project, kind: StepKind) -> Option<StepRecord> {
    files::read_steps(&project.ops()).into_iter().find(|s| s.kind == kind)
}

fn ended(project: &Project, kind: StepKind) -> impl Fn(&[StepRecord]) -> bool + '_ {
    move |_| first(project, kind).is_some_and(|s| s.state.is_final())
}

/// The stream lines of a step.
fn stream(project: &Project, step: &str) -> Vec<Value> {
    std::fs::read_to_string(files::stream_path(&project.ops(), step))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn of_type<'a>(lines: &'a [Value], kind: &str) -> Vec<&'a Value> {
    lines.iter().filter(|l| l["type"] == kind).collect()
}

/// The ledger lines of a kind.
fn ledger(project: &Project, kind: &str) -> Vec<Value> {
    std::fs::read_to_string(project.ops().join("ledger.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|l| l["kind"] == kind)
        .collect()
}

/// A slice built on its lane branch without the engine, and not yet reviewed: worktree, `lane setup`,
/// `lane commit`, `lane report`. Returns the lane's head.
fn built_by_hand(project: &Project, id: &str, file: &str) -> String {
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
    let sha = caster::registry()
        .run_json(
            &here,
            "lane.commit",
            json!({"id": id, "summary": format!("add {file}")}),
        )
        .unwrap()
        .json["sha"]
        .as_str()
        .unwrap()
        .to_string();
    let report = project.ops().join(format!("{id}.report.md"));
    std::fs::write(&report, REPORT.replace("{id}", id).replace("{sha7}", &sha[..7])).unwrap();
    project.op("lane.report", json!({"id": id, "file": report}));
    sha
}

/// A review whose `id`, `sha` and `reviewer` the engine fills in.
fn review_without_ids() -> Value {
    let mut r = clean_review();
    let o = r.as_object_mut().unwrap();
    o.remove("id");
    o.insert("sha".into(), json!(""));
    o.insert("reviewer".into(), json!(""));
    r
}

#[test]
fn build_step_records_the_lane_report() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", FILE);
    project.push();
    let queue = Queue::new(&project);
    queue.push(
        "01-build",
        &[init(), said("Building."), result(REPORT_AT_HEAD, None)],
        &commit_env(),
    );
    let mut engine = engine_for(&project, agents(), &queue);
    let _guard = engine.open().unwrap();
    tick_until(
        &mut engine,
        &project,
        "the build ends",
        120,
        ended(&project, StepKind::Build),
    );

    let build = first(&project, StepKind::Build).unwrap();
    assert_eq!(build.state, StepState::Done, "{build:#?}");
    let lane = mech::lane_dir(project.ctx().project().unwrap(), S1);
    let head = project.git(&["-C", &fwd(&lane), "rev-parse", "HEAD"]);
    assert_eq!(
        project.git(&["-C", &fwd(&lane), "log", "-1", "--format=%s"]),
        "G1-S1: add the greeting"
    );
    assert_eq!(
        build.result,
        format!("build {S1}: report recorded (accepted yes, commit {})", &head[..7])
    );
    // The final message went to `lane report`: the ledger has the report, at the lane's head.
    let reported = ledger(&project, "lane.reported");
    assert_eq!(reported.len(), 1, "{reported:#?}");
    assert_eq!(reported[0]["id"], S1);
    assert_eq!(reported[0]["report"]["sha"], head.as_str());
    assert_eq!(reported[0]["report"]["accepted"], "yes");
    // The cost is the result's, and it is on the step's `step.ended` line too.
    let mut cost = StepCost::default();
    cost.usd_estimate = 0.25;
    cost.input = 1100;
    cost.output = 200;
    cost.cache_read = 500;
    assert_eq!(build.cost, Some(cost));
    let agent = build.agent.unwrap();
    assert_eq!(
        (agent.role, agent.session_id.as_str()),
        (Role::Lane, "fake-session-0001")
    );
    assert_eq!(agent.cwd, fwd(&lane));
    let ended_line = ledger(&project, "step.ended")
        .into_iter()
        .find(|l| l["step"] == build.step.as_str())
        .unwrap();
    assert_eq!(ended_line["cost"]["usd_estimate"], 0.25);
    assert_eq!(ended_line["cost"]["input"], 1100);
    // The prompt on stdin was `lane plan`'s.
    let plan = project.op("lane.plan", json!({"id": S1}));
    assert_eq!(
        of_type(&stream(&project, &build.step), "system")[0]["note"],
        plan["prompt"]
    );
}

#[test]
fn review_step_records_the_structured_review() {
    let project = Project::new();
    let head = built_by_hand(&project, S1, FILE);
    let queue = Queue::new(&project);
    queue.push(
        "01-review",
        &[init(), said("Reviewing."), result("Done.", Some(review_without_ids()))],
        &[],
    );
    let mut engine = engine_for(&project, agents(), &queue);
    let _guard = engine.open().unwrap();
    tick_until(
        &mut engine,
        &project,
        "the review ends",
        120,
        ended(&project, StepKind::Review),
    );

    let review = first(&project, StepKind::Review).unwrap();
    assert_eq!(review.state, StepState::Done, "{review:#?}");
    assert_eq!(
        review.result,
        format!("review {S1}: merge at {}, 0 finding(s)", &head[..7])
    );
    assert_eq!(
        review.agent.as_ref().unwrap().cwd,
        fwd(&mech::lane_dir(project.ctx().project().unwrap(), S1))
    );
    // The structured output went to `review record`, its id, sha and reviewer filled in.
    let recorded = ledger(&project, "review.recorded");
    assert_eq!(recorded.len(), 1, "{recorded:#?}");
    assert_eq!(
        (&recorded[0]["id"], &recorded[0]["sha"], &recorded[0]["reviewer"]),
        (&json!(S1), &json!(head), &json!("sonnet"))
    );
    let shown = project.op("review.show", json!({"id": S1}));
    assert_eq!(shown["review"]["verdict"], "merge", "{shown:#}");
    // The prompt on stdin was the review packet's.
    let packet = project.op("review.packet", json!({"id": S1}));
    assert_eq!(
        of_type(&stream(&project, &review.step), "system")[0]["note"],
        packet["prompt"]
    );
}

#[test]
fn brief_step_writes_lints_sends_findings_back_and_commits() {
    let project = Project::new();
    project.plan_slice(S1, "Add the greeting");
    project.push();
    let good = brief(S1, "Add the greeting", FILE);
    let placeholder = good.replace("# G1-S1: Add the greeting", "# G1-S1: <title>");
    let queue = Queue::new(&project);
    queue.push(
        "01-brief",
        &[init(), result("Here it is.", Some(json!({"brief": placeholder})))],
        &[],
    );
    queue.push(
        "02-brief-again",
        &[init(), result("{prompt}", Some(json!({"brief": good})))],
        &[],
    );
    let mut engine = engine_for(&project, agents(), &queue);
    let _guard = engine.open().unwrap();
    tick_until(
        &mut engine,
        &project,
        "the brief ends",
        120,
        ended(&project, StepKind::Brief),
    );

    let step = first(&project, StepKind::Brief).unwrap();
    assert_eq!(step.state, StepState::Done, "{step:#?}");
    assert!(
        step.result
            .starts_with(&format!("brief {S1}: written, lint clean, committed ")),
        "{}",
        step.result
    );
    // The first brief's lint findings went back once, by `--resume`; the second brief was committed.
    let lines = stream(&project, &step.step);
    let inits = of_type(&lines, "system");
    assert_eq!(inits.len(), 2, "two runs of one session: {lines:#?}");
    let first_prompt = inits[0]["note"].as_str().unwrap();
    assert!(
        first_prompt.starts_with(&format!("Write the brief of slice {S1}: Add the greeting.")),
        "{first_prompt}"
    );
    assert!(
        first_prompt.contains("## Acceptance"),
        "the skeleton's sections: {first_prompt}"
    );
    let sent_back = inits[1]["note"].as_str().unwrap();
    assert!(
        sent_back.contains(&format!("`caster brief lint {S1}` found")),
        "{sent_back}"
    );
    assert!(sent_back.contains("PLACEHOLDER"), "{sent_back}");
    let rel = project.op("brief.show", json!({"id": S1}))["path"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        project.git(&["show", &format!("HEAD:{rel}")]).replace("\r\n", "\n"),
        good.trim_end()
    );
    let subject = project.git(&["log", "-1", "--format=%s"]);
    assert!(
        subject.contains(S1) && subject.contains("Add the greeting"),
        "{subject}"
    );
    assert!(
        project.git(&["status", "--porcelain", "--", &rel]).is_empty(),
        "the brief is committed"
    );
    assert_eq!(step.cost.as_ref().map(|c| c.usd_estimate), Some(0.5), "both runs count");
}

#[test]
fn step_argv_env_and_token_follow_the_role() {
    let project = Project::new();
    built_by_hand(&project, S1, FILE);
    let queue = Queue::new(&project);
    queue.push(
        "01-review",
        &[init(), result("Done.", Some(review_without_ids()))],
        &[("FAKE_EXEC_ENV_FILE", fwd(&queue.dump("01-review")))],
    );
    let mut engine = engine_for(&project, agents(), &queue);
    let _guard = engine.open().unwrap();
    tick_until(
        &mut engine,
        &project,
        "the review ends",
        120,
        ended(&project, StepKind::Review),
    );
    let review = first(&project, StepKind::Review).unwrap();
    assert_eq!(review.state, StepState::Done, "{review:#?}");

    let dump = queue.read_dump("01-review");
    let args: Vec<String> = dump["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect();
    let agent = review.agent.clone().unwrap();
    let session = args[5].clone();
    let ops = project.ops();
    let shown = |a: &String| {
        if a.starts_with('{') {
            "<schema>".to_string()
        } else if a.replace('\\', "/").ends_with("/engine/contracts/review.md") {
            "<contract>".to_string()
        } else {
            a.clone()
        }
    };
    assert_eq!(
        args.iter().map(shown).collect::<Vec<_>>(),
        [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--session-id",
            &session,
            "--agent",
            "caster:reviewer",
            "--model",
            "sonnet",
            "--permission-mode",
            "dontAsk",
            "--allowedTools",
            "Read,Grep,Glob,Bash",
            "--max-turns",
            "60",
            "--json-schema",
            "<schema>",
            "--append-system-prompt-file",
            "<contract>",
        ]
    );
    assert_eq!(
        std::fs::read_to_string(&args[19]).unwrap(),
        std::fs::read_to_string(files::dir(&ops).join("contracts").join("review.md")).unwrap()
    );
    // The session is a fresh UUID, picked before the spawn.
    let parts: Vec<usize> = session.split('-').map(str::len).collect();
    assert_eq!(parts, [8, 4, 4, 4, 12], "{session}");
    let schema: Value = serde_json::from_str(&args[17]).unwrap();
    assert_eq!(schema["title"], "Review");
    assert!(
        std::fs::read_to_string(files::dir(&ops).join("contracts").join("review.md"))
            .unwrap()
            .starts_with("# Engine step: review\n")
    );
    // The environment: the role, the step, the one-time token, two cargo jobs, and no API key.
    let env = dump["env"].as_object().unwrap();
    let get = |k: &str| env.get(k).and_then(Value::as_str).map(str::to_string);
    assert_eq!(get("CASTER_ROLE").as_deref(), Some("reviewer"));
    assert_eq!(get("CASTER_ENGINE_STEP"), Some(review.step.clone()));
    assert_eq!(get("CARGO_BUILD_JOBS").as_deref(), Some("2"));
    assert_eq!(
        get("CASTER_ENGINE").as_deref(),
        Some("1"),
        "the agent marker reaches the step"
    );
    assert!(!env.keys().any(|k| k.eq_ignore_ascii_case("ANTHROPIC_API_KEY")));
    let nonce = get("CASTER_STEP_TOKEN").expect("a step token");
    assert_eq!(nonce.len(), 32, "{nonce}");
    // The token was written before the spawn; nothing consumed it (the fake runs no hook).
    let token: Value = serde_json::from_str(
        &std::fs::read_to_string(ops.join("engine/tokens").join(format!("{nonce}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(
        (&token["step"], &token["role"], &token["slice"], &token["worktree"]),
        (&json!(review.step), &json!("reviewer"), &json!(S1), &json!(agent.cwd))
    );
    let created = chrono::DateTime::parse_from_rfc3339(token["created"].as_str().unwrap()).unwrap();
    let expires = chrono::DateTime::parse_from_rfc3339(token["expires"].as_str().unwrap()).unwrap();
    assert_eq!((expires - created).num_minutes(), 10);
    assert_eq!(
        fwd(Path::new(dump["cwd"].as_str().unwrap())).to_lowercase(),
        agent.cwd.to_lowercase(),
        "the review runs in the lane's worktree"
    );
    // The roles' tools: the lane writes in its worktree, the others write nothing.
    let lane = role_tools(Role::Lane).unwrap();
    assert!(
        lane.contains(&"Write".to_string()) && lane.contains(&"Edit".to_string()),
        "{lane:?}"
    );
    for role in [Role::BriefWriter, Role::Reviewer] {
        let tools = role_tools(role).unwrap();
        assert_eq!(tools, ["Read", "Grep", "Glob", "Bash"], "{role:?}");
    }
}

#[test]
fn bad_output_is_sent_back_once_then_fails() {
    let project = Project::new();
    built_by_hand(&project, S1, FILE);
    let bad = json!({"verdict": "ship it", "lenses": []});
    let queue = Queue::new(&project);
    queue.push("01-review", &[init(), result("First.", Some(bad.clone()))], &[]);
    queue.push(
        "02-review-again",
        &[init(), result("Second.", Some(bad))],
        &[("FAKE_EXEC_ENV_FILE", fwd(&queue.dump("02")))],
    );
    let mut engine = engine_for(&project, agents(), &queue);
    let _guard = engine.open().unwrap();
    tick_until(
        &mut engine,
        &project,
        "the review ends",
        120,
        ended(&project, StepKind::Review),
    );

    let review = first(&project, StepKind::Review).unwrap();
    assert_eq!(review.state, StepState::Failed, "{review:#?}");
    let error = review.error.clone().unwrap();
    assert!(
        error.contains("sent back once") && error.contains("review record"),
        "{error}"
    );
    assert!(ledger(&project, "review.recorded").is_empty());
    let inits = stream(&project, &review.step);
    let inits = of_type(&inits, "system");
    assert_eq!(inits.len(), 2, "one send-back");
    let sent_back = inits[1]["note"].as_str().unwrap();
    assert!(
        sent_back.starts_with("`caster review record` refused your output: "),
        "{sent_back}"
    );
    let session = review.agent.as_ref().map(|a| a.session_id.clone()).unwrap();
    let args = queue.read_dump("02")["args"].clone();
    assert_eq!(args[1], "--resume", "{args}");
    assert_eq!(args[2], session.as_str(), "the same session: {args}");

    // A result with is_error, or a subtype other than success, fails the step at once: nothing goes back.
    let project = Project::new();
    project.briefed(S1, "Add the greeting", FILE);
    project.push();
    let queue = Queue::new(&project);
    let mut cut = result("Reached the turn limit.", None);
    cut["subtype"] = json!("error_max_turns");
    cut["is_error"] = json!(true);
    queue.push("01-build", &[init(), cut], &[]);
    queue.push("02-never", &[init(), result(REPORT_AT_HEAD, None)], &[]);
    let mut engine = engine_for(&project, agents(), &queue);
    let _guard = engine.open().unwrap();
    tick_until(
        &mut engine,
        &project,
        "the build ends",
        120,
        ended(&project, StepKind::Build),
    );
    let build = first(&project, StepKind::Build).unwrap();
    assert_eq!(build.state, StepState::Failed);
    assert_eq!(
        build.error.as_deref(),
        Some("the session ended with error_max_turns, is_error: Reached the turn limit.")
    );
    assert_eq!(of_type(&stream(&project, &build.step), "system").len(), 1, "no resume");
    assert!(ledger(&project, "lane.reported").is_empty());
}

#[test]
fn a_stall_is_resumed_once_then_fails() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", FILE);
    project.push();
    let queue = Queue::new(&project);
    for (name, pid) in [("01-build", "01.pid"), ("02-build-resumed", "02.pid")] {
        queue.push(
            name,
            &[init(), said("Thinking."), result(REPORT_AT_HEAD, None)],
            &[
                ("FAKE_EXEC_DELAY_MS", "60000".into()),
                ("FAKE_EXEC_PID_FILE", fwd(&queue.dir.join(pid))),
                ("FAKE_EXEC_ENV_FILE", fwd(&queue.dump(name))),
            ],
        );
    }
    let mut agents = agents();
    agents.stall = Some(Duration::from_millis(1500));
    let mut engine = engine_for(&project, agents, &queue);
    let _guard = engine.open().unwrap();
    tick_until(
        &mut engine,
        &project,
        "the build ends",
        120,
        ended(&project, StepKind::Build),
    );

    let build = first(&project, StepKind::Build).unwrap();
    assert_eq!(build.state, StepState::Failed, "{build:#?}");
    assert!(
        build.error.as_deref().unwrap().starts_with("stalled twice"),
        "{build:#?}"
    );
    let lines = stream(&project, &build.step);
    let inits = of_type(&lines, "system");
    assert_eq!(inits.len(), 2, "one resume: {lines:#?}");
    assert_eq!(inits[1]["note"], CONTINUE);
    let resumed = queue.read_dump("02-build-resumed");
    assert_eq!(resumed["args"][1], "--resume");
    assert_eq!(resumed["env"]["CLAUDE_CODE_RESUME_INTERRUPTED_TURN"], "1");
    assert!(
        resumed["env"].get("CASTER_STEP_TOKEN").is_none(),
        "a resume carries no token"
    );
    for pid in ["01.pid", "02.pid"] {
        assert!(
            fake_exec_gone(&queue.dir.join(pid)),
            "the stalled process of {pid} was killed"
        );
    }
}

#[test]
fn a_step_past_its_timeout_fails() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", FILE);
    project.push();
    let queue = Queue::new(&project);
    queue.push(
        "01-build",
        &[init(), result(REPORT_AT_HEAD, None)],
        &[
            ("FAKE_EXEC_DELAY_MS", "60000".into()),
            ("FAKE_EXEC_PID_FILE", fwd(&queue.dir.join("01.pid"))),
        ],
    );
    queue.push("02-never", &[init(), result(REPORT_AT_HEAD, None)], &[]);
    let mut agents = agents();
    agents.timeout = Some(Duration::from_secs(2));
    let mut engine = engine_for(&project, agents, &queue);
    let _guard = engine.open().unwrap();
    let started = Instant::now();
    tick_until(
        &mut engine,
        &project,
        "the build ends",
        120,
        ended(&project, StepKind::Build),
    );

    let build = first(&project, StepKind::Build).unwrap();
    assert_eq!(build.state, StepState::Failed, "{build:#?}");
    assert!(build.error.as_deref().unwrap().starts_with("timed out"), "{build:#?}");
    assert!(started.elapsed() < Duration::from_secs(60), "{:?}", started.elapsed());
    assert_eq!(of_type(&stream(&project, &build.step), "system").len(), 1, "no resume");
    assert!(fake_exec_gone(&queue.dir.join("01.pid")), "the process was killed");
}

#[test]
fn restart_follows_a_live_step_and_applies_its_result() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", FILE);
    project.push();
    let queue = Queue::new(&project);
    queue.push(
        "01-build",
        &[
            init(),
            said("Building."),
            said("Still building."),
            result(REPORT_AT_HEAD, None),
        ],
        &[("FAKE_EXEC_DELAY_MS", "3000".into())],
    );
    // The first engine starts the build, then ends without a stop (a crash): its lock goes, the build goes on.
    let mut first_engine = engine_for(&project, agents(), &queue);
    let guard = first_engine.open().unwrap();
    tick_until(&mut first_engine, &project, "the build runs", 60, |_| {
        first(&project, StepKind::Build).is_some_and(|s| s.agent.is_some_and(|a| a.pid.is_some()))
    });
    drop(guard);
    drop(first_engine);
    let build = first(&project, StepKind::Build).unwrap();
    let agent = build.agent.clone().unwrap();
    assert!(process_matches(agent.pid, agent.pid_started), "the build still runs");

    // The next engine finds it alive, follows it by its pid, and applies its result from the stream.
    let mut next = engine_for(&project, agents(), &queue);
    let _guard = next.open().unwrap();
    let rec = files::read_step(&project.ops(), &build.step).unwrap();
    assert_eq!(
        (rec.state, rec.recoveries),
        (StepState::Running, 0),
        "followed, not resumed"
    );
    tick_until(
        &mut next,
        &project,
        "the build ends",
        120,
        ended(&project, StepKind::Build),
    );
    let rec = files::read_step(&project.ops(), &build.step).unwrap();
    assert_eq!(rec.state, StepState::Done, "{rec:#?}");
    assert!(
        rec.result
            .starts_with(&format!("build {S1}: report recorded (accepted yes")),
        "{}",
        rec.result
    );
    assert_eq!(rec.recoveries, 0);
    assert_eq!(ledger(&project, "lane.reported").len(), 1);
    assert_eq!(of_type(&stream(&project, &build.step), "system").len(), 1, "one run");
    assert!(
        ledger(&project, "step.started")
            .iter()
            .filter(|l| l["step"] == build.step.as_str())
            .count()
            == 1,
        "the build started once"
    );
}

#[test]
fn stop_cancels_and_the_next_start_resumes_the_session() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", FILE);
    project.push();
    let queue = Queue::new(&project);
    queue.push(
        "01-build",
        &[init(), said("Building."), result(REPORT_AT_HEAD, None)],
        &[
            ("FAKE_EXEC_DELAY_MS", "60000".into()),
            ("FAKE_EXEC_PID_FILE", fwd(&queue.dir.join("01.pid"))),
        ],
    );
    queue.push(
        "02-build-resumed",
        &[init(), said("Going on."), result(REPORT_AT_HEAD, None)],
        &[("FAKE_EXEC_ENV_FILE", fwd(&queue.dump("02")))],
    );
    let mut engine_a = engine_for(&project, agents(), &queue);
    let guard = engine_a.open().unwrap();
    tick_until(&mut engine_a, &project, "the build runs", 60, |_| {
        first(&project, StepKind::Build).is_some_and(|s| s.state == StepState::Running && s.agent.is_some())
    });
    let build = first(&project, StepKind::Build).unwrap().step;

    // The owner's stop: the build's process tree is killed and the step stays resumable.
    let cancelled = engine_a.shutdown("stopped by the owner").unwrap();
    drop(guard);
    assert_eq!(cancelled, std::slice::from_ref(&build));
    let rec = files::read_step(&project.ops(), &build).unwrap();
    assert_eq!((rec.state, rec.resumable), (StepState::Cancelled, true), "{rec:#?}");
    assert!(fake_exec_gone(&queue.dir.join("01.pid")), "the stop killed the build");
    let session = rec.agent.as_ref().unwrap().session_id.clone();

    // The next start resumes it in its session, and it ends with its report.
    let mut engine_b = engine_for(&project, agents(), &queue);
    let _guard = engine_b.open().unwrap();
    let rec = files::read_step(&project.ops(), &build).unwrap();
    assert_eq!((rec.state, rec.recoveries), (StepState::Running, 0), "{rec:#?}");
    tick_until(
        &mut engine_b,
        &project,
        "the build ends",
        120,
        ended(&project, StepKind::Build),
    );
    let rec = files::read_step(&project.ops(), &build).unwrap();
    assert_eq!(rec.state, StepState::Done, "{rec:#?}");
    let dump = queue.read_dump("02");
    assert_eq!(
        (&dump["args"][1], &dump["args"][2]),
        (&json!("--resume"), &json!(session)),
        "{dump:#}"
    );
    assert_eq!(dump["env"]["CLAUDE_CODE_RESUME_INTERRUPTED_TURN"], "1");
    let inits = stream(&project, &build);
    let inits = of_type(&inits, "system");
    assert_eq!(inits.len(), 2);
    assert_eq!(inits[1]["note"], CONTINUE);
    assert_eq!(queue.left(), 0);
}
