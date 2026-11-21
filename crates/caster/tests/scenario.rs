//! "A day in the project" (architecture §17): the built `caster` binary drives one project from `init` to an
//! executor's fetched work, through the CLI and the hook stdin fixtures of `tests/fixtures/hooks/`, with the real
//! `FlowGate` (the generated git hooks run the gate) and `fake-exec` as the executor CLI.
//!
//! 1. `init --yes`, then the owner sets the gate and commits through the generated pre-commit hook
//! 2. `doctor` (green)
//! 3. `slice new`
//! 4. `brief new` + `lint` (+ `brief commit`, `lane plan`, the orchestrator's registration and its lane launch)
//! 5. SubagentStart
//! 6. `lane commit` (after the raw `git commit` the PreToolUse hook corrects), then PostToolUse
//! 7. SubagentStop report
//! 8. `review record` + `decide` (after `review packet` and the reviewer launch it admits)
//! 9. `merge stage` + `finish`
//! 10. `push`
//! 11. a simulated UserPromptSubmit `signoff`
//! 12. a StopFailure `cut` of a second lane
//! 13. `recover`
//! 14. an executor `run` + `fetch`
//!
//! The goldens are the ledger, `status --card` and STATUS.md, with timestamps, SHAs and paths redacted. After the
//! adoption commit only the documented ops touch the repository: no raw `git commit` plans a slice.

mod common;

use common::*;
use serde_json::{Value, json};
use std::path::PathBuf;

const S1: &str = "G1-S1";
const S2: &str = "G1-S2";
const S3: &str = "G1-S3";
const LANE_AGENT: &str = "a3f9c2e1b07d44a51";
const CUT_AGENT: &str = "b4c5d6e7f8091a2b3";

/// A complete brief for `id` whose acceptance checks that `file` exists.
fn brief(id: &str, title: &str, file: &str, executor: &str) -> String {
    format!(
        "# {id}: {title}\n\
         <!-- caster mode=FULL executor={executor} effort=high -->\n\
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

/// A review record in a fenced block, with one finding at `sha`.
fn review(id: &str, sha: &str) -> String {
    let record = json!({
        "id": id, "sha": sha, "reviewer": "sonnet",
        "lenses": [{"name": "correctness", "score": 8}, {"name": "tests", "score": 7}],
        "verdict": "merge_with_fixes",
        "confirmed": "The greeting file exists and holds one line.",
        "findings": [{
            "n": 1, "severity": "SHOULD", "lens": "tests", "file": "src/greeting.txt", "line": 1,
            "summary": "No test reads the file.", "evidence": "tests/ has no greeting test",
            "failure_scenario": "the file is emptied and nothing fails", "fix": "add a test", "decision": null
        }],
        "also": []
    });
    format!("Review done.\n\n```json\n{record}\n```\n")
}

/// The `gate.verify` line `init` writes for the generic preset: the bootstrap, as a TOML literal string (E5a).
fn bootstrap_line() -> String {
    format!("verify = '{}'", caster_adopt::BOOTSTRAP_VERIFY)
}

/// The scenario's world after step 1: `init --yes`, the owner's gate settings, `gate install` and the commit.
fn adopted() -> World {
    let w = World::with_readme();
    let init = w.ok(&["init", "--yes", "--id", PROJECT]);
    assert_eq!(init["preset"], "generic");
    assert!(init["result"].is_object(), "init applied: {init:#}");
    let toml_path = w.root().join("caster.toml");
    let text = std::fs::read_to_string(&toml_path).unwrap();
    assert!(
        text.contains(&bootstrap_line()),
        "the generic preset gets the bootstrap gate: {text}"
    );
    let text = text
        .replace(&bootstrap_line(), &format!("verify = \"{VERIFY}\""))
        .replace("require_private = \"verify\"", "require_private = false")
        + "\n[[owner_gates]]\nname = \"milestone-1\"\ncovers = [\"G1-*\"]\n\n[executors.kimi]\nenabled = true\n";
    std::fs::write(&toml_path, text).unwrap();
    // The hook bakes in `verify`, so a changed gate needs `gate install` (the init text says so).
    let installed = w.ok(&["gate", "install"]);
    assert_eq!(installed["ok"], true, "{installed:#}");
    w.git_in(w.root(), &["add", "-A"]);
    w.commit_in(w.root(), "Owner 2026-01-01: adopt caster\n\nCaster-Stage: owner");
    assert_eq!(w.git_in(w.root(), &["status", "--porcelain"]), "");
    w
}

/// `slice new --commit` for `id`: the plan commit, with the plan subject and trailer, through the hooks.
fn plan_slice(w: &World, id: &str, title: &str, extra: &[&str]) {
    let mut args = vec!["slice", "new", id, "--title", title, "--commit"];
    args.extend_from_slice(extra);
    let new = w.ok(&args);
    assert_eq!(new["slice"]["id"], id);
    assert_eq!(new["plan_path"], "docs/process/plan.toml");
    assert_eq!(new["subject"], format!("Plan G1: {title}"));
    assert_eq!(new["sha"], w.repo.head());
    let body = w.git_in(w.root(), &["log", "-1", "--format=%B"]);
    assert!(body.contains(&format!("Caster-Plan: {id}")), "{body}");
    assert_eq!(
        w.git_in(w.root(), &["status", "--porcelain"]),
        "",
        "the plan is committed"
    );
}

/// `brief new`, the brief written in full, `brief lint` and `brief commit`; returns the brief commit.
fn brief_slice(w: &World, id: &str, text: &str, executor: Option<&str>) -> String {
    let mut args = vec!["brief", "new", id];
    if let Some(e) = executor {
        args.extend(["--executor", e]);
    }
    let new = w.ok(&args);
    let rel = new["path"].as_str().unwrap().to_string();
    assert_eq!(rel, format!("docs/process/briefs/{id}.md"));
    // The skeleton's placeholders fail the lint (exit 10, findings).
    let (skeleton, code) = w.envelope_in(w.root(), &["brief", "lint", id], &[]);
    assert_eq!(
        (skeleton["data"]["ok"].clone(), code),
        (json!(false), 10),
        "{skeleton:#}"
    );
    std::fs::write(w.root().join(&rel), text).unwrap();
    let lint = w.ok(&["brief", "lint", id]);
    assert_eq!(lint["ok"], true, "{lint:#}");
    assert_eq!(lint["briefs"][0]["findings"], json!([]));
    let committed = w.ok(&["brief", "commit", id, "-m", &format!("brief {id}")]);
    assert_eq!(committed["subject"], format!("Brief {id}: brief {id}"));
    assert_eq!(
        w.git_in(w.root(), &["status", "--porcelain"]),
        "",
        "slice new --commit, brief new, lint and commit leave nothing behind"
    );
    committed["sha"].as_str().unwrap().to_string()
}

/// The orchestrator's lane launch for `id` (PreToolUse on the Agent tool), then the agent's worktree and its
/// SubagentStart. Returns the worktree.
fn launch_lane(w: &World, id: &str, agent: &str) -> PathBuf {
    let plan = w.ok(&["lane", "plan", id]);
    assert_eq!(plan["agent"], "caster:lane");
    assert_eq!(plan["warnings"], json!([]));
    let prompt = plan["prompt"].as_str().unwrap();
    assert!(prompt.starts_with(&format!("Slice {id}. Brief ")), "{prompt}");
    let root = fwd(w.root());
    let scratch = fwd(w.scratch());
    let launch = fill(
        &fixture("hooks/pre-tool-use.lane-launch.json"),
        &[("scratch", &scratch), ("root", &root), ("id", id), ("prompt", prompt)],
    );
    assert_eq!(w.hook("pre-tool-use", &launch), Value::Null, "the launch is admitted");

    // Claude Code makes the lane's worktree on a `worktree-agent-*` branch from the integration head.
    let lane = w.scratch().join("lanes").join(format!("agent-{}", &agent[..8]));
    let branch = format!("worktree-agent-{}", &agent[..8]);
    w.git_in(w.root(), &["worktree", "add", "-q", "-b", &branch, &fwd(&lane), "main"]);
    let start = fill(
        &fixture("hooks/subagent-start.lane.json"),
        &[("scratch", &scratch), ("lane", &fwd(&lane)), ("agent", agent)],
    );
    let started = w.hook("subagent-start", &start);
    let context = started["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(context.contains(&format!("caster lane setup --id {id}")), "{context}");
    lane
}

/// The lane's own environment: the agent marker SessionStart puts into every agent Bash command.
const LANE_ENV: &[(&str, &str)] = &[("CASTER_AGENT_SHELL", "1"), ("CASTER_SESSION", "orch-1")];

fn lane_by_id<'a>(lanes: &'a Value, id: &str) -> &'a Value {
    lanes["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == id)
        .unwrap_or_else(|| panic!("no lane {id} in {lanes:#}"))
}

fn lanes_json(w: &World) -> Value {
    serde_json::from_str(&std::fs::read_to_string(w.ops().join("lanes.json")).unwrap()).unwrap()
}

/// A directory with a copy of the binary under test and `fake-exec` standing in for `caster-guard` beside it:
/// `executor install` copies the guard found beside the running `caster`, and only `caster` and the testkit
/// are built for these tests (A1's real-guard smoke covers the guard itself).
fn bin_with_guard(w: &World) -> PathBuf {
    let dir = w.scratch().join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = std::env::consts::EXE_SUFFIX;
    let caster = dir.join(format!("caster{exe}"));
    if std::fs::hard_link(caster_bin(), &caster).is_err() {
        std::fs::copy(caster_bin(), &caster).unwrap();
    }
    std::fs::copy(
        caster_testkit::built_bin("fake-exec"),
        dir.join(format!("caster-guard{exe}")),
    )
    .unwrap();
    caster
}

/// The machine's executor entry: `fake-exec` as the CLI, with its settings passed through.
fn executor_entry(w: &World) -> String {
    format!(
        "\n[[executors]]\nname = \"kimi\"\nkind = \"kimi\"\nproject = \"{PROJECT}\"\nclone = '{}'\nhome = '{}'\n\
         cli = '{}'\nquota = false\npath_extra = ['{}']\nenv_pass = [\"FAKE_EXEC_COMMIT\", \"FAKE_EXEC_ID\"]\n",
        fwd(&w.exec_clone),
        fwd(&w.exec_home),
        fwd(&caster_testkit::built_bin("fake-exec")),
        fwd(&git_dir()),
    )
}

/// Step 14's preparation: the executor entry, its clone and its installation. Returns `executor clone`'s data.
fn prepare_executor(w: &mut World) -> Value {
    w.user_config(&executor_entry(w));
    let listed = w.ok(&["executor", "list"]);
    let kimi = &listed["executors"][0];
    assert_eq!(
        (kimi["enabled"].clone(), kimi["configured"].clone()),
        (json!(true), json!(true))
    );
    let cloned = w.ok(&["executor", "clone", "kimi"]);
    assert!(
        cloned["sparse"].as_array().unwrap().iter().any(|p| p == "!/CLAUDE.md"),
        "{cloned:#}"
    );
    let bin = bin_with_guard(w);
    let mut cmd = w.cmd_with(&bin, w.root());
    cmd.args(["executor", "install", "kimi", "--yes", "--json"]);
    let out = cmd.output().unwrap();
    let env = one_json(&String::from_utf8_lossy(&out.stdout)).unwrap();
    assert!(env["ok"] == true, "executor install: {env:#}");
    assert!(env["data"]["plan"]["steps"].as_array().is_some_and(|s| !s.is_empty()));
    cloned
}

#[test]
fn scenario_a_day_in_the_project() {
    // 1. init --yes, the owner's gate, gate install, and the adoption commit through the generated hook.
    let mut w = adopted();
    let root = fwd(w.root());
    let scratch = fwd(w.scratch());
    assert_eq!(w.git_in(w.root(), &["config", "core.hooksPath"]), ".caster/hooks");
    assert!(w.root().join(".caster/hooks/pre-commit").is_file());

    // 2. doctor: green. Warnings are facts about this machine (no claude CLI, caster not on PATH), never failures.
    let doctor = w.ok(&["doctor"]);
    assert_eq!(doctor["ok"], true, "{doctor:#}");
    let failed: Vec<&Value> = doctor["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["status"] == "fail")
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    for id in ["CFG001", "GIT001", "GIT002", "GIT003"] {
        let c = doctor["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap();
        assert_eq!(c["status"], "pass", "{c:#}");
    }

    // 3. slice new.
    plan_slice(&w, S1, "Add the greeting", &[]);
    let slices = w.ok(&["slice", "list"]);
    assert!(slices.to_string().contains(S1), "{slices:#}");

    // 4. brief new + lint, brief commit; the owner makes this session the orchestrator; lane plan and launch.
    let brief_sha = brief_slice(
        &w,
        S1,
        &brief(S1, "Add the greeting", "src/greeting.txt", "claude"),
        None,
    );
    let orchestrate = fill(
        &fixture("hooks/user-prompt.orchestrate.json"),
        &[("scratch", &scratch), ("root", &root)],
    );
    let registered = w.hook("user-prompt", &orchestrate);
    assert_eq!(
        registered["hookSpecificOutput"]["additionalContext"],
        format!("This session is the orchestrator of {PROJECT} (owner prompt).")
    );
    let session = fill(
        &fixture("hooks/session-start.orchestrator.json"),
        &[("scratch", &scratch), ("root", &root)],
    );
    let card = w.hook("session-start", &session);
    let facts = card["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(facts.contains(S1) && facts.chars().count() <= 1500, "{facts}");
    assert!(
        !facts.contains("\"do\""),
        "the hook copy of the card carries no payloads: {facts}"
    );

    // 5. SubagentStart: the pending launch becomes a running lane with its worktree, branch and base.
    let lane = launch_lane(&w, S1, LANE_AGENT);
    let lanes = lanes_json(&w);
    let l = lane_by_id(&lanes, S1);
    assert_eq!(l["state"], "running");
    assert_eq!(l["agent_id"], LANE_AGENT);
    assert_eq!(l["base"], w.repo.head());

    // 6. The lane's raw `git commit` is corrected to `lane commit`, which commits through the main root's hook.
    let set = w.ok_in(&lane, &["lane", "setup", "--id", S1], LANE_ENV);
    assert_eq!(set["id"], S1);
    let raw = fill(
        &fixture("hooks/pre-tool-use.lane-git-commit.json"),
        &[("scratch", &scratch), ("lane", &fwd(&lane)), ("agent", LANE_AGENT)],
    );
    let denied = w.hook("pre-tool-use", &raw);
    let hso = &denied["hookSpecificOutput"];
    assert_eq!(hso["permissionDecision"], "deny", "{denied:#}");
    let reason = hso["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.contains(&format!("Use: caster lane commit {S1}")), "{reason}");
    std::fs::create_dir_all(lane.join("src")).unwrap();
    std::fs::write(lane.join("src/greeting.txt"), "hello\n").unwrap();
    w.git_in(&lane, &["add", "--", "src/greeting.txt"]);
    let committed = w.ok_in(&lane, &["lane", "commit", S1, "-m", "add the greeting"], LANE_ENV);
    let lane_sha = committed["sha"].as_str().unwrap().to_string();
    assert_eq!(committed["subject"], format!("{S1}: add the greeting"));
    assert_eq!(committed["gate"]["result"], "pass");
    assert_eq!(lane_sha, w.git_in(&lane, &["rev-parse", "HEAD"]));
    let post = fill(
        &fixture("hooks/post-tool-use.lane-commit.json"),
        &[
            ("scratch", &scratch),
            ("lane", &fwd(&lane)),
            ("agent", LANE_AGENT),
            ("id", S1),
        ],
    );
    let after = w.hook("post-commit", &post);
    assert_ne!(after["decision"], "block", "the commit has its gate pass: {after:#}");

    // 7. SubagentStop: the lane's report is recorded, with its cost from the agent transcript.
    let transcript = fwd(&repo_root().join("fixtures/transcripts/lane.jsonl"));
    let stop = fill(
        &fixture("hooks/subagent-stop.lane-report.json"),
        &[
            ("scratch", &scratch),
            ("lane", &fwd(&lane)),
            ("agent", LANE_AGENT),
            ("id", S1),
            ("sha7", &lane_sha[..7]),
            ("transcript", &transcript),
        ],
    );
    let stopped = w.hook("subagent-stop", &stop);
    assert_ne!(stopped["decision"], "block", "a well-formed report passes: {stopped:#}");
    let shown = w.ok(&["lane", "show", S1]);
    assert_eq!(shown["report"]["accepted"], "yes");
    assert_eq!(shown["report"]["sha"], &lane_sha[..7]);

    // 8. review packet; the reviewer launch with exactly the packet's prompt is admitted; record and decide.
    let packet = w.ok(&["review", "packet", S1]);
    assert_eq!(packet["sha"], lane_sha.as_str());
    assert_eq!(packet["brief_commit"], brief_sha.as_str());
    let reviewer = fill(
        &fixture("hooks/pre-tool-use.reviewer-launch.json"),
        &[
            ("scratch", &scratch),
            ("root", &root),
            ("id", S1),
            ("prompt", packet["prompt"].as_str().unwrap()),
        ],
    );
    let admitted = w.hook("pre-tool-use", &reviewer);
    assert_ne!(
        admitted["hookSpecificOutput"]["permissionDecision"], "deny",
        "the packet's own prompt is admitted: {admitted:#}"
    );
    let tampered = reviewer.replace("Blind review of", "A friendly review of");
    let refused = w.hook("pre-tool-use", &tampered);
    assert_eq!(
        refused["hookSpecificOutput"]["permissionDecision"], "deny",
        "{refused:#}"
    );

    let file = w.scratch().join("review-g1-s1.md");
    std::fs::write(&file, review(S1, &lane_sha[..7])).unwrap();
    let recorded = w.ok(&["review", "record", S1, "--file", &fwd(&file)]);
    assert_eq!(
        (recorded["findings"].clone(), recorded["undecided"].clone()),
        (json!(1), json!([1]))
    );
    let (check, code) = w.envelope_in(w.root(), &["review", "check", S1], &[]);
    assert_eq!(
        (check["data"]["ok"].clone(), code),
        (json!(false), 10),
        "undecided: {check:#}"
    );
    let decided = w.ok(&[
        "review",
        "decide",
        S1,
        "1",
        "later",
        "--reason",
        "a test lands with G1-S2",
    ]);
    assert_eq!(decided["undecided"], json!([]));
    assert_eq!(w.ok(&["review", "check", S1])["ok"], true);

    // 9. merge stage + finish, in the main checkout (the integration worktree).
    let staged = w.ok(&["merge", "stage", S1]);
    assert_eq!(staged["picked"], json!([lane_sha]));
    assert_eq!(staged["regen_clean"], true);
    let merged = w.ok(&["merge", "finish", S1, "--summary", "the greeting"]);
    assert_eq!(
        merged["subject"],
        format!("{S1} merged (claude {}): the greeting", &lane_sha[..7])
    );
    assert_eq!(merged["gate"]["result"], "pass");
    assert_eq!(merged["acceptance"]["ok"], true);
    assert_eq!(merged["sha"], w.repo.head());
    assert_eq!(
        std::fs::read_to_string(w.root().join("src/greeting.txt")).unwrap(),
        "hello\n"
    );

    // 10. push: the only route to the remote, with an explicit refspec.
    let pushed = w.ok(&["push"]);
    assert_eq!(
        (pushed["pushed"].clone(), pushed["fast_forward"].clone()),
        (json!(true), json!(true))
    );
    let origin = fwd(w.repo.origin());
    assert_eq!(
        w.git_in(w.root(), &["--git-dir", &origin, "rev-parse", "refs/heads/main"]),
        w.repo.head()
    );

    // 11. The owner types `signoff milestone-1`: an owner act with its prompt provenance.
    let signoff = fill(
        &fixture("hooks/user-prompt.signoff.json"),
        &[("scratch", &scratch), ("root", &root)],
    );
    let signed = w.hook("user-prompt", &signoff);
    assert_eq!(
        signed["hookSpecificOutput"]["additionalContext"],
        "Owner act recorded: sign-off of milestone-1."
    );
    let owner = w.ok(&["owner", "state"]);
    assert_eq!(owner["gates"][0]["signed_off"], true, "{owner:#}");
    // The same words typed by an agent's nested session record nothing.
    let nested = w.hook_with("user-prompt", &signoff, &[("CASTER_AGENT_SHELL", "1")]);
    assert!(
        !nested.to_string().contains("Owner act recorded"),
        "a nested session is never the owner: {nested:#}"
    );

    // 12. A second lane is cut by a usage limit.
    plan_slice(&w, S2, "Add the farewell", &[]);
    brief_slice(
        &w,
        S2,
        &brief(S2, "Add the farewell", "src/farewell.txt", "claude"),
        None,
    );
    let lane2 = launch_lane(&w, S2, CUT_AGENT);
    let cut = fill(
        &fixture("hooks/stop-failure.lane.json"),
        &[("scratch", &scratch), ("lane", &fwd(&lane2)), ("agent", CUT_AGENT)],
    );
    w.hook("stop-failure", &cut);
    let last = w.ledger().last().cloned().unwrap();
    assert_eq!(last["kind"], "cut");
    assert_eq!(last["lanes"], json!([S2]));
    assert_eq!(lane_by_id(&lanes_json(&w), S2)["state"], "cut");

    // 13. recover: the cut lane is relaunched on its surviving worktree.
    let recovered = w.ok(&["recover"]);
    let action = &recovered["actions"][0];
    assert_eq!(
        (action["kind"].clone(), action["id"].clone()),
        (json!("relaunch"), json!(S2))
    );
    assert_eq!(action["do"]["args"]["resume"], fwd(&lane2));

    // 14. An executor runs a slice in its own clone; its work reaches the primary only by fetch.
    prepare_executor(&mut w);
    plan_slice(&w, S3, "Add the motto", &["--executor", "kimi"]);
    brief_slice(
        &w,
        S3,
        &brief(S3, "Add the motto", "src/motto.txt", "kimi"),
        Some("kimi"),
    );
    assert_eq!(w.ok(&["push"])["pushed"], true);
    let before = w.repo.head();
    let run = w.ok_in(
        w.root(),
        &["run", S3, "--executor", "kimi"],
        &[("FAKE_EXEC_COMMIT", "src/motto.txt"), ("FAKE_EXEC_ID", S3)],
    );
    assert_eq!(
        (run["exit"].clone(), run["timed_out"].clone()),
        (json!(0), json!(false))
    );
    assert_eq!(run["handoff"]["accepted"], "yes");
    let head = run["branch_head"].as_str().unwrap().to_string();
    assert_ne!(head, before, "the executor committed on its branch");
    let fetched = w.ok(&["executor", "fetch", "kimi", S3]);
    assert_eq!(fetched["git_ref"], format!("refs/caster/kimi/{S3}"));
    assert_eq!(fetched["sha"], head.as_str());
    assert_eq!(w.repo.sha(&format!("refs/caster/kimi/{S3}")), head);
    assert_eq!(w.repo.head(), before, "fetch moves no branch of the primary");

    // The goldens: the ledger, the card and STATUS.md.
    assert_eq!(
        kind_ids(&w.ledger()),
        [
            "txn",
            "session.role",
            "owner.act",
            "lane.started G1-S1",
            // `lane commit` runs the gate before it commits, so the lane's pass is in the ledger too.
            "gate.passed G1-S1",
            "commit G1-S1",
            "lane.reported G1-S1",
            "cost G1-S1",
            "review.recorded G1-S1",
            "finding.decided G1-S1",
            "acceptance.run G1-S1",
            "gate.passed",
            "merged G1-S1",
            "pushed",
            "owner.act",
            "lane.started G1-S2",
            "cut",
            "pushed",
            "executor.run G1-S3"
        ]
        .map(String::from)
        .to_vec(),
        "{:#?}",
        w.ledger()
    );
    let ledger: Vec<String> = w.ledger().iter().map(|l| golden(&w, &l.to_string())).collect();
    insta::assert_snapshot!("scenario_ledger", ledger.join("\n"));

    let (envelope, code) = w.envelope_in(w.root(), &["status", "--card"], &[]);
    assert_eq!(
        (code, envelope["data_contract"].clone()),
        (0, json!("caster.status.card/1")),
        "the card has its own contract"
    );
    let full = w.envelope_in(w.root(), &["status", "--full"], &[]).0;
    assert_eq!(full["data_contract"], "caster.status/1");
    let card = envelope["data"].clone();
    insta::assert_snapshot!(
        "scenario_status_card",
        golden(&w, &serde_json::to_string_pretty(&card).unwrap())
    );

    let status = std::fs::read_to_string(w.root().join("docs/process/STATUS.md")).unwrap();
    insta::assert_snapshot!("scenario_status_md", redact_volatile(&status));
}

/// A golden's text: the agents named, then paths, timestamps and SHAs redacted.
fn golden(w: &World, text: &str) -> String {
    let named = text
        .replace(LANE_AGENT, "[lane-agent]")
        .replace(&LANE_AGENT[..8], "[lane-agent]")
        .replace(CUT_AGENT, "[cut-agent]")
        .replace(&CUT_AGENT[..8], "[cut-agent]");
    redact_volatile(&w.redact_paths(&named))
}

/// Step 14 in a repository adopted with the defaults and pushed: the executor's tree, cloned from the origin,
/// does not leak the primary's agent (the agents' worktree dir is ignored from inside `.claude/`, which the
/// sparse tree hides).
#[test]
fn executor_runs_in_a_default_init_repo() {
    let mut w = adopted();
    plan_slice(&w, S3, "Add the motto", &["--executor", "kimi"]);
    brief_slice(
        &w,
        S3,
        &brief(S3, "Add the motto", "src/motto.txt", "kimi"),
        Some("kimi"),
    );
    // The executor clones the origin, so the adoption must be there.
    assert_eq!(w.ok(&["push"])["pushed"], true);
    let cloned = prepare_executor(&mut w);
    assert_eq!(cloned["leaks"], json!([]), "the init-written files leak: {cloned:#}");
    let run = w.ok_in(
        w.root(),
        &["run", S3, "--executor", "kimi"],
        &[("FAKE_EXEC_COMMIT", "src/motto.txt"), ("FAKE_EXEC_ID", S3)],
    );
    assert_eq!(run["exit"], 0);
}

/// Step 14 when the primary's origin is a relative URL (`../origin.git`, as a clone made with a relative path
/// leaves it): the executor's clone reaches the same origin, resolved against the main root, and `run` accepts
/// that clone.
#[test]
fn executor_runs_with_a_relative_origin_url() {
    let mut w = adopted();
    w.git_in(w.root(), &["remote", "set-url", "origin", "../origin.git"]);
    plan_slice(&w, S3, "Add the motto", &["--executor", "kimi"]);
    brief_slice(
        &w,
        S3,
        &brief(S3, "Add the motto", "src/motto.txt", "kimi"),
        Some("kimi"),
    );
    // The executor clones the origin, so the adoption and the brief must be there.
    assert_eq!(w.ok(&["push"])["pushed"], true);
    prepare_executor(&mut w);
    let run = w.ok_in(
        w.root(),
        &["run", S3, "--executor", "kimi"],
        &[("FAKE_EXEC_COMMIT", "src/motto.txt"), ("FAKE_EXEC_ID", S3)],
    );
    assert_eq!(run["exit"], 0);
    assert_eq!(run["handoff"]["accepted"], "yes");
}

/// `init --yes` on a repository with no toolchain writes a `caster.toml` that loads: `status` and
/// `config validate` work before the owner picks a gate. Since E5a the gate is the bootstrap, which passes until the
/// owner sets the project's own command, so validation has nothing to report about it.
#[test]
fn init_writes_a_loadable_config_on_a_generic_repo() {
    let w = World::with_readme();
    let init = w.ok(&["init", "--yes", "--id", PROJECT]);
    assert_eq!(
        (init["verify"].as_str(), init["bootstrap"].as_bool()),
        (Some(caster_adopt::BOOTSTRAP_VERIFY), Some(true)),
        "{init:#}"
    );
    let text = std::fs::read_to_string(w.root().join("caster.toml")).unwrap();
    assert!(text.contains(&bootstrap_line()), "{text}");
    let validated = w.ok(&["config", "validate"]);
    assert_eq!(validated["ok"], true, "{validated:#}");
    assert!(
        !validated.to_string().contains("gate.verify is not set"),
        "{validated:#}"
    );
    assert_eq!(w.ok(&["status", "--card"])["project"], PROJECT);
}

/// `slice new --commit` refused by the gate (a `gate.verify` that fails refuses every commit) leaves nothing
/// behind: the plan write and its staging are undone, so the same command runs again, and succeeds once the owner
/// sets a gate that passes.
#[test]
fn slice_new_commit_refused_by_the_gate_can_run_again() {
    let w = World::with_readme();
    w.ok(&["init", "--yes", "--id", PROJECT]);
    // A gate that fails: the hook bakes in `verify`, so the changed gate needs `gate install`.
    let toml_path = w.root().join("caster.toml");
    let text = std::fs::read_to_string(&toml_path).unwrap();
    assert!(text.contains(&bootstrap_line()), "{text}");
    std::fs::write(&toml_path, text.replace(&bootstrap_line(), "verify = \"exit 1\"")).unwrap();
    assert_eq!(w.ok(&["gate", "install"])["ok"], true);
    w.git_in(w.root(), &["add", "-A"]);
    // The refusing hook would stop the adoption commit too; the fixture's owner skips it here.
    w.git_in(
        w.root(),
        &[
            "commit",
            "-q",
            "--no-verify",
            "-m",
            "Owner 2026-01-01: adopt caster\n\nCaster-Stage: owner",
        ],
    );
    let head = w.repo.head();
    let plan = w.root().join("docs/process/plan.toml");
    let plan_before = std::fs::read(&plan).ok();
    for attempt in 1..=2 {
        let (err, _) = w.fail(&["slice", "new", S1, "--title", "Add the greeting", "--commit"]);
        assert_eq!(err["code"], "GIT_FAILED", "attempt {attempt}: {err:#}");
        assert_eq!(w.repo.head(), head, "attempt {attempt}: no commit");
        assert_eq!(
            w.git_in(w.root(), &["status", "--porcelain"]),
            "",
            "attempt {attempt}: the refused plan commit leaves the tree clean"
        );
        assert_eq!(std::fs::read(&plan).ok(), plan_before, "attempt {attempt}");
    }
    // The owner sets the gate and reinstalls the hook; the same command now commits the plan.
    let text = std::fs::read_to_string(&toml_path)
        .unwrap()
        .replace("verify = \"exit 1\"", &format!("verify = \"{VERIFY}\""))
        .replace("require_private = \"verify\"", "require_private = false");
    std::fs::write(&toml_path, text).unwrap();
    assert_eq!(w.ok(&["gate", "install"])["ok"], true);
    w.git_in(w.root(), &["add", "-A"]);
    w.commit_in(w.root(), "Owner 2026-01-01: set the gate\n\nCaster-Stage: owner");
    plan_slice(&w, S1, "Add the greeting", &[]);
}

/// The README quickstart, read from the README itself, runs as written on a fresh repository: every line exits 0.
/// `scripts/readme-quickstart.sh` runs the same block through `sh` in docs CI; this keeps the bar in the cargo
/// acceptance too, so a change to the quickstart text or to a command it uses fails here first.
#[test]
fn readme_quickstart_runs_as_written_on_a_fresh_repository() {
    let readme = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../README.md"))
        .expect("the workspace README");
    let lines = quickstart_lines(&readme);
    assert!(lines.len() >= 3, "the quickstart block: {lines:?}");
    let w = World::with_readme();
    for line in &lines {
        let words = shell_words(line);
        assert_eq!(
            words.first().map(String::as_str),
            Some("caster"),
            "a quickstart line runs caster: {line}"
        );
        let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
        let run = w.run_in(w.root(), &args, &[]);
        assert_eq!(
            run.code, 0,
            "`{line}` failed as written:\n{}\n{}",
            run.stdout, run.stderr
        );
    }
}

/// The lines of the first `sh` block after `<!-- caster quickstart -->`, as the docs script extracts them.
fn quickstart_lines(readme: &str) -> Vec<String> {
    let mut it = readme
        .lines()
        .skip_while(|l| !l.contains("<!-- caster quickstart -->"))
        .skip(1);
    let _ = it
        .by_ref()
        .find(|l| matches!(l.trim_end(), "```sh" | "```bash" | "```shell"));
    it.take_while(|l| l.trim_end() != "```")
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// Splits a quickstart line into words: whitespace separates, double quotes group.
fn shell_words(line: &str) -> Vec<String> {
    let (mut words, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            c if c.is_whitespace() && !quoted => {
                if any {
                    words.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => (cur.push(c), any = true).0,
        }
    }
    assert!(!quoted, "unbalanced quote in quickstart line: {line}");
    if any {
        words.push(cur);
    }
    words
}
