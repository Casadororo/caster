use caster_claude::headless::{self, StepSpec};
use caster_contracts::ErrorCode;
use caster_contracts::economy::TokenUsage;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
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
    spec.cli = fake_exec().to_string_lossy().into_owned();
    spec.session_id = "11111111-1111-1111-1111-111111111111".into();
    spec.model = "sonnet".into();
    spec.cwd = dir.to_path_buf();
    spec.prompt = "Review \"this\" step\nwith a second line".into();
    spec.max_turns = 60;
    spec.timeout = Duration::from_secs(5);
    spec.jsonl = dir.join("step.jsonl");
    spec.env
        .insert("FAKE_EXEC_SCRIPT".into(), script.to_string_lossy().into_owned());
    spec.step = "review".into();
    spec.step_token = "step-nonce".into();
    spec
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
        let result = headless::spawn(&spec).unwrap();
        assert_eq!(result.session_id, "session-from-result", "{name}");
        assert_eq!(result.subtype, subtype, "{name}");
        assert_eq!(result.is_error, is_error, "{name}");
        assert_eq!((result.num_turns, result.total_cost_usd), (4, 0.125), "{name}");
        assert_eq!(result.usage, Some(TokenUsage::new(100, 0, 40, 20)), "{name}");
        assert_eq!(result.structured_output, Some(json!({"accepted": !is_error})), "{name}");
        assert_eq!(result.exit_code, Some(0), "{name}");
        if is_error {
            assert_eq!(result.result, "step failed", "{name}");
        } else {
            assert_eq!(result.result, spec.prompt, "{name}");
        }
        let jsonl = std::fs::read_to_string(&spec.jsonl).unwrap();
        let lines: Vec<Value> = jsonl.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 3, "{name}");
        assert_eq!(lines[0]["type"], "system", "{name}");
        assert_eq!(lines[2]["type"], "result", "{name}");
    }
}

#[test]
fn headless_kills_the_tree_on_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(dir.path(), "success", false, true);
    let pid_file = dir.path().join("child.pid");
    let mut spec = spec(dir.path(), &script);
    spec.timeout = Duration::from_millis(250);
    spec.env.insert("FAKE_EXEC_DELAY_MS".into(), "60000".into());
    spec.env.insert(
        "FAKE_EXEC_CHILD_PID_FILE".into(),
        pid_file.to_string_lossy().into_owned(),
    );
    let started = Instant::now();
    let err = headless::spawn(&spec).unwrap_err();
    assert_eq!(err.code, ErrorCode::ProviderUnavailable);
    assert!(err.message.contains("timed out"), "{}", err.message);
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert!(spec.jsonl.is_file(), "stream lines written before the timeout remain");

    let pid: u32 = std::fs::read_to_string(pid_file).unwrap().trim().parse().unwrap();
    let alive = || {
        let Ok(mut system) = System::new() else {
            return false;
        };
        let list = [Pid::from_u32(pid)];
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&list), true, ProcessRefreshKind::nothing());
        system.process(Pid::from_u32(pid)).is_some()
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    while alive() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(), "the spawned child {pid} survived the timeout");
}
