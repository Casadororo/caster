//! The canary server over a real socket, and the `fake-exec` binary end to end.

use caster_testkit::{CanaryServer, FixtureRepo};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Command;

fn send(server: &CanaryServer, raw: &str) -> String {
    let mut s = TcpStream::connect(server.addr()).expect("connect to the canary server");
    s.write_all(raw.as_bytes()).unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn canary_server_records_requests_and_answers() {
    let server = CanaryServer::start(200, r#"{"ok":true}"#);
    assert!(server.url().starts_with("http://127.0.0.1:"));
    let answer = send(
        &server,
        "POST /api/usage HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer canary-7f3a\r\nContent-Length: 4\r\n\r\nping",
    );
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
    assert!(answer.ends_with(r#"{"ok":true}"#), "{answer}");
    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].method, "POST");
    assert_eq!(reqs[0].path, "/api/usage");
    assert_eq!(reqs[0].header("AUTHORIZATION"), Some("Bearer canary-7f3a"));
    assert_eq!(reqs[0].body, b"ping");
    assert!(server.saw("canary-7f3a"));
    assert!(!server.saw("absent-value"));
}

#[test]
fn canary_server_redirecting_mode_sends_a_302() {
    let server = CanaryServer::redirecting("https://elsewhere.invalid/next");
    let answer = send(&server, "GET /start HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(answer.starts_with("HTTP/1.1 302 Found\r\n"), "{answer}");
    assert!(
        answer.contains("Location: https://elsewhere.invalid/next\r\n"),
        "{answer}"
    );
    assert_eq!(server.requests()[0].path, "/start");
}

#[test]
fn canary_server_records_each_request_before_its_answer() {
    // A client that has read the answer must already find its request recorded: no race with the server thread.
    let server = CanaryServer::start(200, "{}");
    for i in 1..=200 {
        let answer = send(&server, &format!("GET /n/{i} HTTP/1.1\r\nHost: x\r\n\r\n"));
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
        let reqs = server.requests();
        assert_eq!(reqs.len(), i, "request {i} not recorded when its answer arrived");
        assert_eq!(reqs[i - 1].path, format!("/n/{i}"));
    }
}

#[test]
fn canary_server_answers_400_to_garbage_and_records_nothing() {
    let server = CanaryServer::start(200, "{}");
    let answer = send(&server, "not http\r\n\r\n");
    assert!(answer.starts_with("HTTP/1.1 400 "), "{answer}");
    assert!(server.requests().is_empty());
}

fn fake_exec() -> Command {
    Command::new(env!("CARGO_BIN_EXE_fake-exec"))
}

fn lines(out: &std::process::Output) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON: {l}: {e}")))
        .collect()
}

#[test]
fn fake_exec_env_dump_prints_args_cwd_and_env() {
    let dir = tempfile::tempdir().unwrap();
    let out = fake_exec()
        .current_dir(dir.path())
        .env_clear()
        .env("ONLY_VAR", "value 1")
        .args(["-p", "--output-format", "stream-json", "env-dump"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = &lines(&out)[0];
    assert_eq!(v["env"]["ONLY_VAR"], "value 1");
    assert_eq!(v["args"][0], "-p");
    assert_eq!(v["args"][3], "env-dump");
    assert!(!v["cwd"].as_str().unwrap().is_empty());
}

#[test]
fn fake_exec_env_dump_by_variable() {
    let out = fake_exec()
        .env("FAKE_EXEC_MODE", "env-dump")
        .env("FAKE_EXEC_EXIT", "4")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(lines(&out)[0]["env"]["FAKE_EXEC_MODE"], "env-dump");
}

#[test]
fn fake_exec_streams_the_builtin_run() {
    let out = fake_exec()
        .args(["--vendor-flag", "--id", "G1-S2"])
        .env_remove("FAKE_EXEC_MODE")
        .env_remove("FAKE_EXEC_SCRIPT")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let events = lines(&out);
    assert_eq!(events.first().unwrap()["type"], "system");
    let last = events.last().unwrap();
    assert_eq!(last["type"], "result");
    assert_eq!(last["session_id"], "fake-session-0001");
    assert!(last["result"].as_str().unwrap().starts_with("Slice: G1-S2\n"));
    assert!(events.iter().any(|e| e["message"]["content"][0]["type"] == "tool_use"));
    // The built-in run is neutral: no leak term appears in what the executor would print.
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    for term in caster_contracts::LEAK_TERMS {
        assert!(!text.contains(term), "{term}");
    }
}

#[test]
fn fake_exec_plays_a_script_with_substitutions_and_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("run.jsonl");
    std::fs::write(
        &script,
        "{\"id\":\"{id}\",\"s\":\"{session}\"}\n\n{\"cwd\":\"{cwd}\"}\n",
    )
    .unwrap();
    let out = fake_exec()
        .current_dir(dir.path())
        .args(["--script"])
        .arg(&script)
        .args(["--exit", "7", "--id", "X\"1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    let events = lines(&out);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["id"], "X\"1");
    assert_eq!(events[0]["s"], "fake-session-0001");
    assert!(!events[1]["cwd"].as_str().unwrap().is_empty());
}

#[test]
fn fake_exec_rejects_bad_settings() {
    let out = fake_exec().args(["--exit", "nope"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = fake_exec().env("FAKE_EXEC_MODE", "other").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn fake_exec_commits_a_file_in_its_clone() {
    let repo = FixtureRepo::new("main");
    let mut cmd = fake_exec();
    repo.git_env().apply(&mut cmd);
    let out = cmd
        .current_dir(repo.root())
        .args(["--commit", "out/result.txt"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(repo.subject("HEAD"), "fake-exec: add file");
    assert_eq!(repo.git(&["show", "HEAD:out/result.txt"]), "written by fake-exec");
}

#[test]
fn fake_exec_plays_a_queue_of_runs_in_turn() {
    let repo = FixtureRepo::new("main");
    let queue = repo.scratch().join("queue");
    std::fs::create_dir_all(&queue).unwrap();
    std::fs::write(queue.join("01-first.jsonl"), "{\"run\":1,\"head\":\"{head}\"}\n").unwrap();
    std::fs::write(
        queue.join("01-first.env"),
        "FAKE_EXEC_COMMIT=src/a.txt\nFAKE_EXEC_COMMIT_MESSAGE=G1-S1: add a\\n\\nCaster-Slice: G1-S1\n",
    )
    .unwrap();
    std::fs::write(queue.join("02-second.jsonl"), "{\"run\":2,\"prompt\":\"{prompt}\"}\n").unwrap();
    let call = |args: &[&str], stdin: &str| {
        let mut cmd = fake_exec();
        repo.git_env().apply(&mut cmd);
        let mut child = cmd
            .args(args)
            .current_dir(repo.root())
            .env("FAKE_EXEC_QUEUE", &queue)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };
    let run = |stdin: &str| call(&["-p", "--output-format", "stream-json"], stdin);
    // A call that is not a session run plays as if there were no queue, and takes nothing from it.
    let other = call(&["agents", "--json"], "");
    assert!(other.status.success());
    assert_eq!(lines(&other)[0]["type"], "system", "the built-in run");
    assert!(queue.join("01-first.jsonl").is_file());
    let first = run("");
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    assert_eq!(
        lines(&first)[0]["head"],
        head.as_str(),
        "{{head}} is HEAD after the commit"
    );
    assert_eq!(repo.subject("HEAD"), "G1-S1: add a");
    assert!(repo.git(&["log", "-1", "--format=%B"]).contains("Caster-Slice: G1-S1"));
    let second = run("go on");
    assert_eq!(lines(&second)[0], serde_json::json!({"run": 2, "prompt": "go on"}));
    assert_eq!(
        repo.subject("HEAD"),
        "G1-S1: add a",
        "the first run's settings were its own"
    );
    assert!(queue.join("01-first.jsonl.taken").is_file() && queue.join("02-second.jsonl.taken").is_file());
    let empty = run("");
    assert_eq!(empty.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&empty.stderr).contains("is empty"));
}

#[test]
fn fake_exec_still_builds_for_the_headless_tests() {
    let p = caster_testkit::built_bin("fake-exec");
    assert!(p.is_file(), "{}", p.display());
}
