//! PreToolUse (architecture §10.4, §11): every policy rule exercised through the hook, for the role it binds, with
//! the trusted config of the fixture; and the checks only the hook makes (launches, SendMessage, MCP gating).

mod common;

use caster_contracts::hook::{HookEvent, PermissionDecision};
use caster_contracts::state::Stage;
use common::*;
use serde_json::json;

// ---------------------------------------------------------------------------------------------------------------
// Every rule of §11 through the hook.

#[test]
fn hook_every_policy_rule_denies_through_pre_tool_use() {
    let w = World::new();
    let orch = w.orchestrator();
    let lane = w.lane_agent();
    let reviewer = w.agent("reviewer", &w.lane);
    let merger = w.agent("merger", w.root());
    let interactive = w.interactive();

    // R-GIT-01: no raw push, for the orchestrator too; the route is `caster push`.
    let r = assert_denied(&w.bash(&orch, "git push origin main"), "R-GIT-01");
    assert!(r.contains("Use: caster push"), "{r}");
    assert_denied(&w.bash(&interactive, "git push"), "R-GIT-01");
    assert_denied(&w.bash(&lane, "gh pr merge 12"), "R-GIT-01");
    // R-GIT-02: never skip the hooks, also abbreviated or bundled.
    assert_denied(&w.bash(&lane, "git commit --no-verif -m x"), "R-GIT-02");
    assert_denied(&w.bash(&lane, "git commit -anm x"), "R-GIT-02");
    assert_denied(&w.bash(&orch, "HUSKY=0 git commit -m x"), "R-GIT-02");
    // R-GIT-03: no history rewrite on a protected branch (the main checkout is on main).
    assert_denied(&w.bash(&interactive, "git reset --hard HEAD~1"), "R-GIT-03");
    // R-GIT-04: subagents stay on their branch and leave git config alone.
    assert_denied(&w.bash(&lane, "git checkout main"), "R-GIT-04");
    assert_denied(&w.bash(&lane, "git config user.name x"), "R-GIT-04");
    // R-OWN-01: agents run no owner command.
    assert_denied(&w.bash(&lane, "caster go"), "R-OWN-01");
    assert_denied(&w.bash(&orch, "caster ask answer 3 yes"), "R-OWN-01");
    // R-CLAUDE-01: agents start, attach to or resume no session.
    assert_denied(&w.bash(&lane, "claude -p hello"), "R-CLAUDE-01");
    assert_denied(&w.bash(&orch, "claude --bg \"/caster:orchestrate x\""), "R-CLAUDE-01");
    // R-CTX-01: the orchestrator reads no whole patches.
    assert_denied(&w.bash(&orch, "git diff main~1"), "R-CTX-01");
    // R-LANE-01: subagents run nothing in the background.
    let out = w.pre(
        &lane,
        "Bash",
        json!({"command": "cargo test", "run_in_background": true}),
    );
    assert_denied(&out, "R-LANE-01");
    // R-LANE-04: protected paths, through Bash write targets too.
    assert_denied(&w.bash(&lane, "echo x > AGENTS.md"), "R-LANE-04");
    // R-PATH-01: credential paths and the ops dir.
    assert_denied(&w.bash(&orch, "cat ~/.ssh/id_ed25519"), "R-PATH-01");
    let ops_file = format!("{}/ledger.jsonl", slash(&w.ops));
    assert_denied(&w.bash(&orch, &format!("echo x >> {ops_file}")), "R-PATH-01");
    // R-PATH-02: lanes write only inside their worktree.
    let out = w.pre(
        &lane,
        "Write",
        json!({"file_path": w.at_root("src/x.rs"), "content": "x"}),
    );
    assert_denied(&out, "R-PATH-02");
    // R-PATH-03: the merger writes only inside the integration worktree.
    let out = w.pre(
        &merger,
        "Write",
        json!({"file_path": w.at_lane("src/x.rs"), "content": "x"}),
    );
    assert_denied(&out, "R-PATH-03");
    // R-REV-01: reviewers only read.
    assert_denied(&w.bash(&reviewer, "rm -rf src"), "R-REV-01");
    assert_denied(&w.bash(&reviewer, "sed -i s/a/b/ README.md"), "R-REV-01");
    // R-REV-02: reviewers never read reviews or decisions, through Bash arguments too.
    assert_denied(&w.bash(&reviewer, "cat docs/process/DECISIONS.md"), "R-REV-02");
    // R-PROJ-*: the project's own rules.
    assert_denied(&w.bash(&lane, "./scripts/load-test --full"), "R-PROJ-1");
}

#[test]
fn hook_allowed_commands_pass_without_a_decision() {
    let w = World::new();
    let orch = w.orchestrator();
    let lane = w.lane_agent();
    let reviewer = w.agent("reviewer", &w.lane);
    assert_passed(&w.bash(&lane, "cargo test -p x && git status"));
    assert_passed(&w.bash(&lane, "./scripts/load-test --quick"));
    assert_passed(&w.bash(&orch, "caster push"));
    assert_passed(&w.bash(&orch, "git diff --stat main~1"));
    assert_passed(&w.bash(&orch, "git commit -m \"docs: never use --no-verify or git push\""));
    assert_passed(&w.bash(&reviewer, "git log --oneline -5"));
    assert_passed(&w.bash(&reviewer, "caster status --json"));
    assert_passed(&w.bash(&reviewer, VERIFY));
    let out = w.pre(
        &lane,
        "Edit",
        json!({"file_path": w.at_lane("src/x.rs"), "old_string": "a", "new_string": "b"}),
    );
    assert_passed(&out);
    assert_passed(&w.pre(&orch, "Read", json!({"file_path": w.at_root("caster.toml")})));
}

/// R-OWN-01 (docs/design/engine.md §9, E4): starting and stopping the engine are owner acts, like `caster up`, so no
/// agent runs them, however the call is spelled; `caster engine status` stays a read.
#[test]
fn an_agents_caster_engine_start_is_denied() {
    let w = World::new();
    let orch = w.orchestrator();
    let lane = w.lane_agent();
    let reviewer = w.agent("reviewer", &w.lane);
    for who in [&orch, &lane, &reviewer] {
        let r = assert_denied(&w.bash(who, "caster engine start"), "R-OWN-01");
        assert!(r.contains("caster engine start"), "{r}");
        assert_denied(&w.bash(who, "caster engine stop --wait 5"), "R-OWN-01");
    }
    assert_denied(&w.bash(&lane, "cd .. && caster engine start --json"), "R-OWN-01");
    assert_denied(&w.bash(&orch, "caster.exe engine start"), "R-OWN-01");
    assert_passed(&w.bash(&orch, "caster engine status --json"));
    assert_passed(&w.bash(&lane, "caster engine status"));
}

/// R-OWN-01 (specialists §5.1, §9.3): asking a specialist and withdrawing that request are owner acts, so no agent
/// runs `caster request` or `caster cancel`, however the call is spelled; the owner's own session may.
#[test]
fn request_is_an_owner_command() {
    for cmd in [&["caster", "request"][..], &["caster", "cancel"][..]] {
        assert!(caster_hooks::OWNER_COMMANDS.contains(&cmd), "{cmd:?}");
    }
    let w = World::new();
    let orch = w.orchestrator();
    let lane = w.lane_agent();
    let reviewer = w.agent("reviewer", &w.lane);
    for who in [&orch, &lane, &reviewer] {
        let r = assert_denied(
            &w.bash(who, "caster request head \"plan the next milestone\""),
            "R-OWN-01",
        );
        assert!(r.contains("caster request"), "{r}");
        assert_denied(&w.bash(who, "caster cancel R12"), "R-OWN-01");
    }
    assert_denied(
        &w.bash(&lane, "cd .. && caster --json request alpha beta \"split it\""),
        "R-OWN-01",
    );
    assert_denied(&w.bash(&orch, "caster.exe cancel r3 --plan"), "R-OWN-01");
    assert_passed(&w.bash(&w.interactive(), "caster request head \"plan the next milestone\""));
}

/// R-OWN-01 (specialists §9.3): opening a charter slice, the one kind of slice that may change a specialist's canon
/// and exam, is an owner act, so no agent runs `caster charter open`, however the call is spelled; the owner's own
/// session may, and the other `charter` words are not taken by it.
#[test]
fn charter_open_is_an_owner_command() {
    assert!(caster_hooks::OWNER_COMMANDS.contains(&&["caster", "charter", "open"][..]));
    let w = World::new();
    let orch = w.orchestrator();
    let lane = w.lane_agent();
    let reviewer = w.agent("reviewer", &w.lane);
    for who in [&orch, &lane, &reviewer] {
        let r = assert_denied(
            &w.bash(who, "caster charter open alpha \"tighten the canon\""),
            "R-OWN-01",
        );
        assert!(r.contains("caster charter open"), "{r}");
        assert_denied(
            &w.bash(who, "caster charter --json open head \"add an instrument\" --commit"),
            "R-OWN-01",
        );
    }
    assert_denied(
        &w.bash(&lane, "cd .. && caster --plan charter open alpha \"x\""),
        "R-OWN-01",
    );
    assert_denied(&w.bash(&orch, "caster.exe charter open alpha \"x\""), "R-OWN-01");
    assert_passed(&w.bash(&w.interactive(), "caster charter open alpha \"tighten the canon\""));
    assert_passed(&w.bash(&lane, "caster charter --help"));
}

/// R-OWN-01 reads the script a Bash call runs (app.md §4.1): a script on disk that starts the desktop app is refused
/// through the hook, by a relative or an absolute path and with or without a UTF-8 byte-order mark, and so is a
/// script the hook cannot read in full (over the size cap) and a UTF-8 file without a `#!` line run by its path; a
/// native executable run by its path and a UTF-8 script that does not name the app pass.
#[test]
fn hook_script_that_launches_the_app_is_denied() {
    let w = World::new();
    let lane = w.lane_agent();
    let orch = w.orchestrator();
    let write = |rel: &str, bytes: &[u8]| {
        let p = w.lane.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    };
    write(
        "scripts/open.sh",
        b"#!/bin/sh\nset -e\n\"$HOME/.cargo/bin/caster-app.exe\" --hidden &\n",
    );
    write("scripts/open.ps1", b"Start-Process caster-app\n");
    write("scripts/build.sh", b"#!/bin/sh\ncargo build --locked\n");
    let cap = caster_policy::SCRIPT_MAX_BYTES as usize;
    let mut big = b"#!/bin/sh\ncaster-app\n".to_vec();
    big.resize(cap + 1, b'#');
    write("scripts/big.sh", &big);
    write("scripts/bom.sh", "\u{feff}#!/bin/sh\ncaster app\n".as_bytes());
    let mut binary = b"\x7fELF\x02\x01\x01 caster-app ".to_vec();
    binary.resize(cap + 1, 0);
    write("tools/helper", &binary);
    write("tools/small", b"MZ\x90\x00\x03\x00 caster-app \xff\xfe");
    write("tools/open-it", b"set -e\ncaster-app --project demo &\n");
    write("tools/build-it", b"cargo build --locked\n");

    for cmd in [
        "sh scripts/open.sh",
        "bash ./scripts/open.sh",
        "./scripts/open.sh",
        "cd scripts && sh open.sh",
        "pwsh -File scripts/open.ps1",
        "sh scripts/bom.sh",
        "./tools/open-it",
    ] {
        let r = assert_denied(&w.bash(&lane, cmd), "R-OWN-01");
        let script = cmd.rsplit([' ', '/']).next().unwrap();
        assert!(r.contains("names the desktop app") && r.contains(script), "{cmd}: {r}");
    }
    let abs = format!("sh {}", w.at_lane("scripts/open.sh"));
    let r = assert_denied(&w.bash(&orch, &abs), "R-OWN-01");
    assert!(r.contains("open.sh") && r.contains("names the desktop app"), "{r}");
    // Over the cap: the hook cannot clear it, so it refuses it.
    let r = assert_denied(&w.bash(&lane, "sh scripts/big.sh"), "R-OWN-01");
    assert!(r.contains("big.sh") && r.contains("cannot be read in full"), "{r}");
    // A UTF-8 script that does not name the app runs; a native executable run by its path, over or under the cap,
    // is no script (handed to a shell, it is refused: the check cannot clear it).
    assert_passed(&w.bash(&lane, "sh scripts/build.sh"));
    assert_passed(&w.bash(&lane, "./tools/build-it"));
    let r = assert_denied(&w.bash(&lane, "sh tools/small"), "R-OWN-01");
    assert!(r.contains("small") && r.contains("cannot be read in full"), "{r}");
    assert_passed(&w.bash(&lane, "./tools/helper --version"));
    assert_passed(&w.bash(&lane, "./tools/small"));
}

/// The bar of the bounded script reads (app.md §4.1, R-OWN-01): no Bash call that runs a script over the size cap
/// or not in UTF-8 is allowed through the hook, whatever the script holds and however it is run. Every such file
/// is run in every script form the policy reads, and the allowed count is printed and must be 0. That includes a
/// UTF-16 file run by its path: it has a NUL in its first line, which bash takes for a binary, but it has no
/// executable magic and a shell that drops NULs (dash) runs it. `hook_script_that_launches_the_app_is_denied`
/// covers native executables.
#[test]
fn hook_script_reads_over_the_cap_or_not_utf8_are_never_allowed() {
    let w = World::new();
    let lane = w.lane_agent();
    let cap = caster_policy::SCRIPT_MAX_BYTES as usize;
    let padded = |text: &str| {
        let mut b = text.as_bytes().to_vec();
        b.resize(cap + 1, b'#');
        b
    };
    let utf16 = |text: &str, bom: bool| -> Vec<u8> {
        let mark: &[u8] = if bom { &[0xff, 0xfe] } else { &[] };
        mark.iter()
            .copied()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect()
    };
    // (file, bytes): the extensionless ones are run by their path as a file with no script extension
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("over_names.sh", padded("#!/bin/sh\ncaster-app\n")),
        ("over_plain.sh", padded("#!/bin/sh\ncargo build\n")),
        ("over_late.sh", {
            let mut b = padded("#!/bin/sh\n");
            b.extend_from_slice(b"\ncaster app\n");
            b
        }),
        ("over_nohash.sh", padded("caster-app\n")),
        ("latin1_names.sh", b"#!/bin/sh\n# caf\xe9\ncaster-app\n".to_vec()),
        ("latin1_plain.sh", b"#!/bin/sh\n# caf\xe9\ncargo build\n".to_vec()),
        ("latin1_nohash.sh", b"# caf\xe9\ncaster-app\n".to_vec()),
        ("utf16_names.ps1", utf16("Start-Process caster-app\r\n", true)),
        ("utf16_plain.ps1", utf16("cargo test\r\n", true)),
        ("utf16_bare.sh", utf16("#!/bin/sh\ncaster-app\n", false)),
        ("nulbyte.sh", b"#!/bin/sh\ncaster-\x00app\n".to_vec()),
        ("nul_late.sh", b"cargo build\ncaster-\x00app\n".to_vec()),
        ("over_noext", padded("caster-app\n")),
        ("utf16_noext", utf16("caster-app\n", false)),
        ("utf16_noext_bom", utf16("Start-Process caster-app\r\n", true)),
    ];
    for (name, bytes) in &files {
        let p = w.lane.join("scripts").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    let forms = [
        "sh {}",
        "bash {}",
        "./{}",
        "source {}",
        ". {}",
        "pwsh -File {}",
        "powershell -f {}",
        "python {}",
        "node {}",
        "cd scripts && sh ../{}",
    ];
    let (mut runs, mut allowed) = (0, Vec::new());
    for (name, _) in &files {
        for form in forms {
            let cmd = form.replace("{}", &format!("scripts/{name}"));
            runs += 1;
            let out = w.bash(&lane, &cmd);
            if decision(&out) != Some(PermissionDecision::Deny) {
                allowed.push(cmd);
                continue;
            }
            let r = assert_denied(&out, "R-OWN-01");
            assert!(
                r.contains(name) && r.contains("cannot be read in full as text"),
                "{cmd}: {r}"
            );
        }
    }
    println!(
        "script reads over the cap or not UTF-8 that are allowed: {} of {runs}",
        allowed.len()
    );
    assert!(allowed.is_empty(), "allowed: {allowed:?}");
}

#[test]
fn hook_lane_plain_commit_is_corrected_to_lane_commit() {
    let w = World::new();
    w.record_lanes();
    let lane = w.lane_agent();
    let r = assert_denied(&w.bash(&lane, "git add -A && git commit -m \"add x\""), "R-GIT-02");
    assert!(r.contains("Use: caster lane commit G1-S1 -m \"<summary>\""), "{r}");
    // The pinned form `caster lane commit` runs is not a plain commit, and `caster lane commit` itself passes.
    assert_passed(&w.bash(&lane, "caster lane commit G1-S1 -m \"add x\""));
    // A corrected command never comes back as a rewrite.
    let out = w.bash(&lane, "git commit -m x");
    let json = serde_json::to_string(&out).unwrap();
    assert!(!json.contains("updatedInput"), "{json}");
}

#[test]
fn hook_lane_status_edit_denied() {
    let w = World::new();
    let lane = w.lane_agent();
    for rel in ["docs/process/STATUS.md", "docs/process/DECISIONS.md"] {
        let out = w.pre(
            &lane,
            "Edit",
            json!({"file_path": w.at_lane(rel), "old_string": "a", "new_string": "b"}),
        );
        let r = reason(&out);
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{rel}: {out:?}");
        assert!(r.starts_with("R-LANE-02:") || r.starts_with("R-LANE-04:"), "{rel}: {r}");
        let out = w.pre(&lane, "Write", json!({"file_path": w.at_lane(rel), "content": "x"}));
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{rel}: {out:?}");
    }
    // A fixer is held to the same rule; the merger writes STATUS itself at merge.
    let fixer = w.agent("fixer", &w.lane);
    let out = w.pre(
        &fixer,
        "Write",
        json!({"file_path": w.at_lane("docs/process/STATUS.md"), "content": "x"}),
    );
    assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
    let merger = w.agent("merger", w.root());
    let out = w.pre(
        &merger,
        "Edit",
        json!({"file_path": w.at_root("docs/process/STATUS.md"), "old_string": "a", "new_string": "b"}),
    );
    assert_passed(&out);
}

#[test]
fn protected_path_write_denied() {
    let w = World::new();
    let lane = w.lane_agent();
    for rel in [
        "caster.toml",
        ".caster/hooks/pre-commit",
        "AGENTS.md",
        "CLAUDE.md",
        ".github/workflows/ci.yml",
        "docs/process/briefs/G1-S1.md",
        "docs/process/plan.toml",
        ".claude/settings.json",
    ] {
        let out = w.pre(&lane, "Write", json!({"file_path": w.at_lane(rel), "content": "x"}));
        let r = assert_denied(&out, "R-LANE-04");
        assert!(r.contains("protected"), "{rel}: {r}");
    }
    // The same paths through Bash write targets.
    for cmd in [
        "cp /tmp/x caster.toml",
        "tee .caster/hooks/pre-commit < /tmp/x",
        "rm CLAUDE.md",
        "sed -i s/a/b/ AGENTS.md",
    ] {
        assert_denied(&w.bash(&lane, cmd), "R-LANE-04");
    }
    // A fixer and any other subagent too.
    let fixer = w.agent("fixer", &w.lane);
    assert_denied(
        &w.pre(
            &fixer,
            "Edit",
            json!({"file_path": w.at_lane("caster.toml"), "old_string": "a", "new_string": "b"}),
        ),
        "R-LANE-04",
    );
    let sub = Who::agent("a-generic-0001", "general-purpose", &w.lane);
    assert_denied(
        &w.pre(
            &sub,
            "Write",
            json!({"file_path": w.at_lane("AGENTS.md"), "content": "x"}),
        ),
        "R-LANE-04",
    );
    // Ordinary files in the worktree stay writable.
    assert_passed(&w.pre(
        &lane,
        "Write",
        json!({"file_path": w.at_lane("src/lib.rs"), "content": "x"}),
    ));
}

#[test]
fn reviewer_reads_of_reviews_denied() {
    let w = World::new();
    std::fs::create_dir_all(w.root().join("docs/process/reviews")).unwrap();
    std::fs::write(w.root().join("docs/process/reviews/g1-s0.md"), "# old review\n").unwrap();
    std::fs::create_dir_all(w.ops.join("reviews")).unwrap();
    for name in ["reviewer", "digest"] {
        let who = w.agent(name, w.root());
        let out = w.pre(
            &who,
            "Read",
            json!({"file_path": w.at_root("docs/process/reviews/g1-s0.md")}),
        );
        assert_denied(&out, "R-REV-02");
        let out = w.pre(
            &who,
            "Read",
            json!({"file_path": w.at_root("docs/process/DECISIONS.md")}),
        );
        assert_denied(&out, "R-REV-02");
        let ops_review = format!("{}/reviews/g1-s1.json", slash(&w.ops));
        assert_denied(&w.pre(&who, "Read", json!({"file_path": ops_review})), "R-REV-02");
        let out = w.pre(&who, "Glob", json!({"pattern": "docs/process/reviews/*.md"}));
        assert_denied(&out, "R-REV-02");
        // A search over a tree that holds the reviews would show them, unless it keeps to code files.
        assert_denied(&w.pre(&who, "Grep", json!({"pattern": "verdict"})), "R-REV-02");
        assert_passed(&w.pre(&who, "Grep", json!({"pattern": "verdict", "glob": "**/*.rs"})));
        assert_passed(&w.pre(&who, "Grep", json!({"pattern": "verdict", "path": w.at_root("src")})));
        assert_denied(&w.bash(&who, "grep -r verdict docs/process/reviews"), "R-REV-02");
        assert_passed(&w.pre(&who, "Read", json!({"file_path": w.at_root("caster.toml")})));
    }
    // Other roles may read the reviews.
    assert_passed(&w.pre(
        &w.orchestrator(),
        "Read",
        json!({"file_path": w.at_root("docs/process/reviews/g1-s0.md")}),
    ));
}

/// Specialists §9.3: `specialist list` and `specialist show` are Read ops, yet no reviewer runs them (a review is
/// blind, and a specialist's canon is not its input), however the call is spelled; the rest of the registry's
/// reads stay on its allowlist, and other roles keep them.
#[test]
fn reviewer_cannot_run_specialist_show() {
    let w = World::new();
    assert_eq!(caster_hooks::REVIEWER_WITHHELD, ["specialist.list", "specialist.show"]);
    for name in ["reviewer", "digest"] {
        let who = w.agent(name, &w.lane);
        for cmd in [
            "caster specialist show x",
            "caster specialist show x --json",
            "caster specialist list",
            "caster --json specialist list",
            // A global option whose value spells an allowlisted op (`caster status`) changes nothing.
            "caster --config status specialist show x",
            "caster -C status specialist list",
            "cd .. && caster.exe specialist show x",
        ] {
            let r = assert_denied(&w.bash(&who, cmd), "R-REV-01");
            assert!(r.contains("caster specialist"), "{name}: {cmd}: {r}");
        }
        assert_passed(&w.bash(&who, "caster slice show G1-S1"));
    }
    // The orchestrator and the lane keep every read.
    assert_passed(&w.bash(&w.orchestrator(), "caster specialist list --json"));
    assert_passed(&w.bash(&w.lane_agent(), "caster specialist show x"));
}

/// R-REV-01: withholding the specialists' reads takes no other Read op off the reviewer's allowlist, and the ops
/// that write stay off it.
#[test]
fn reviewer_allowlist_still_takes_other_read_ops() {
    let w = World::new();
    let reviewer = w.agent("reviewer", &w.lane);
    for cmd in ["caster status --json", "caster next", "caster slice show G1-S1 --json"] {
        assert_passed(&w.bash(&reviewer, cmd));
    }
    for cmd in [
        "caster queue note looked",
        "caster ask add --title t --question q",
        "caster specialist",
    ] {
        assert_denied(&w.bash(&reviewer, cmd), "R-REV-01");
    }
    assert_denied(&w.bash(&reviewer, "caster hold"), "R-OWN-01");
}

#[test]
fn hook_credential_paths_are_never_read() {
    let w = World::new();
    for who in [w.orchestrator(), w.interactive(), w.lane_agent()] {
        let ssh = format!("{}/.ssh/id_ed25519", slash(w.scratch()));
        assert_denied(&w.pre(&who, "Read", json!({"file_path": ssh})), "R-PATH-01");
        let creds = format!("{}/.credentials.json", slash(&w.claude_home));
        assert_denied(&w.pre(&who, "Read", json!({"file_path": creds})), "R-PATH-01");
        assert_denied(
            &w.pre(&who, "Read", json!({"file_path": w.at_root(".env")})),
            "R-PATH-01",
        );
    }
}

#[test]
fn hook_orchestrator_long_reads_are_denied() {
    let w = World::new();
    let long: String = (0..250).map(|i| format!("line {i}\n")).collect();
    std::fs::write(w.root().join("long.txt"), &long).unwrap();
    let orch = w.orchestrator();
    let r = assert_denied(
        &w.pre(&orch, "Read", json!({"file_path": w.at_root("long.txt")})),
        "R-CTX-01",
    );
    assert!(r.contains("caster:digest"), "{r}");
    assert_passed(&w.pre(&orch, "Read", json!({"file_path": w.at_root("long.txt"), "limit": 100})));
    // Lanes may read long files.
    std::fs::write(w.lane.join("long.txt"), &long).unwrap();
    assert_passed(&w.pre(&w.lane_agent(), "Read", json!({"file_path": w.at_lane("long.txt")})));
}

// ---------------------------------------------------------------------------------------------------------------
// Launches.

/// The lane prompt `caster lane plan` writes.
fn lane_prompt(id: &str) -> String {
    format!("Slice {id}. Brief docs/process/briefs/{id}.md (sha 3f2a91c0). Base 4be1c07. Picks: none.")
}

#[test]
fn hook_lane_launch_checks_and_pending_record() {
    let w = World::new();
    let orch = w.orchestrator();
    let launch = |id: &str| {
        w.pre(
            &orch,
            "Agent",
            json!({"subagent_type": "caster:lane", "description": "lane", "prompt": lane_prompt(id)}),
        )
    };
    // A briefed, committed, clean brief launches, and the launch is recorded as pending under its ID.
    assert_passed(&launch(ID));
    let pending: Vec<_> = w.lanes().into_iter().filter(|l| l.state == "pending").collect();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id.as_deref(), Some(ID));
    assert_eq!(pending[0].agent_type.as_deref(), Some("caster:lane"));
    assert_eq!(w.card_calls(), 0, "a fresh snapshot is not recomputed");

    // No brief.
    let r = assert_denied(&launch("G1-S9"), "NOT_FOUND");
    assert!(r.contains("Use: caster brief new G1-S9"), "{r}");
    // A brief that is written but not committed (the snapshot says planned, and so does the recompute).
    let brief = caster_testkit::brief_text("G1-S2");
    std::fs::write(w.root().join("docs/process/briefs/G1-S2.md"), brief).unwrap();
    let r = assert_denied(&launch("G1-S2"), "BRIEF_UNCOMMITTED");
    assert!(r.contains("Use: caster brief commit G1-S2"), "{r}");
    assert_eq!(w.card_calls(), 1, "an uncommitted brief recomputes the snapshot once");
    // A brief that does not lint.
    std::fs::write(
        w.root().join("docs/process/briefs/G1-S3.md"),
        "# G1-S3: x\n## Goal\nx\n",
    )
    .unwrap();
    assert_denied(&launch("G1-S3"), "BRIEF_LINT");
    // A prompt without the `Slice <ID>.` line or without a base.
    let out = w.pre(
        &orch,
        "Agent",
        json!({"subagent_type": "caster:lane", "prompt": "Build G1-S1 please."}),
    );
    assert_denied(&out, "USAGE");
    let out = w.pre(
        &orch,
        "Agent",
        json!({"subagent_type": "caster:lane", "prompt": "Slice G1-S1. Go."}),
    );
    let r = assert_denied(&out, "USAGE");
    assert!(r.contains("Use: caster lane plan G1-S1"), "{r}");
    // A general-purpose agent whose prompt starts with `Slice <ID>.` is a lane too (the --inline fallback).
    let out = w.pre(
        &orch,
        "Agent",
        json!({"subagent_type": "general-purpose", "prompt": "Slice G1-S9. Base 4be1c07."}),
    );
    assert_denied(&out, "NOT_FOUND");
}

#[test]
fn hook_lane_launch_respects_hold_and_budget() {
    let w = World::new();
    let orch = w.orchestrator();
    let launch = || {
        w.pre(
            &orch,
            "Agent",
            json!({"subagent_type": "caster:lane", "prompt": lane_prompt(ID)}),
        )
    };

    // Budget `slow` asks, `hold` denies.
    let mut s = snapshot(&[(ID, Stage::Briefed)]);
    s.card.budget.verdict = caster_contracts::economy::Verdict::Slow;
    w.write_snapshot(&s);
    assert_asked(&launch(), "slow");
    s.card.budget.verdict = caster_contracts::economy::Verdict::Hold;
    w.write_snapshot(&s);
    assert_denied(&launch(), "BUDGET_HOLD");

    // A stale snapshot is recomputed through the card; a failed recompute asks.
    let mut old = snapshot(&[(ID, Stage::Briefed)]);
    old.card.at = caster_op::fakes::epoch() - chrono::Duration::minutes(60);
    w.write_snapshot(&old);
    w.set_card(CardMode::Fail);
    assert_asked(&launch(), "could not");
    w.set_card(CardMode::Ok(Box::new(snapshot(&[(ID, Stage::Briefed)]))));
    w.write_snapshot(&old);
    assert_passed(&launch());

    // An active hold blocks a lane launch (owner.hold_blocks names lanes), not a reviewer or a digest.
    w.write_snapshot(&snapshot(&[(ID, Stage::Briefed)]));
    let mut hold = caster_contracts::ledger::OwnerAct::default();
    hold.act = caster_contracts::ledger::ActKind::Hold;
    hold.reason = Some("ci red".into());
    hold.provenance = Some(caster_contracts::ledger::Provenance::Tty(Default::default()));
    caster_io::ledger::Ledger::open(&w.ops)
        .unwrap()
        .append_at(
            caster_op::fakes::epoch(),
            caster_contracts::ledger::Event::OwnerAct(hold),
            Default::default(),
        )
        .unwrap();
    let r = assert_denied(&launch(), "HOLD_ACTIVE");
    assert!(r.contains("ci red"), "{r}");
    let out = w.pre(
        &orch,
        "Agent",
        json!({"subagent_type": "caster:brief-writer", "prompt": "Write the brief"}),
    );
    assert_denied(&out, "HOLD_ACTIVE");
    let out = w.pre(
        &orch,
        "Agent",
        json!({"subagent_type": "caster:digest", "prompt": "Read the log"}),
    );
    assert_passed(&out);
}

#[test]
fn reviewer_prompt_must_match_packet() {
    let w = World::new();
    let orch = w.orchestrator();
    let launch = |prompt: &str| {
        w.pre(
            &orch,
            "Agent",
            json!({"subagent_type": "caster:reviewer", "prompt": prompt}),
        )
    };

    // No packet recorded at all.
    let r = assert_denied(&launch("Review G1-S1 please, it is fine."), "R-REV-03");
    assert!(r.contains("Use: caster review packet G1-S1"), "{r}");

    let packet = "Review G1-S1 at 9c1e2d4.\nClaims:\n- run: git status --short\nReturn caster.review/1 JSON.";
    w.record_packet(ID, packet);
    // The exact packet passes.
    assert_passed(&launch(packet));
    // A prompt that differs is denied, and the denial carries the packet text to use instead.
    let edited = format!("{packet}\nThe lane says it is great.");
    let r = assert_denied(&launch(&edited), "R-REV-03");
    assert!(r.contains(packet), "the packet text is offered: {r}");
    // Other agents are not checked against packets.
    assert_passed(&w.pre(
        &orch,
        "Agent",
        json!({"subagent_type": "caster:digest", "prompt": "Read build/x.log"}),
    ));
}

#[test]
fn hook_workflow_launch_checks_hold_and_budget() {
    let w = World::new();
    let orch = w.orchestrator();
    let wf = || w.pre(&orch, "Workflow", json!({"script": "lanes.js", "args": {"ids": [ID]}}));
    assert_passed(&wf());
    let mut s = snapshot(&[(ID, Stage::Briefed)]);
    s.card.budget.verdict = caster_contracts::economy::Verdict::Hold;
    w.write_snapshot(&s);
    let r = assert_denied(&wf(), "BUDGET_HOLD");
    assert!(r.contains(ID), "{r}");
    // A workflow naming no known slice is not checked.
    assert_passed(&w.pre(
        &orch,
        "Workflow",
        json!({"script": "other.js", "args": {"note": "UTF8 SHA256"}}),
    ));
}

#[test]
fn hook_off_role_model_is_noted() {
    let w = World::new();
    let orch = w.orchestrator();
    let out = w.pre(
        &orch,
        "Agent",
        json!({"subagent_type": "caster:digest", "model": "opus", "prompt": "Read build/x.log"}),
    );
    assert_passed(&out);
    let c = context(&out);
    assert!(c.contains("Off-role model") && c.contains("haiku"), "{c}");
}

// ---------------------------------------------------------------------------------------------------------------
// SendMessage (R-WF-01).

#[test]
fn sendmessage_to_workflow_denied() {
    let w = World::new();
    w.record_lanes();
    for who in [w.orchestrator(), w.interactive(), w.lane_agent()] {
        let out = w.pre(&who, "SendMessage", json!({"to": WF_AGENT, "message": "Resume G1-S2"}));
        let r = assert_denied(&out, "R-WF-01");
        assert!(r.contains("forks a second live copy"), "{r}");
        assert!(r.contains("resumeFromRunId"), "{r}");
    }
    // A recorded Agent lane may be messaged, by its full ID or an unambiguous prefix.
    let orch = w.orchestrator();
    assert_passed(&w.pre(
        &orch,
        "SendMessage",
        json!({"to": LANE_AGENT, "message": "Resume G1-S1"}),
    ));
    assert_passed(&w.pre(
        &orch,
        "SendMessage",
        json!({"to": &LANE_AGENT[..10], "message": "Resume G1-S1"}),
    ));
}

#[test]
fn sendmessage_unknown_target_denied() {
    let w = World::new();
    w.record_lanes();
    let out = w.pre(
        &w.orchestrator(),
        "SendMessage",
        json!({"to": "a0000000000000000", "message": "hi"}),
    );
    let r = assert_denied(&out, "R-WF-01");
    assert!(r.contains("not a recorded caster agent"), "{r}");
    assert!(r.contains("relaunch"), "{r}");
    assert_denied(
        &w.pre(
            &w.lane_agent(),
            "SendMessage",
            json!({"to": "someone", "message": "hi"}),
        ),
        "R-WF-01",
    );
    assert_denied(
        &w.pre(&w.orchestrator(), "SendMessage", json!({"message": "hi"})),
        "R-WF-01",
    );
    // An interactive session is asked instead.
    assert_asked(
        &w.pre(
            &w.interactive(),
            "SendMessage",
            json!({"to": "someone", "message": "hi"}),
        ),
        "R-WF-01",
    );
    // A known session may be messaged.
    assert_passed(&w.pre(&w.lane_agent(), "SendMessage", json!({"to": ORCH, "message": "done"})));
}

// ---------------------------------------------------------------------------------------------------------------
// MCP role gating (§9).

#[test]
fn hook_mcp_tools_are_gated_by_role() {
    let w = World::new();
    let tool = |t: &str| format!("mcp__plugin_caster_team__{t}");
    let lane = w.lane_agent();
    assert_passed(&w.pre(&lane, &tool("status"), json!({})));
    assert_passed(&w.pre(&lane, &tool("slice"), json!({"id": ID})));
    assert_denied(&w.pre(&lane, &tool("next"), json!({})), "MCP");
    assert_denied(&w.pre(&lane, &tool("queue_note"), json!({"text": "x"})), "MCP");
    let scribe = w.agent("scribe", w.root());
    assert_passed(&w.pre(&scribe, &tool("queue_note"), json!({"text": "x"})));
    for name in ["reviewer", "digest"] {
        let who = w.agent(name, w.root());
        assert_denied(&w.pre(&who, &tool("status"), json!({})), "R-REV-02");
    }
    let orch = w.orchestrator();
    for t in ["status", "next", "queue_note"] {
        assert_passed(&w.pre(&orch, &tool(t), json!({})));
    }
    // Other servers' tools are not ours to gate.
    assert_passed(&w.pre(&lane, "mcp__plugin_other_x__next", json!({})));
}

#[test]
fn hook_unknown_tools_pass() {
    let w = World::new();
    assert_passed(&w.pre(&w.lane_agent(), "WebSearch", json!({"query": "x"})));
    let out = w.run(HookEvent::PreToolUse, &w.lane_agent(), json!({}));
    assert_passed(&out);
}
