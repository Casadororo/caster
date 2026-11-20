use caster_claude::headless::{self, StepControl, StepOutcome, StepResult, StepSpec};
use caster_contracts::economy::TokenUsage;
use caster_op::EnvFacts;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

// CR: caster_testkit::built_bin - CAP001 forbids this dev-dependency.
fn fake_exec() -> PathBuf {
    let current = std::env::current_exe().unwrap();
    let dir = current.parent().unwrap();
    let profile = if dir.file_name().is_some_and(|n| n == "deps") {
        dir.parent().unwrap()
    } else {
        dir
    };
    let path = profile.join(format!("fake-exec{}", std::env::consts::EXE_SUFFIX));
    assert!(path.is_file(), "run `cargo build -p caster-testkit --bins` first");
    path
}

fn spec(dir: &Path, script: &Path) -> StepSpec {
    let mut spec = StepSpec::default();
    fill(&mut spec, dir, script);
    spec
}

fn fill(spec: &mut StepSpec, dir: &Path, script: &Path) {
    spec.cli = fake_exec().to_string_lossy().into_owned();
    spec.session_id = "11111111-1111-1111-1111-111111111111".into();
    spec.model = "sonnet".into();
    spec.cwd = dir.to_path_buf();
    spec.prompt = "Review \"this\" step\nwith a second line".into();
    spec.max_turns = 60;
    spec.timeout = Duration::from_secs(20);
    spec.allowed_tools = vec!["Read".into(), "Grep".into()];
    spec.jsonl = dir.join("step.jsonl");
    spec.env
        .insert("FAKE_EXEC_SCRIPT".into(), script.to_string_lossy().into_owned());
    spec.step = "review".into();
    spec.step_token = "step-nonce".into();
}

fn write_script(dir: &Path, subtype: &str, is_error: bool, with_init: bool) -> std::path::PathBuf {
    let path = dir.join("script.jsonl");
    let result = json!({
        "type": "result",
        "subtype": subtype,
        "is_error": is_error,
        "session_id": "session-from-result",
        "num_turns": 4,
        "total_cost_usd": 0.125,
        "result": if subtype == "success" && !is_error { "{prompt}" } else { "step failed" },
        "structured_output": {"accepted": !is_error},
        "usage": {"input_tokens": 100, "output_tokens": 20, "cache_read_input_tokens": 40}
    });
    let mut lines = Vec::new();
    if with_init {
        lines.push(json!({"type": "system", "subtype": "init", "session_id": "session-from-result"}).to_string());
        lines.push(
            json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "working"}]}}).to_string(),
        );
    }
    lines.push(result.to_string());
    std::fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
    path
}

fn run(spec: &StepSpec) -> StepResult {
    match headless::spawn(spec, &StepControl::new()).unwrap() {
        StepOutcome::Finished(r) => *r,
        other => panic!("the step did not finish: {other:?}"),
    }
}

fn jsonl_lines(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn now_ms() -> u64 {
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis();
    u64::try_from(ms).unwrap()
}

fn alive(pid: u32) -> bool {
    let Ok(mut system) = System::new() else {
        return false;
    };
    let list = [Pid::from_u32(pid)];
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&list), true, ProcessRefreshKind::nothing());
    system.process(Pid::from_u32(pid)).is_some()
}

/// The PID in `path`, polled for up to 3 s (the file may not be written yet on a loaded machine).
fn read_pid(path: &Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(pid) = std::fs::read_to_string(path).ok().and_then(|t| t.trim().parse().ok()) {
            return pid;
        }
        assert!(Instant::now() < deadline, "no PID in {}", path.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn assert_gone(pid: u32, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(pid), "{what} {pid} survived");
}

/// A step whose fake `claude` (the child) starts a sleeping grandchild, writes both PIDs, then streams one line a
/// minute.
fn slow_tree_spec(dir: &Path) -> (StepSpec, PathBuf, PathBuf) {
    let script = write_script(dir, "success", false, true);
    let mut spec = spec(dir, &script);
    let (child, grandchild) = (dir.join("child.pid"), dir.join("grandchild.pid"));
    spec.env.insert("FAKE_EXEC_DELAY_MS".into(), "60000".into());
    spec.env
        .insert("FAKE_EXEC_PID_FILE".into(), child.to_string_lossy().into_owned());
    spec.env.insert(
        "FAKE_EXEC_CHILD_PID_FILE".into(),
        grandchild.to_string_lossy().into_owned(),
    );
    (spec, child, grandchild)
}

#[test]
fn headless_streams_to_jsonl_and_parses_the_result() {
    for (name, subtype, is_error) in [
        ("success", "success", false),
        ("max-turns", "error_max_turns", true),
        ("is-error", "success", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), subtype, is_error, true);
        let spec = spec(dir.path(), &script);
        let result = run(&spec);
        assert_eq!(result.session_id, "session-from-result", "{name}");
        assert_eq!(result.subtype, subtype, "{name}");
        assert_eq!(result.is_error, is_error, "{name}");
        assert_eq!((result.num_turns, result.total_cost_usd), (4, 0.125), "{name}");
        assert_eq!(result.usage, Some(TokenUsage::new(100, 0, 40, 20)), "{name}");
        assert_eq!(result.structured_output, Some(json!({"accepted": !is_error})), "{name}");
        assert_eq!(result.exit_code, Some(0), "{name}");
        assert_eq!(result.ok(), !is_error, "{name}");
        if is_error {
            assert_eq!(result.result, "step failed", "{name}");
        } else {
            assert_eq!(result.result, spec.prompt, "{name}");
        }
        let lines = jsonl_lines(&spec.jsonl);
        assert_eq!(lines.len(), 3, "{name}");
        assert_eq!(lines[0]["type"], "system", "{name}");
        assert_eq!(lines[2]["type"], "result", "{name}");
    }
}

#[test]
fn headless_kills_the_tree_on_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let (mut spec, child_file, grandchild_file) = slow_tree_spec(dir.path());
    spec.timeout = Duration::from_millis(1500);
    let started = Instant::now();
    let outcome = headless::spawn(&spec, &StepControl::new()).unwrap();
    assert_eq!(outcome, StepOutcome::TimedOut);
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(1500) && took < Duration::from_secs(20),
        "{took:?}"
    );
    assert!(
        !jsonl_lines(&spec.jsonl).is_empty(),
        "stream lines written before the timeout remain"
    );

    let (child, grandchild) = (read_pid(&child_file), read_pid(&grandchild_file));
    assert_ne!(child, grandchild);
    assert_gone(child, "the spawned child");
    assert_gone(grandchild, "the grandchild the child started");
}

#[test]
fn headless_timeout_holds_when_the_child_never_reads_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(dir.path(), "success", false, true);
    let mut spec = spec(dir.path(), &script);
    spec.prompt = "x".repeat(2 * 1024 * 1024 + 7);
    spec.env.insert("FAKE_EXEC_NO_STDIN".into(), "1".into());
    spec.env.insert("FAKE_EXEC_DELAY_MS".into(), "60000".into());
    spec.timeout = Duration::from_millis(1500);
    let started = Instant::now();
    let outcome = headless::spawn(&spec, &StepControl::new()).unwrap();
    assert_eq!(outcome, StepOutcome::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());

    // A child that exits without reading its stdin breaks the pipe: that is no error, its result counts.
    spec.env.remove("FAKE_EXEC_DELAY_MS");
    spec.timeout = Duration::from_secs(20);
    let result = run(&spec);
    assert!(result.ok(), "{result:?}");
    assert_eq!(result.result, "", "the fake never read the prompt");
}

#[test]
fn headless_child_env_starts_from_the_engine_env() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(dir.path(), "success", false, false);
    let engine = EnvFacts::detect();
    let engine_path = engine
        .vars
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| Value::String(v.clone()))
        .expect("the test runs with a PATH");
    let mut vars = engine.vars.clone();
    for (k, v) in [
        ("ANTHROPIC_API_KEY", "sk-test"),
        ("ANTHROPIC_AUTH_TOKEN", "auth-test"),
        ("CASTER_UP_TOKEN", "up-nonce"),
        ("CASTER_SANDBOX", "1"),
        ("CASTER_STEP_TOKEN", "inherited-nonce"),
        ("CARGO_BUILD_JOBS", "16"),
    ] {
        vars.insert(k.into(), v.into());
    }
    let mut spec = StepSpec::from_env(&EnvFacts::from_vars(vars, false, false));
    fill(&mut spec, dir.path(), &script);
    let env_file = dir.path().join("env.json");
    spec.env
        .insert("FAKE_EXEC_ENV_FILE".into(), env_file.to_string_lossy().into_owned());
    let child_env = |spec: &StepSpec| {
        assert!(run(spec).ok());
        let dump: Value = serde_json::from_str(&std::fs::read_to_string(&env_file).unwrap()).unwrap();
        dump["env"].as_object().unwrap().clone()
    };

    let env = child_env(&spec);
    for gone in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CASTER_UP_TOKEN",
        "CASTER_SANDBOX",
    ] {
        assert!(
            !env.keys().any(|k| k.eq_ignore_ascii_case(gone)),
            "{gone} reached the step"
        );
    }
    let get = |k: &str| env.get(k).and_then(Value::as_str).map(str::to_string);
    assert_eq!(get("CASTER_ROLE").as_deref(), Some("lane"));
    assert_eq!(get("CASTER_ENGINE_STEP").as_deref(), Some("review"));
    assert_eq!(get("CASTER_STEP_TOKEN").as_deref(), Some("step-nonce"));
    assert_eq!(get("CARGO_BUILD_JOBS").as_deref(), Some("2"));
    let child_path = env
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.clone());
    assert_eq!(child_path, Some(engine_path), "the engine's PATH survives");

    spec.step_token.clear();
    let env = child_env(&spec);
    assert!(
        !env.contains_key("CASTER_STEP_TOKEN"),
        "no token: the engine's own is not passed on"
    );
}

#[test]
fn headless_control_sees_each_line_and_cancels_the_tree() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(dir.path(), "success", false, true);
    let mut spec = spec(dir.path(), &script);
    spec.env.insert("FAKE_EXEC_DELAY_MS".into(), "300".into());
    let control = StepControl::new();
    let before = now_ms();
    let outcome = headless::spawn(&spec, &control).unwrap();
    assert!(outcome.result().is_some_and(StepResult::ok), "{outcome:?}");
    let last = control.last_line_ms();
    assert!(
        last >= before + 500 && last <= now_ms(),
        "the last line came after two 300 ms delays: {last} vs start {before}"
    );
    assert_eq!(control.lines(), 3, "the run's stream lines");

    // A hook's event lines do not count: the SessionStart hook may still run while they come (engine §5).
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(dir.path(), "success", false, true);
    let text = std::fs::read_to_string(&script).unwrap();
    let hook = json!({"type": "system", "subtype": "hook_started", "hook_event": "SessionStart"});
    std::fs::write(
        &script,
        format!(
            "{hook}
{hook}
not json
{text}"
        ),
    )
    .unwrap();
    let mut hooked = StepSpec::default();
    fill(&mut hooked, dir.path(), &script);
    let control = StepControl::new();
    assert!(headless::spawn(&hooked, &control).unwrap().result().is_some());
    assert_eq!(
        control.lines(),
        3,
        "{}",
        std::fs::read_to_string(&hooked.jsonl).unwrap()
    );

    let dir = tempfile::tempdir().unwrap();
    let (spec, child_file, grandchild_file) = slow_tree_spec(dir.path());
    let control = StepControl::new();
    let running = {
        let (spec, control) = (spec.clone(), control.clone());
        std::thread::spawn(move || headless::spawn(&spec, &control))
    };
    let (child, grandchild) = (read_pid(&child_file), read_pid(&grandchild_file));
    assert!(alive(grandchild));
    assert_eq!(control.pid(), Some(child), "the control knows the child's pid");
    // Its start time was read at the spawn: with the pid, it names this process and no later one.
    let started_at = control.pid_started().expect("the child's start time");
    assert_eq!(headless::process_started(child), Some(started_at));
    let mut watch = headless::ProcessWatch::new(child, started_at).unwrap();
    assert!(watch.alive());
    assert!(
        !headless::ProcessWatch::new(child, started_at + 3600).unwrap().alive(),
        "another start time is another process"
    );
    assert!(
        !headless::ProcessWatch::new(child, 0).unwrap().alive(),
        "an unknown start time never matches"
    );
    control.cancel();
    let started = Instant::now();
    let outcome = running.join().unwrap().unwrap();
    assert_eq!(outcome, StepOutcome::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
    assert_gone(child, "the cancelled child");
    assert!(!watch.alive(), "the watch sees the cancelled child gone");
    assert_gone(grandchild, "the cancelled child's grandchild");
    assert_eq!(
        headless::spawn(&spec, &control).unwrap(),
        StepOutcome::Cancelled,
        "a cancelled handle starts nothing"
    );
}

#[test]
fn headless_resume_sends_the_message_on_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(dir.path(), "success", false, true);
    let mut spec = spec(dir.path(), &script);
    let env_file = dir.path().join("env.json");
    spec.env
        .insert("FAKE_EXEC_ENV_FILE".into(), env_file.to_string_lossy().into_owned());
    assert!(run(&spec).ok());

    let message = "Continue where you stopped.\nThe gate was running.";
    let resumed = spec.resumed(message, true);
    let result = run(&resumed);
    assert!(result.ok());
    assert_eq!(result.result, message, "the message reached the child on stdin");
    let dump: Value = serde_json::from_str(&std::fs::read_to_string(&env_file).unwrap()).unwrap();
    let args: Vec<&str> = dump["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(args, headless::resume_argv(&resumed)[1..]);
    assert_eq!(dump["env"]["CLAUDE_CODE_RESUME_INTERRUPTED_TURN"], "1");
    assert!(
        dump["env"].get("CASTER_STEP_TOKEN").is_none(),
        "the start's token is not reused: the engine writes a fresh one for a resume"
    );
    assert_eq!(
        jsonl_lines(&spec.jsonl).len(),
        6,
        "the resume appends to the step's stream"
    );
}
