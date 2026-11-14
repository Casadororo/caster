//! `caster run` (architecture §12.3) end to end with `fake-exec` as the vendor CLI: the scrubbed environment
//! (R-EXEC-01), the stream and summary, the run lock, the refusals, fetch-back, and the ops around runs.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::exec::{RunLock, RunSummary};
use caster_contracts::input::{ExecutorListInput, ExecutorRunsInput, RunInput};
use caster_contracts::ledger::ActKind;
use caster_exec::{ExecutorListOp, ExecutorRunsOp, RunOp};
use caster_op::Op;
use common::{EXEC, ID, World, names, norm};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The JSON lines of a run's stream.
fn stream(w: &World) -> Vec<Value> {
    std::fs::read_to_string(w.runs().join(format!("{ID}.jsonl")))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("a JSON line: {l}")))
        .collect()
}

/// The OS system directories the child's PATH starts with, as architecture §12.2 lists them.
fn system_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        let root = PathBuf::from(r"C:\Windows");
        vec![
            root.join("System32"),
            root.clone(),
            root.join("System32").join("Wbem"),
            root.join("System32").join("WindowsPowerShell").join("v1.0"),
        ]
    } else {
        ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]
            .iter()
            .map(PathBuf::from)
            .collect()
    }
}

#[test]
fn exec_env_scrub() {
    let w = World::new();
    let leaky = [
        ("CLAUDECODE", "1"),
        ("CLAUDE_CONFIG_DIR", "/somewhere/agent"),
        ("ANTHROPIC_API_KEY", "not-a-real-key"),
        ("CASTER_ROLE", "orchestrator"),
        ("CASTER_CONFIG", "/somewhere/config.toml"),
        ("CASTER_UP_TOKEN", "nonce"),
        ("UNLISTED_VAR", "kept out"),
        ("RUSTUP_HOME", "/opt/rustup"),
        ("FAKE_EXEC_MODE", "env-dump"),
        ("TEMP", "/primary/temp"),
        ("TERM", "xterm"),
    ];
    // `env_pass` asks for agent and caster variables too: they never pass.
    let pass = [
        "RUSTUP_HOME",
        "FAKE_EXEC_MODE",
        "CLAUDECODE",
        "CASTER_ROLE",
        "ANTHROPIC_API_KEY",
        "HOME",
        "PATH",
    ];
    let ctx = w.ctx_with(&leaky, &pass);
    let r = w.prepare(&ctx);
    let summary = caster_exec::run(&ctx, &w.request(r.env.clone())).unwrap();
    assert_eq!(summary.exit, Some(0));

    let lines = stream(&w);
    let dump = lines
        .iter()
        .find(|l| l.get("env").is_some())
        .expect("the env-dump line");
    let env: std::collections::BTreeMap<String, String> = serde_json::from_value(dump["env"].clone()).unwrap();
    let get = |k: &str| {
        env.iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.as_str())
    };

    // No agent or caster variable, except the sandbox marker.
    for name in env.keys() {
        let up = name.to_ascii_uppercase();
        let agent = up.starts_with("CLAUDE") || up.starts_with("ANTHROPIC") || up.starts_with("CASTER_");
        assert!(!agent || up == "CASTER_SANDBOX", "{name} reached the executor");
    }
    assert_eq!(get("CASTER_SANDBOX"), Some("1"));
    assert_eq!(get("UNLISTED_VAR"), None, "only env_pass names pass");
    assert_eq!(get("RUSTUP_HOME"), Some("/opt/rustup"));
    assert_eq!(get("KIMI_CODE_HOME").map(Path::new), Some(w.home.as_path()));
    assert_eq!(get("GIT_CONFIG_NOSYSTEM"), Some("1"));
    assert_eq!(get("PYTHONIOENCODING"), Some("utf-8"));
    assert_eq!(get("TERM"), Some("xterm"));

    // HOME and USERPROFILE (and the temp and app dirs) lie inside the executor home.
    let mut homes = vec!["HOME", "USERPROFILE", "TEMP", "TMP"];
    if cfg!(windows) {
        homes.extend(["APPDATA", "LOCALAPPDATA"]);
    }
    for k in homes {
        let v = get(k).unwrap_or_else(|| panic!("{k} is set"));
        assert!(
            Path::new(v).starts_with(&w.home),
            "{k}={v} lies outside the executor home"
        );
    }
    // No value names the real home or any directory of the primary.
    let primary = [
        w.real_home.clone(),
        w.root().to_path_buf(),
        w.ops.clone(),
        w.ops_root.clone(),
        w.agent_home.clone(),
    ];
    for (k, v) in &env {
        for p in &primary {
            assert!(!names(v, p), "{k} names {}", p.display());
        }
        assert!(
            !names(v, w.user_file.parent().unwrap()),
            "{k} names the user config dir"
        );
    }

    // PATH holds the system dirs, path_extra and the shim dir, in that order, and nothing else.
    let sep = if cfg!(windows) { ';' } else { ':' };
    let path: Vec<PathBuf> = get("PATH").unwrap().split(sep).map(PathBuf::from).collect();
    let mut want = system_dirs();
    want.push(w.git_dir.clone());
    want.push(caster_exec::paths::shim_dir(&w.home));
    assert_eq!(path, want);
    let child = caster_exec::child_env(&ctx, &r.env).unwrap();
    assert_eq!(child.path, want);
    assert_eq!(child.home, caster_exec::paths::user_dir(&w.home));

    // The child ran in the clone, with the neutral prompt and the vendor's flags.
    assert_eq!(norm(Path::new(dump["cwd"].as_str().unwrap())), norm(&w.clone));
    let args: Vec<&str> = dump["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(args[0], "-p");
    assert_eq!(&args[2..], ["--output-format", "stream-json"]);
    assert!(args[1].starts_with(&format!("Read build/{ID}/brief.md")), "{}", args[1]);
}

#[test]
fn exec_run_streams_summarizes_and_fetches_back() {
    let w = World::new();
    let ctx = w.ctx_with(
        &[("FAKE_EXEC_COMMIT", "src/g1-s1.txt"), ("FAKE_EXEC_ID", ID)],
        &["FAKE_EXEC_COMMIT", "FAKE_EXEC_ID"],
    );
    let r = w.prepare(&ctx);
    let origin_head = w.repo.head();
    let summary = caster_exec::run(&ctx, &w.request(r.env.clone())).unwrap();

    assert_eq!((summary.executor.as_str(), summary.id.as_str()), (EXEC, ID));
    assert_eq!((summary.exit, summary.timed_out), (Some(0), false));
    assert_eq!((summary.events, summary.tool_calls), (6, 1));
    assert_eq!(summary.session_id.as_deref(), Some("fake-session-0001"));
    let usage = summary.usage.clone().unwrap();
    assert_eq!((usage.input, usage.cache_read, usage.output), (1200, 800, 340));
    assert!(
        summary.last_message.starts_with(&format!("Slice: {ID}")),
        "{}",
        summary.last_message
    );
    assert_eq!(summary.handoff.as_ref().map(|h| h.accepted.as_str()), Some("yes"));
    assert!(summary.ended_at.is_some());

    // The executor committed on its branch; the head is in the summary, and the work reaches the primary only
    // by fetch-back.
    let head = summary.branch_head.clone().expect("a branch head");
    assert_ne!(head, origin_head);
    assert_eq!(w.clone_git(&["rev-parse", &format!("{EXEC}/{ID}")]), head);
    assert_eq!(
        w.clone_git(&["show", "--format=%an <%ae>", "-s", &head]),
        format!("{EXEC} <{EXEC}@executor.invalid>")
    );
    let fetched = caster_exec::fetch_back(&ctx, &r.env, &common::slice_id()).unwrap();
    assert_eq!(fetched, head);
    assert_eq!(w.repo.sha(&format!("refs/caster/{EXEC}/{ID}")), head);
    assert_eq!(w.repo.head(), origin_head, "the primary's branch did not move");

    // The rendered brief is in the clone's ignored scratch dir; the stream, summary and ledger are in the ops dir.
    let brief = std::fs::read_to_string(w.clone.join("build").join(ID).join("brief.md")).unwrap();
    assert!(
        brief.starts_with(&format!("# Task {ID}: Fixture slice {ID}")),
        "{brief}"
    );
    assert!(brief.contains(&format!("on branch `{EXEC}/{ID}`")));
    assert!(caster_exec::leaks(&ctx, &r.env, "brief.md", &brief).is_empty());
    assert_eq!(
        w.clone_git(&["status", "--porcelain"]),
        "",
        "the scratch dir is ignored"
    );
    let lines = stream(&w);
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[0]["type"], "system");
    let written: RunSummary =
        serde_json::from_str(&std::fs::read_to_string(w.runs().join(format!("{ID}.summary.json"))).unwrap()).unwrap();
    assert_eq!(written, summary);
    assert!(!w.runs().join(format!("{ID}.lock")).exists(), "the lock is gone");
    assert_eq!(w.kinds(), ["executor.run"]);

    // The ops see the run.
    let runs = ExecutorRunsOp::run(&ctx, ExecutorRunsInput::default()).unwrap();
    assert_eq!(runs.runs, vec![summary]);
    let list = ExecutorListOp::run(&ctx, ExecutorListInput::default()).unwrap();
    assert_eq!(list.executors.len(), 1);
    let info = &list.executors[0];
    assert!(info.enabled && info.configured && info.installed);
    assert_eq!(info.running, None);

    // A second run continues on the same branch. This time the CLI fails before writing a line (its file is
    // committed already), so the summary keeps its exit code and its stderr as the last message.
    let again = caster_exec::run(&ctx, &w.request(r.env.clone())).unwrap();
    assert_eq!(again.exit, Some(3));
    assert_eq!(again.events, 0);
    assert_eq!(again.branch_head.as_deref(), Some(head.as_str()));
    assert!(again.last_message.starts_with("fake-exec: "), "{}", again.last_message);
    assert_eq!(w.kinds(), ["executor.run", "executor.run"]);
}

#[test]
fn exec_run_lock_refuses_a_live_holder_and_takes_over_a_dead_one() {
    let w = World::new();
    let ctx = w.ctx_with(&[("COMPUTERNAME", "this-host"), ("HOSTNAME", "this-host")], &[]);
    let r = w.prepare(&ctx);
    std::fs::create_dir_all(w.runs()).unwrap();
    let lock_path = w.runs().join(format!("{ID}.lock"));
    let write_lock = |pid: u32, host: &str| {
        let mut l = RunLock::default();
        l.pid = pid;
        l.host = host.into();
        l.started_at = caster_op::fakes::epoch();
        std::fs::write(&lock_path, serde_json::to_string(&l).unwrap()).unwrap();
    };

    // A live process holds the lock: RUN_ACTIVE, and the lock is left alone.
    write_lock(std::process::id(), "this-host");
    let e = caster_exec::run(&ctx, &w.request(r.env.clone())).unwrap_err();
    assert_eq!(e.code, ErrorCode::RunActive, "{}", e.message);
    assert!(lock_path.exists());

    // A holder on another machine cannot be checked: RUN_ACTIVE too.
    let dead = {
        let mut child = std::process::Command::new(&w.fake_exec)
            .args(["--exit", "0"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    };
    write_lock(dead, "other-host");
    assert_eq!(
        caster_exec::run(&ctx, &w.request(r.env.clone())).unwrap_err().code,
        ErrorCode::RunActive
    );

    // A dead holder on this machine: the lock is taken over, noted at the top of the stream, and removed after.
    write_lock(dead, "this-host");
    let s = caster_exec::run(&ctx, &w.request(r.env.clone())).unwrap();
    assert_eq!(s.exit, Some(0));
    let first = &stream(&w)[0];
    assert_eq!(first["type"], "caster.note");
    assert!(first["text"].as_str().unwrap().contains("took over"), "{first}");
    assert!(!lock_path.exists());

    // A live run of another slice on the same executor shares the clone: RUN_ACTIVE; a dead one is left alone.
    let other = w.runs().join("G1-S9.lock");
    let mut l = RunLock::default();
    l.pid = std::process::id();
    l.host = "this-host".into();
    std::fs::write(&other, serde_json::to_string(&l).unwrap()).unwrap();
    let e = caster_exec::run(&ctx, &w.request(r.env.clone())).unwrap_err();
    assert_eq!(e.code, ErrorCode::RunActive);
    assert!(e.message.contains("G1-S9"), "{}", e.message);
    assert!(!lock_path.exists(), "no lock of {ID} was taken");
    l.pid = dead;
    std::fs::write(&other, serde_json::to_string(&l).unwrap()).unwrap();
    assert_eq!(caster_exec::run(&ctx, &w.request(r.env.clone())).unwrap().exit, Some(0));
    assert!(other.exists());
    std::fs::remove_file(&other).unwrap();

    // Two runs at once: while the first holds the lock, the second gets RUN_ACTIVE.
    let slow = w.ctx_with(
        &[("COMPUTERNAME", "this-host"), ("FAKE_EXEC_DELAY_MS", "400")],
        &["FAKE_EXEC_DELAY_MS"],
    );
    std::thread::scope(|scope| {
        let first = scope.spawn(|| caster_exec::run(&slow, &w.request(r.env.clone())));
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !lock_path.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the first run never took the lock"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let second = caster_exec::run(&slow, &w.request(r.env.clone())).unwrap_err();
        assert_eq!(second.code, ErrorCode::RunActive, "{}", second.message);
        let done = first.join().unwrap().unwrap();
        assert_eq!(done.exit, Some(0));
    });
    assert!(!lock_path.exists());
}

#[test]
fn exec_run_refuses_a_hold_a_bad_brief_a_leak_and_a_bare_sandbox() {
    let w = World::new();
    let ctx = w.ctx();
    let env = w.env(&ctx);
    caster_exec::clone_for(&ctx, &env).unwrap();

    // The guard is not installed yet.
    let e = caster_exec::run(&ctx, &w.request(env.clone())).unwrap_err();
    assert_eq!(e.code, ErrorCode::ExecutorFailed, "{}", e.message);
    assert!(e.message.contains("EXE001"), "{}", e.message);
    caster_exec::install(&ctx, &w.resolved(&ctx), &w.install_opts()).unwrap();

    // A brief that is not committed on the integration branch.
    let mut other = w.request(env.clone());
    other.id = caster_contracts::ids::SliceId::new("G9-S9", "G9", Some("S9".into()));
    assert_eq!(
        caster_exec::run(&ctx, &other).unwrap_err().code,
        ErrorCode::BriefUncommitted
    );

    // A variable that would show the executor a primary path.
    let leak_dir = w.agent_home.join("bin");
    let mut leaky = w.ctx();
    leaky.user.executors[0]
        .path_extra
        .push(leak_dir.to_string_lossy().into_owned());
    let e = caster_exec::run(&leaky, &w.request(w.env(&leaky))).unwrap_err();
    assert_eq!(e.code, ErrorCode::BriefLeak, "{}", e.message);
    assert!(
        e.message.contains("PATH") && !names(&e.message, &leak_dir),
        "{}",
        e.message
    );

    // A visible file that leaks on the executor branch (an earlier run committed it): the run is refused before
    // the CLI starts.
    caster_exec::prepare_branch(&ctx, &env, &common::slice_id()).unwrap();
    std::fs::write(w.clone.join("AGENTS.md"), "Report to the orchestrator.\n").unwrap();
    w.clone_git(&["commit", "-q", "-am", "local edit"]);
    let e = caster_exec::run(&ctx, &w.request(env.clone())).unwrap_err();
    assert_eq!(e.code, ErrorCode::BriefLeak, "{}", e.message);
    assert!(e.message.contains("AGENTS.md"), "{}", e.message);
    assert!(!w.runs().join(format!("{ID}.jsonl")).exists());

    // The owner's hold refuses every run, and `go` lifts it.
    w.owner_act(ActKind::Hold);
    assert_eq!(
        caster_exec::run(&ctx, &w.request(env.clone())).unwrap_err().code,
        ErrorCode::HoldActive
    );
    w.owner_act(ActKind::Go);
    assert_eq!(
        caster_exec::run(&ctx, &w.request(env.clone())).unwrap_err().code,
        ErrorCode::BriefLeak
    );
}

#[test]
fn exec_run_refuses_a_brief_that_leaks_or_fails_the_lint() {
    let leaky =
        caster_testkit::brief_text("G1-S2").replace("Add the fixture file", "Ask the orchestrator for the file");
    let w = World::new().commit(
        "Add two briefs",
        &[
            ("docs/process/briefs/G1-S2.md", leaky.as_str()),
            ("docs/process/briefs/G1-S3.md", "# G1-S3: No sections\n\nJust prose.\n"),
        ],
    );
    let ctx = w.ctx();
    let r = w.prepare(&ctx);
    let mut req = w.request(r.env.clone());
    req.id = caster_contracts::ids::SliceId::new("G1-S2", "G1", Some("S2".into()));
    let e = caster_exec::run(&ctx, &req).unwrap_err();
    assert_eq!(e.code, ErrorCode::BriefLeak, "{}", e.message);
    assert!(e.message.contains("BR008"), "{}", e.message);
    req.id = caster_contracts::ids::SliceId::new("G1-S3", "G1", Some("S3".into()));
    let e = caster_exec::run(&ctx, &req).unwrap_err();
    assert_eq!(e.code, ErrorCode::BriefLint, "{}", e.message);
    assert!(e.message.contains("BR001"), "{}", e.message);
}

#[test]
fn exec_run_times_out_and_kills_the_cli() {
    let w = World::new();
    let ctx = w.ctx_with(&[("FAKE_EXEC_DELAY_MS", "3000")], &["FAKE_EXEC_DELAY_MS"]);
    let r = w.prepare(&ctx);
    let mut req = w.request(r.env.clone());
    req.timeout = Duration::from_millis(700);
    let started = std::time::Instant::now();
    let s = caster_exec::run(&ctx, &req).unwrap();
    assert!(s.timed_out);
    assert_eq!(s.exit, None);
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "the run ended at the timeout"
    );
    assert!(s.events <= 2, "{} events", s.events);
    assert_eq!(w.kinds(), ["executor.run"]);
}

#[test]
fn exec_run_op_names_the_executor_and_plans() {
    let w = World::new();
    let mut ctx = w.ctx();
    w.prepare(&ctx);
    // The committed fixture brief names no executor, so the op needs `--executor`.
    let mut input = RunInput::default();
    input.id = ID.into();
    let e = RunOp::run(&ctx, input.clone()).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{}", e.message);
    input.executor = Some(EXEC.into());
    input.timeout = Some(1);
    ctx.opts.plan = true;
    let planned = RunOp::run(&ctx, input.clone()).unwrap();
    assert_eq!((planned.executor.as_str(), planned.id.as_str()), (EXEC, ID));
    assert!(!w.runs().exists(), "a plan runs nothing");
    ctx.opts.plan = false;
    let ran = RunOp::run(&ctx, input.clone()).unwrap();
    assert_eq!(ran.exit, Some(0));
    input.id = "not an id".into();
    assert_eq!(RunOp::run(&ctx, input).unwrap_err().code, ErrorCode::Usage);
}
