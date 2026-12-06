//! PreToolUse (architecture §10.4, §11): every policy rule exercised through the hook, for the role it binds, with
//! the trusted config of the fixture; and the checks only the hook makes (launches, SendMessage, MCP gating).

mod common;

use caster_contracts::hook::{HookEvent, HookOutput, PermissionDecision};
use caster_contracts::ledger::{
    ActKind, CharterOpened, Event, OwnerAct, Provenance, Role, RoleVia, Source, TtyProvenance,
};
use caster_contracts::state::Stage;
use caster_hooks::files::StepToken;
use caster_io::ledger::Ledger;
use caster_io::opsfs;
use caster_op::fakes;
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

/// R-OWN-01 (specialists §6.1): a hire writes the protected `caster.toml` and a specialist's directory and commits
/// them, so no agent runs `caster specialist hire`, however the call is spelled; the owner's own session may, and
/// the reads under `specialist` stay the orchestrator's and the lane's.
#[test]
fn hire_is_an_owner_command() {
    assert!(caster_hooks::OWNER_COMMANDS.contains(&&["caster", "specialist", "hire"][..]));
    let w = World::new();
    let orch = w.orchestrator();
    let lane = w.lane_agent();
    let reviewer = w.agent("reviewer", &w.lane);
    for who in [&orch, &lane, &reviewer] {
        let r = assert_denied(
            &w.bash(who, "caster specialist hire alpha --from build/hire/alpha"),
            "R-OWN-01",
        );
        assert!(r.contains("caster specialist hire"), "{r}");
        assert_denied(&w.bash(who, "caster specialist --json hire alpha"), "R-OWN-01");
    }
    assert_denied(
        &w.bash(&lane, "cd .. && caster --plan specialist hire alpha"),
        "R-OWN-01",
    );
    assert_denied(&w.bash(&orch, "caster.exe specialist hire alpha --yes"), "R-OWN-01");
    assert_denied(&w.bash(&lane, "echo y | caster specialist hire alpha"), "R-OWN-01");
    assert_denied(&w.bash(&lane, "env caster specialist hire alpha"), "R-OWN-01");
    assert_denied(&w.bash(&orch, "sh -c 'caster specialist hire alpha'"), "R-OWN-01");
    assert_denied(&w.bash(&lane, "caster -C .. specialist hire alpha"), "R-OWN-01");
    assert_passed(&w.bash(&w.interactive(), "caster specialist hire alpha"));
    assert_passed(&w.bash(&orch, "caster specialist list"));
    assert_passed(&w.bash(&lane, "caster specialist show alpha --json"));
}

/// R-OWN-01 (specialists §6.5): accepting a slice's candidate goldens is the owner's act, bound to the commit the
/// merge refused, so no agent runs `caster baseline accept`, however the call is spelled; the owner's own session
/// may. The prefix does not catch `caster accept`, the acceptance check agents run, nor `caster baseline --help`.
#[test]
fn accept_is_an_owner_command() {
    assert!(caster_hooks::OWNER_COMMANDS.contains(&&["caster", "baseline", "accept"][..]));
    let w = World::new();
    let orch = w.orchestrator();
    let lane = w.lane_agent();
    let reviewer = w.agent("reviewer", &w.lane);
    for who in [&orch, &lane, &reviewer] {
        let r = assert_denied(&w.bash(who, "caster baseline accept G1-S1 1a2b3c4d"), "R-OWN-01");
        assert!(r.contains("caster baseline accept"), "{r}");
        assert_denied(&w.bash(who, "caster baseline --json accept G1-S1 1a2b3c4d"), "R-OWN-01");
    }
    assert_denied(
        &w.bash(&lane, "cd .. && caster --plan baseline accept G1-S1 1a2b3c4d"),
        "R-OWN-01",
    );
    assert_denied(&w.bash(&orch, "caster.exe baseline accept G1-S1 1a2b3c4d"), "R-OWN-01");
    assert_denied(&w.bash(&lane, "env caster baseline accept G1-S1 1a2b3c4d"), "R-OWN-01");
    assert_passed(&w.bash(&w.interactive(), "caster baseline accept G1-S1 1a2b3c4d"));
    assert_passed(&w.bash(&lane, "caster accept G1-S1"));
    assert_passed(&w.bash(&lane, "caster baseline --help"));
}

/// R-OWN-01 (specialists §8): letting the proof jobs that wait for the machine take it by day is the owner's act,
/// since only the owner knows the screen is free: no agent runs `caster machine`, however the call is spelled, while
/// the owner's own session may.
#[test]
fn machine_is_an_owner_command() {
    assert!(caster_hooks::OWNER_COMMANDS.contains(&&["caster", "machine"][..]));
    let w = World::new();
    let orch = w.orchestrator();
    let lane = w.lane_agent();
    let reviewer = w.agent("reviewer", &w.lane);
    for who in [&orch, &lane, &reviewer] {
        let r = assert_denied(&w.bash(who, "caster machine"), "R-OWN-01");
        assert!(r.contains("caster machine"), "{r}");
        assert_denied(&w.bash(who, "caster --json machine"), "R-OWN-01");
    }
    assert_denied(&w.bash(&lane, "cd .. && caster --plan machine"), "R-OWN-01");
    assert_denied(&w.bash(&orch, "caster.exe machine"), "R-OWN-01");
    assert_denied(&w.bash(&lane, "env caster machine"), "R-OWN-01");
    assert_denied(&w.bash(&orch, "sh -c 'caster machine'"), "R-OWN-01");
    assert_denied(&w.bash(&lane, "caster -C .. machine"), "R-OWN-01");
    assert_passed(&w.bash(&w.interactive(), "caster machine"));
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

/// The shapes the shell model cannot place, on a real file system with the trusted config: a link and `..`, a
/// hard link, an archive's members, a brace list, a specialist directory no config declares, a `cd` the shell may
/// read through `CDPATH`, a sourced script, and (on Windows) a name with a trailing dot or a stream. Each is
/// denied, by the rule that fires; the plain shapes beside them still pass.
#[test]
fn shell_shapes_the_model_cannot_place_denied() {
    let w = World::new();
    let lane = w.lane_agent();
    let build = w.lane.join("build");
    let outside = w.scratch().join("outside").join("deep");
    std::fs::create_dir_all(&build).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let link = build.join("l");
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&outside, &link).is_ok();
    // A symbolic link needs a privilege on Windows; a directory junction does not.
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(&outside, &link).is_ok()
        || std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(&link)
            .arg(&outside)
            .output()
            .is_ok_and(|o| o.status.success());
    assert!(
        linked,
        "the test needs a link (a symbolic link, or a junction on Windows)"
    );
    for (cmd, rule) in [
        // `build/l/..` is the link target's parent, outside the worktree.
        ("echo x > build/l/../escaped.txt", "R-PATH-02"),
        ("rm -rf build/l/..", "R-PATH-02"),
        ("cd ./build/l/.. && touch escaped.txt", "R-PATH-02"),
        ("ln caster.toml build/hard", "R-LANE-04"),
        ("ln -s ../caster.toml build/soft", "R-LANE-04"),
        ("rm -rf specialists/zzz", "R-LANE-04"),
        ("rm -rf {build/x,caster.toml}", "R-LANE-04"),
        ("tar -xf build/a.tar", "R-LANE-04"),
        ("unzip build/a.zip", "R-LANE-04"),
        ("tee build/.?/.?/x < /dev/null", "R-PATH-02"),
        ("cd build && echo x > y.txt", "DYNAMIC"),
        ("source build/env.sh; rm -rf build/x", "DYNAMIC"),
    ] {
        assert_denied(&w.bash(&lane, cmd), rule);
    }
    for cmd in [
        "cd ./build && echo x > y.txt",
        "echo x > build/new.txt",
        "mkdir -p build/{a,b}",
        "tar -xf build/a.tar -C build/out",
    ] {
        assert_passed(&w.bash(&lane, cmd));
    }
    #[cfg(windows)]
    {
        assert_denied(&w.bash(&lane, "echo x > 'caster.toml.'"), "R-LANE-04");
        let stream = format!("{}::$DATA", w.at_lane("AGENTS.md"));
        assert_denied(
            &w.pre(&lane, "Write", json!({"file_path": stream, "content": "x"})),
            "R-LANE-04",
        );
    }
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
    assert_eq!(
        caster_hooks::REVIEWER_WITHHELD,
        ["specialist.list", "specialist.show", "proof.show", "evidence.file"]
    );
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

/// Specialists §9.3, R-REV-01, R-REV-02: `proof show` is a Read op, yet no reviewer (nor a digest, planner or
/// decider, who read as reviewers) runs it, however the call is spelled: a review never reads a slice's receipts,
/// its own or another's. The orchestrator and the lane keep it.
#[test]
fn reviewer_cannot_run_proof_show() {
    let w = World::new();
    assert!(caster_hooks::REVIEWER_WITHHELD.contains(&"proof.show"));
    for name in ["reviewer", "digest", "planner", "decider"] {
        let who = w.agent(name, &w.lane);
        for cmd in [
            "caster proof show G1-S1",
            "caster proof show G1-S1 --json",
            "caster --json proof show G1-S1",
            "caster --config status proof show G1-S1",
            "caster -C status proof show G1-S1",
            "caster --format=json proof show G1-S1",
            "cd .. && caster.exe proof show G1-S1",
        ] {
            let r = assert_denied(&w.bash(&who, cmd), "R-REV-01");
            assert!(r.contains("caster proof show"), "{name}: {cmd}: {r}");
        }
        // The group's word alone is no Read op either.
        assert_denied(&w.bash(&who, "caster proof"), "R-REV-01");
        assert_passed(&w.bash(&who, "caster slice show G1-S1"));
    }
    assert_passed(&w.bash(&w.orchestrator(), "caster proof show G1-S1 --json"));
    assert_passed(&w.bash(&w.lane_agent(), "caster proof show G1-S1"));
}

/// Specialists §7.4, §9.3, R-REV-01, R-REV-02: `evidence file` reads under the ops dir, so no reviewer (nor a digest,
/// planner or decider) runs it, however the call is spelled: a review reads the engine's staged copy of its own
/// slice's evidence, never the ops dir or another slice's bundle. The orchestrator and the lane keep it.
#[test]
fn reviewer_cannot_run_evidence_file() {
    let w = World::new();
    assert!(caster_hooks::REVIEWER_WITHHELD.contains(&"evidence.file"));
    let sha = "0123abcd";
    for name in ["reviewer", "digest", "planner", "decider"] {
        let who = w.agent(name, &w.lane);
        for cmd in [
            format!("caster evidence file G1-S1 {sha} alpha.check shot.png"),
            format!("caster evidence file G1-S1 {sha} alpha.check shot.png --json"),
            format!("caster --json evidence file G1-S2 {sha} alpha.check out/a.txt"),
            format!("caster --config next evidence file G1-S1 {sha} alpha.check shot.png"),
            format!("caster -C status evidence file G1-S1 {sha} alpha.check shot.png"),
            format!("caster evidence file G1-S1 {sha} alpha.check shot.png > build/G1-S1/x.png"),
        ] {
            let r = assert_denied(&w.bash(&who, &cmd), "R-REV-01");
            assert!(r.contains("caster evidence file"), "{name}: {cmd}: {r}");
        }
        assert_denied(&w.bash(&who, "caster evidence"), "R-REV-01");
        assert_passed(&w.bash(&who, "caster status --json"));
    }
    assert_passed(&w.bash(
        &w.orchestrator(),
        &format!("caster evidence file G1-S1 {sha} alpha.check shot.png --json"),
    ));
    assert_passed(&w.bash(
        &w.lane_agent(),
        &format!("caster evidence file G1-S1 {sha} alpha.check shot.png"),
    ));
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

/// R-REV-01 (SEC.b): the hook's spec carries caster's global options, so a reviewer, a digest, a planner or a
/// decider runs a `caster` op only when it is the op the CLI runs: a value-taking option takes its value in every
/// spelling (`caster --config status queue note` is `queue note`), an option the CLI does not take or one lacking
/// its value before the op is denied, and a Read op whose path begins another op's stays off the allowlist.
#[test]
fn hook_allowlisted_roles_run_only_the_op_past_global_options() {
    let w = World::new();
    for name in ["reviewer", "digest", "planner", "decider"] {
        let who = w.agent(name, &w.lane);
        for cmd in [
            "caster --config status queue note looked",
            "caster --config=next ask add --title t --question q",
            "caster -C status queue note looked",
            "caster -Cnext queue note looked",
            "caster -C=status queue note looked",
            "caster --project status queue note looked",
            "caster --project=next queue note looked",
            "caster --format json --contract 1 queue note looked",
            "caster --format=json --contract=1 queue note looked",
            "caster queue --config status note looked",
            "caster --bogus status",
            "caster --config",
            "caster --config --json status",
            // `queue` is a Read op, but `queue note` begins with its word.
            "caster queue",
            "caster queue note looked",
        ] {
            assert_denied(&w.bash(&who, cmd), "R-REV-01");
        }
        for cmd in [
            "caster --config status status",
            "caster --config=next next",
            "caster -C . slice show G1-S1 --json",
            "caster -C.. status",
            "caster --project=. --format json --contract 1 next",
            "caster slice --config status show G1-S1",
        ] {
            assert_passed(&w.bash(&who, cmd));
        }
        assert_denied(&w.bash(&who, "caster --config status hold"), "R-OWN-01");
        // SEC.d: `$DIR` may be `a hold`, an owner command, which R-OWN-01 now refuses first.
        assert_denied(&w.bash(&who, "caster --config $DIR status"), "R-OWN-01");
    }
    // Roles with no allowlist read no op from the options.
    assert_passed(&w.bash(&w.orchestrator(), "caster --config status queue note looked"));
}

/// R-REV-01 (SEC.d), with the spec as the hook builds it and a real lane worktree: a reviewer, a digest, a planner
/// or a decider runs an allowlisted command only by its bare name, looked up on PATH, from outside its scratch dir:
/// not a script it wrote into `build/<ID>/` and runs by its path (`build/G1-S1/caster.cmd status`), a file named like
/// the command, a wrapper by its path, cmd's or `Start-Process`'s lookup in the current directory, a package runner,
/// git or caster pointed at the scratch dir, or any program run from it. A glob or a variable where an owner
/// command's words may come is R-OWN-01's, for every agent.
#[test]
fn hook_allowlisted_roles_run_commands_by_name_only() {
    let w = World::new();
    let scratch = w.lane.join("build").join(ID);
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::write(scratch.join("caster.cmd"), "@echo off\r\n").unwrap();
    let powershell = |who: &Who, cmd: &str| w.pre(who, "PowerShell", json!({"command": cmd}));
    for name in ["reviewer", "digest", "planner", "decider"] {
        let who = w.agent(name, &w.lane);
        for cmd in [
            format!("build/{ID}/caster.cmd status"),
            format!("build/{ID}/cat.cmd x"),
            format!("./build/{ID}/git log"),
            format!("{}/caster.cmd status", slash(&scratch)),
            "cat.sh x".to_string(),
            format!("build/{ID}/sh.cmd -c 'cat x'"),
            "npx cat x".to_string(),
            format!("git -C build/{ID} status"),
            format!("caster -C build/{ID} status"),
            format!("cd ./build/{ID} && git status"),
            "cmd //c caster status".to_string(),
        ] {
            assert_denied(&w.bash(&who, &cmd), "R-REV-01");
        }
        for cmd in [
            format!("& build/{ID}/caster.cmd status"),
            format!(r".\build\{ID}\cat.ps1 x"),
            "cmd /c git log".to_string(),
            "Start-Process git -ArgumentList log -Wait -NoNewWindow".to_string(),
        ] {
            assert_denied(&powershell(&who, &cmd), "R-REV-01");
        }
        for cmd in [
            "git log --oneline -1",
            "git.exe status",
            "caster status",
            "cat build/G1-S1/notes.txt",
            "sh -c 'grep -rn TODO .'",
        ] {
            assert_passed(&w.bash(&who, cmd));
        }
        assert_passed(&powershell(&who, "cmd /c echo done"));
        let inside = w.agent(name, &scratch);
        for cmd in ["git status", "caster status", "cat notes.txt"] {
            assert_denied(&w.bash(&inside, cmd), "R-REV-01");
        }
        assert_denied(&powershell(&inside, "git log"), "R-REV-01");
        assert_passed(&w.bash(&inside, "pwd && echo x > notes.txt"));
    }
    for who in [w.orchestrator(), w.lane_agent(), w.agent("reviewer", &w.lane)] {
        assert_denied(&w.bash(&who, "caster g?"), "R-OWN-01");
        assert_denied(&w.bash(&who, "caster ask $X 3 yes"), "R-OWN-01");
        assert_denied(&powershell(&who, "caster $x"), "R-OWN-01");
        assert_denied(&powershell(&who, "cmd /c caster %X%"), "R-OWN-01");
    }
    // Every other role keeps its own rules: the lane runs a path or a scratch script as before.
    assert_passed(&w.bash(&w.lane_agent(), &format!("build/{ID}/caster.cmd status")));
}

/// R-OWN-01 and R-REV-01 (SEC.c2), with the spec as the hook builds it (caster-op's marker variables): no agent
/// removes or sets a marker variable, or runs caster or an owner verb where the marker is dropped, in a console of its
/// own or behind `xargs`, `busybox` or `wsl`, or defines an alias or function that runs caster or is named like it. A
/// lane runs nothing without its marker and defines no alias; the allowlisted roles run no `xargs`, `busybox`, `wsl`
/// or alias, and no git option that runs a program.
#[test]
fn hook_marker_wrappers_and_aliases_are_denied() {
    let w = World::new();
    let powershell = |who: &Who, cmd: &str| w.pre(who, "PowerShell", json!({"command": cmd}));
    let lane = w.lane_agent();
    let roles: Vec<Who> = ["reviewer", "digest", "planner", "decider"]
        .iter()
        .map(|n| w.agent(n, &w.lane))
        .chain([w.orchestrator(), w.lane_agent(), w.agent("fixer", &w.lane)])
        .collect();
    for who in &roles {
        for cmd in [
            "env -u CASTER_ENGINE_STEP -u CASTER_STEP_TOKEN caster status",
            "env -iu CASTER_ROLE caster status",
            "unset CASTER_ROLE; caster status",
            "CASTER_ROLE=orchestrator caster status",
            "wsl caster status",
            "busybox env -i caster status",
            "ls | xargs -I{} env -i {} go",
            "start caster status",
            "wt -w 0 nt caster go",
            "env -i build/G1-S1/c hold",
            "alias c=caster",
            "caster() { git status; }",
        ] {
            assert_denied(&w.bash(who, cmd), "R-OWN-01");
        }
        for cmd in [
            "Remove-Item env:CASTER_ENGINE_STEP; caster status",
            "$env:CLAUDECODE = $null",
            "Start-Process caster -ArgumentList status -UseNewEnvironment -Wait -NoNewWindow",
            "Set-Alias -Name c -Value caster.exe",
            r#"cmd /c "set CASTER_ROLE=& caster status""#,
        ] {
            assert_denied(&powershell(who, cmd), "R-OWN-01");
        }
        assert_passed(&w.bash(who, "env -u RUST_LOG caster status"));
    }
    // A lane: nothing without its marker, whatever it runs, and no alias.
    for cmd in ["env -i cargo test", "wsl make", "exec -c make", "sudo make"] {
        assert_denied(&w.bash(&lane, cmd), "R-OWN-01");
    }
    assert_denied(&w.bash(&lane, "alias ll='ls -l'"), "DYNAMIC");
    assert_denied(&powershell(&lane, "Set-Alias e Start-Process"), "DYNAMIC");
    assert_passed(&w.bash(&lane, "ls src | xargs cat && busybox ls src"));
    // The allowlisted roles: no `xargs`, `busybox`, `wsl` or alias, and no git option that runs a program.
    for name in ["reviewer", "digest", "planner", "decider"] {
        let who = w.agent(name, &w.lane);
        for cmd in [
            "ls src | xargs cat",
            "busybox cat src/lib.rs",
            "wsl cat src/lib.rs",
            "alias ll='ls -l'",
            "git -c core.pager='sh -c x' log",
            "git grep -nO foo",
            "git grep --op=x foo",
            "git difftool -x x",
            "git filter-branch --tree-filter x HEAD",
            "git ls-remote --upload-pack=x origin",
            "GIT_EXTERNAL_DIFF=x git diff",
        ] {
            assert_denied(&w.bash(&who, cmd), "R-REV-01");
        }
        assert_denied(&powershell(&who, "$alias:cat = 'x.cmd'; cat src/lib.rs"), "R-REV-01");
        assert_passed(&w.bash(&who, "git grep -n TODO && git log --oneline -1"));
    }
    // The orchestrator keeps what names no caster.
    let orch = w.orchestrator();
    assert_passed(&w.bash(&orch, "env -i cargo test && alias ll='ls -l'"));
    // The owner's own session is a person's.
    assert_passed(&w.bash(&w.interactive(), "env -i caster status && alias c=caster"));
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

// ---------------------------------------------------------------------------------------------------------------
// The charter exemption (specialists §9.3, §7.7 lock 1, R-SPEC-02): only the lane and the fixer an engine step token
// registered for a charter `S` slice with its `charter.opened` record write their own specialist's canon (but the
// owner's notes) and proof, and the Head's the instruments; everything else about R-LANE-04 holds.

/// A project with the Head and two specialists, `alpha` and `beta`, each chartering a track, and the instrument globs
/// `instruments` (a TOML array's items).
fn charter_config(instruments: &str) -> String {
    format!(
        "schema = 2\n\n[project]\nid = \"fixture\"\n\n[gate]\nverify = \"{VERIFY}\"\n\n\
         [proof]\ninstrument_paths = [{instruments}]\n\n\
         [specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\nowns = [\"src/core/**\"]\n\n\
         [specialists.alpha]\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"docs/guide/**\"]\n\n\
         [specialists.beta]\nslices = [\"ART*\"]\ncharter = \"ART0\"\nowns = [\"assets/**\"]\n"
    )
}

/// The world of [`charter_config`] with one instrument glob, `bench/judges/**`.
fn charter_world() -> World {
    charter_world_with("\"bench/judges/**\"")
}

fn charter_world_with(instruments: &str) -> World {
    let w = World::with_config(&charter_config(instruments));
    let ctx = w.ctx();
    assert!(ctx.project_error.is_none(), "{:?}", ctx.project_error);
    w
}

/// What the owner act `charter open <specialist>` writes for `id`: the act, with a provenance, then the slice's
/// `charter.opened` record naming the act's time.
fn record_charter(w: &World, id: &str, specialist: &str) {
    charter_act(w, ActKind::Charter, specialist, true);
    forge_record(w, id, specialist);
}

/// An owner act of kind `kind` for `specialist` at the fixture's time, with a TTY provenance when `provenance`; a
/// `hire` act names its commit, as every hire records one.
fn charter_act(w: &World, kind: ActKind, specialist: &str, provenance: bool) {
    let mut a = OwnerAct::default();
    a.act = kind;
    a.specialist = Some(specialist.into());
    if kind == ActKind::Hire {
        a.sha = Some("0123456789abcdef0123456789abcdef01234567".into());
    }
    a.provenance = provenance.then(|| Provenance::Tty(TtyProvenance::default()));
    Ledger::open(&w.ops)
        .unwrap()
        .append_at(fakes::epoch(), Event::OwnerAct(a), Source::cli("owner", Role::Owner))
        .unwrap();
}

/// A `charter.opened` record of `id` for `specialist` naming an act at the fixture's time, with no act written.
fn forge_record(w: &World, id: &str, specialist: &str) {
    let mut c = CharterOpened::default();
    c.id = id.into();
    c.specialist = specialist.into();
    c.act = serde_json::to_value(fakes::epoch())
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    Ledger::open(&w.ops)
        .unwrap()
        .append_at(fakes::epoch(), Event::CharterOpened(c), Source::default())
        .unwrap();
}

/// Starts `session` as the `role` of an engine step of `slice` the way the engine does (a start's step token,
/// consumed at SessionStart), and returns the step's session as its tool calls come: in the lane worktree, with its
/// `CASTER_ENGINE_STEP`.
fn charter_step(w: &World, session: &str, role: Role, slice: &str) -> Who {
    let step = format!("20260101-0001-{}-{slice}", role.as_str());
    let nonce = format!("token-{session}");
    let token = StepToken::for_start(&step, role, slice, &slash(&w.lane), session, fakes::epoch());
    opsfs::write_json(&w.ops.join("engine/tokens").join(format!("{nonce}.json")), &token).unwrap();
    let who = Who::session(session, &w.lane).with_env("CASTER_ENGINE_STEP", &step);
    let start = who.clone().with_env("CASTER_STEP_TOKEN", &nonce);
    w.run(HookEvent::SessionStart, &start, json!({"source": "startup"}));
    let entry = w.sessions().get(session).cloned().expect("registered");
    assert_eq!((entry.role, entry.via), (role, Some(RoleVia::StepToken)), "{entry:?}");
    who
}

/// A Write tool call of `rel` in the lane worktree.
fn write_at(w: &World, who: &Who, rel: &str) -> HookOutput {
    w.pre(who, "Write", json!({"file_path": w.at_lane(rel), "content": "x"}))
}

#[test]
fn charter_step_lane_writes_own_canon_and_proof() {
    let w = charter_world();
    record_charter(&w, "DOC0-S1", "alpha");
    let lane = charter_step(&w, "headless-doc0-s1", Role::Lane, "DOC0-S1");
    assert_eq!(
        w.sessions().get("headless-doc0-s1").unwrap().charter.as_deref(),
        Some("alpha")
    );
    for rel in [
        "specialists/alpha/canon/charter.md",
        "specialists/alpha/canon/standards/color.md",
        "specialists/alpha/proof/exam.toml",
        "specialists/alpha/proof/golden/a.png",
    ] {
        assert_passed(&write_at(&w, &lane, rel));
    }
    assert_passed(&w.pre(
        &lane,
        "Edit",
        json!({"file_path": w.at_lane("specialists/alpha/canon/charter.md"), "old_string": "a", "new_string": "b"}),
    ));
    for cmd in [
        "echo x > specialists/alpha/proof/exam.toml",
        "rm specialists/alpha/proof/known-bad/a.png",
        "cp build/standards.md specialists/alpha/canon/standards.md",
        "rm -rf specialists/alpha/proof",
    ] {
        assert_passed(&w.bash(&lane, cmd));
    }
    // The owner's notes stay protected, and so does every other protected path.
    assert_denied(&write_at(&w, &lane, "specialists/alpha/canon/notes.md"), "R-LANE-04");
    assert_denied(&w.bash(&lane, "echo x > specialists/alpha/canon/notes.md"), "R-LANE-04");
    // Nor under a name Windows or a case-insensitive file system reads as the notes, whether they exist yet or not.
    let canon = w.lane.join("specialists").join("alpha").join("canon");
    for exists in [false, true] {
        if exists {
            std::fs::create_dir_all(&canon).unwrap();
            std::fs::write(canon.join("notes.md"), "owner notes").unwrap();
        }
        for name in [
            "Notes.MD",
            "NOTES.md",
            "notes.md.",
            "notes.md ",
            "notes.md::$DATA",
            "notes.md. .",
        ] {
            let rel = format!("specialists/alpha/canon/{name}");
            let out = write_at(&w, &lane, &rel);
            assert_eq!(
                decision(&out),
                Some(PermissionDecision::Deny),
                "{rel:?} {exists}: {out:?}"
            );
            let out = w.bash(&lane, &format!("echo x > '{rel}'"));
            assert_eq!(
                decision(&out),
                Some(PermissionDecision::Deny),
                "{rel:?} {exists}: {out:?}"
            );
        }
    }
    for rel in [
        "caster.toml",
        "docs/process/plan.toml",
        "AGENTS.md",
        ".caster/hooks/pre-commit",
    ] {
        assert_denied(&write_at(&w, &lane, rel), "R-LANE-04");
    }
    // Its worktree still confines it: the main checkout's copy of its canon is not its to write.
    let main = w.at_root("specialists/alpha/canon/charter.md");
    assert_denied(
        &w.pre(&lane, "Write", json!({"file_path": main, "content": "x"})),
        "R-PATH-02",
    );
}

#[test]
fn charter_step_fixer_writes_own_canon() {
    let w = charter_world();
    record_charter(&w, "DOC0-S1", "alpha");
    let fixer = charter_step(&w, "headless-fix-doc0-s1", Role::Fixer, "DOC0-S1");
    assert_passed(&write_at(&w, &fixer, "specialists/alpha/canon/charter.md"));
    assert_passed(&write_at(&w, &fixer, "specialists/alpha/proof/exam.toml"));
    assert_passed(&w.bash(&fixer, "sed -i s/a/b/ specialists/alpha/canon/standards.md"));
    assert_denied(&write_at(&w, &fixer, "specialists/alpha/canon/notes.md"), "R-LANE-04");
    assert_denied(&write_at(&w, &fixer, "specialists/beta/canon/charter.md"), "R-LANE-04");
    assert_denied(&write_at(&w, &fixer, "caster.toml"), "R-LANE-04");
}

#[test]
fn charter_step_lane_denied_other_specialist_dir() {
    let w = charter_world();
    record_charter(&w, "DOC0-S1", "alpha");
    let lane = charter_step(&w, "headless-doc0-s1", Role::Lane, "DOC0-S1");
    for rel in [
        "specialists/beta/canon/charter.md",
        "specialists/beta/proof/exam.toml",
        "specialists/head/canon/charter.md",
        "specialists/head/proof/exam.toml",
        // A directory no specialist declares, which the built-in globs protect.
        "specialists/gamma/canon/charter.md",
        // The instruments are the Head's alone.
        "bench/judges/judge.py",
        // A path that leaves its own tree.
        "specialists/alpha/proof/../../beta/proof/exam.toml",
    ] {
        assert_denied(&write_at(&w, &lane, rel), "R-LANE-04");
    }
    for cmd in [
        "cp build/exam.toml specialists/beta/proof/exam.toml",
        "mv specialists/alpha/proof/a.toml specialists/beta/proof/a.toml",
        "cp -r specialists/alpha/proof specialists/beta",
        "echo x > specialists/head/canon/charter.md",
    ] {
        assert_denied(&w.bash(&lane, cmd), "R-LANE-04");
    }
    // A link inside its own tree to another specialist's: the path resolves through it (where links can be made).
    let own = w.lane.join("specialists").join("alpha").join("proof");
    let other = w.lane.join("specialists").join("beta").join("proof");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&other, own.join("link")).is_ok();
    // A symbolic link needs a privilege on Windows; a directory junction does not.
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(&other, own.join("link")).is_ok()
        || std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(own.join("link"))
            .arg(&other)
            .output()
            .is_ok_and(|o| o.status.success());
    assert!(
        linked,
        "the test needs a link (a symbolic link, or a junction on Windows)"
    );
    assert_denied(
        &write_at(&w, &lane, "specialists/alpha/proof/link/exam.toml"),
        "R-LANE-04",
    );
    assert_denied(
        &w.bash(&lane, "echo x > specialists/alpha/proof/link/exam.toml"),
        "R-LANE-04",
    );
    // The link itself, inside its own tree, is its to make; only what it reaches is not.
    assert_passed(&write_at(&w, &lane, "specialists/alpha/proof/exam.toml"));
}

#[test]
fn charter_step_rm_rf_specialists_denied() {
    let w = charter_world();
    record_charter(&w, "DOC0-S1", "alpha");
    let lane = charter_step(&w, "headless-doc0-s1", Role::Lane, "DOC0-S1");
    for cmd in [
        "rm -rf specialists",
        "rm -rf specialists/*",
        "rm -rf specialists/*/proof",
        "rm -rf specialists/alpha",
        // Its canon holds the owner's notes.
        "rm -rf specialists/alpha/canon",
        "git rm -r specialists",
        "tee specialists/alpha/proof/{a,../../beta/proof/exam.toml} < /dev/null",
        "echo x > specialists/alpha/proof/../../beta/proof/exam.toml",
        "cd specialists && rm -rf beta",
        // Past the command's first segment, even its own tree: an earlier one may have moved the cwd unseen.
        "true; rm -rf specialists/alpha/proof",
        "sh -c 'rm -rf specialists/alpha/proof'",
    ] {
        let out = w.bash(&lane, cmd);
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{cmd}: {out:?}");
    }
}

/// The step's session ID and step token, but an input that says a subagent (or another agent) makes the call: no
/// exemption. The step's own main thread may carry its own `caster:<role>` agent type (an `--agent` session).
#[test]
fn agent_typed_subagent_in_charter_step_gets_no_exemption() {
    let w = charter_world();
    record_charter(&w, "DOC0-S1", "alpha");
    let lane = charter_step(&w, "headless-doc0-s1", Role::Lane, "DOC0-S1");
    let canon = "specialists/alpha/canon/charter.md";
    let as_agent = |agent_id: Option<&str>, agent_type: Option<&str>| {
        let mut who = lane.clone();
        who.agent_id = agent_id.map(str::to_string);
        who.agent_type = agent_type.map(str::to_string);
        who
    };
    for (agent_id, agent_type) in [
        (Some("a-sub-0001"), Some("caster:lane")),
        (Some("a-sub-0001"), Some("general-purpose")),
        (Some("a-sub-0001"), None),
        (None, Some("general-purpose")),
        (None, Some("caster:fixer")),
        (None, Some("caster:reviewer")),
    ] {
        let who = as_agent(agent_id, agent_type);
        for out in [
            write_at(&w, &who, canon),
            w.bash(&who, "echo x > specialists/alpha/proof/exam.toml"),
        ] {
            assert_eq!(
                decision(&out),
                Some(PermissionDecision::Deny),
                "{agent_id:?} {agent_type:?}: {out:?}"
            );
        }
    }
    assert_denied(
        &write_at(&w, &as_agent(Some("a-sub-0001"), Some("caster:lane")), canon),
        "R-LANE-04",
    );
    // The step's own thread, with or without its own agent type.
    assert_passed(&write_at(&w, &as_agent(None, Some("caster:lane")), canon));
    assert_passed(&write_at(&w, &lane, canon));
    // A lane subagent of the orchestrator's session never gets it.
    assert_denied(&write_at(&w, &w.lane_agent(), canon), "R-LANE-04");
}

#[test]
fn trial_step_lane_gets_no_exemption() {
    let w = charter_world();
    // Trials and controls never change the directory, whatever record names them.
    for (i, slice) in ["DOC0-T1", "DOC0-C1"].into_iter().enumerate() {
        record_charter(&w, slice, "alpha");
        let session = format!("headless-trial-{i}");
        let lane = charter_step(&w, &session, Role::Lane, slice);
        assert_eq!(w.sessions().get(&session).unwrap().charter, None);
        assert_denied(&write_at(&w, &lane, "specialists/alpha/canon/charter.md"), "R-LANE-04");
        assert_denied(&write_at(&w, &lane, "specialists/alpha/proof/exam.toml"), "R-LANE-04");
    }
}

#[test]
fn non_charter_step_lane_gets_no_exemption() {
    let w = charter_world();
    // An ordinary slice of the specialist, the bare charter track, and a slice of no specialist.
    for (i, slice) in ["DOC1-S1", "DOC0", "G1-S1"].into_iter().enumerate() {
        record_charter(&w, slice, "alpha");
        let lane = charter_step(&w, &format!("headless-plain-{i}"), Role::Lane, slice);
        assert_denied(&write_at(&w, &lane, "specialists/alpha/canon/charter.md"), "R-LANE-04");
        assert_denied(&write_at(&w, &lane, "specialists/alpha/proof/exam.toml"), "R-LANE-04");
    }
    // A charter step's session under another step than the one registered is confined, and writes nothing.
    record_charter(&w, "DOC0-S1", "alpha");
    charter_step(&w, "headless-doc0-s1", Role::Lane, "DOC0-S1");
    let stale = Who::session("headless-doc0-s1", &w.lane).with_env("CASTER_ENGINE_STEP", "20260101-0002-lane-DOC0-S1");
    let out = write_at(&w, &stale, "specialists/alpha/canon/charter.md");
    assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
    // Without CASTER_ENGINE_STEP the registered session is a lane by its registration, but no engine step's.
    let bare = Who::session("headless-doc0-s1", &w.lane);
    assert_denied(&write_at(&w, &bare, "specialists/alpha/canon/charter.md"), "R-LANE-04");
}

/// SP4.b's review: a charter-shaped ID alone is not enough; the slice needs its `charter.opened` record, for its own
/// specialist, when its step registers.
#[test]
fn charter_step_without_its_record_gets_no_exemption() {
    let w = charter_world();
    let canon = "specialists/alpha/canon/charter.md";
    // No record at all.
    let lane = charter_step(&w, "headless-doc0-s2", Role::Lane, "DOC0-S2");
    assert_denied(&write_at(&w, &lane, canon), "R-LANE-04");
    // A record naming another specialist, or another slice of the track.
    record_charter(&w, "DOC0-S3", "beta");
    record_charter(&w, "DOC0-S1", "alpha");
    for (i, slice) in ["DOC0-S3", "DOC0-S4"].into_iter().enumerate() {
        let other = charter_step(&w, &format!("headless-other-{i}"), Role::Lane, slice);
        assert_denied(&write_at(&w, &other, canon), "R-LANE-04");
    }
    // The record is looked up when the step registers: one written afterwards counts from the next registration.
    record_charter(&w, "DOC0-S2", "alpha");
    assert_denied(&write_at(&w, &lane, canon), "R-LANE-04");
    let again = charter_step(&w, "headless-doc0-s2-again", Role::Lane, "DOC0-S2");
    assert_passed(&write_at(&w, &again, canon));
}

/// SP5.c: the registration asks what the merge asks (`owner::charter_opened`), the slice's record and the owner act
/// it names. A forged record, a `charter.opened` line with no act of its own behind it, gives no exemption: alone,
/// with another specialist's act, with an act that has no provenance, or with an act of another kind at its time.
/// The specialist's own hire act at the record's time opens it, as `charter open`'s act does.
#[test]
fn forged_charter_record_without_act_gets_no_exemption() {
    let w = charter_world();
    let canon = "specialists/alpha/canon/charter.md";
    let no_exemption = |n: usize| {
        let session = format!("headless-forged-{n}");
        let lane = charter_step(&w, &session, Role::Lane, "DOC0-S1");
        assert_eq!(w.sessions().get(&session).unwrap().charter, None, "case {n}");
        assert_denied(&write_at(&w, &lane, canon), "R-LANE-04");
        assert_denied(
            &w.bash(&lane, "echo x > specialists/alpha/proof/exam.toml"),
            "R-LANE-04",
        );
    };
    forge_record(&w, "DOC0-S1", "alpha");
    no_exemption(0);
    charter_act(&w, ActKind::Charter, "beta", true);
    no_exemption(1);
    charter_act(&w, ActKind::Charter, "alpha", false);
    no_exemption(2);
    charter_act(&w, ActKind::AllowProtected, "alpha", true);
    no_exemption(3);
    let fixer = charter_step(&w, "headless-fix-forged", Role::Fixer, "DOC0-S1");
    assert_denied(&write_at(&w, &fixer, canon), "R-LANE-04");

    charter_act(&w, ActKind::Hire, "alpha", true);
    let lane = charter_step(&w, "headless-hired", Role::Lane, "DOC0-S1");
    assert_eq!(
        w.sessions().get("headless-hired").unwrap().charter.as_deref(),
        Some("alpha")
    );
    assert_passed(&write_at(&w, &lane, canon));
    assert_denied(&write_at(&w, &lane, "specialists/alpha/canon/notes.md"), "R-LANE-04");
}

#[test]
fn head_charter_step_exempts_instrument_paths_only_for_head() {
    let w = charter_world();
    record_charter(&w, "CORE0-S1", "head");
    record_charter(&w, "DOC0-S1", "alpha");
    let head = charter_step(&w, "headless-core0-s1", Role::Lane, "CORE0-S1");
    for rel in [
        "bench/judges/judge.py",
        "specialists/head/canon/charter.md",
        "specialists/head/proof/exam.toml",
    ] {
        assert_passed(&write_at(&w, &head, rel));
    }
    assert_passed(&w.bash(&head, "rm -rf bench/judges/old"));
    for rel in [
        "specialists/head/canon/notes.md",
        "specialists/alpha/canon/charter.md",
        "specialists/beta/proof/exam.toml",
        // The instruments' usual home is protected by default, but it is no instrument path of this project.
        "tools/proof/run.py",
        "caster.toml",
    ] {
        assert_denied(&write_at(&w, &head, rel), "R-LANE-04");
    }
    let alpha = charter_step(&w, "headless-doc0-s1", Role::Lane, "DOC0-S1");
    assert_denied(&write_at(&w, &alpha, "bench/judges/judge.py"), "R-LANE-04");
    assert_denied(&w.bash(&alpha, "rm -rf bench/judges"), "R-LANE-04");

    // Instrument globs broader than they should be: never a specialist's directory, nor caster's process paths.
    let w =
        charter_world_with("\"**\", \"specialists/**\", \"docs/**\", \".github/**\", \".caster/**\", \"caster.toml\"");
    record_charter(&w, "CORE0-S1", "head");
    let head = charter_step(&w, "headless-core0-s1", Role::Lane, "CORE0-S1");
    for rel in [
        "docs/judges/judge.py",
        ".github/CODEOWNERS",
        "specialists/head/proof/exam.toml",
    ] {
        assert_passed(&write_at(&w, &head, rel));
    }
    for rel in [
        "specialists/alpha/canon/charter.md",
        "specialists/beta/proof/exam.toml",
        "docs/process/plan.toml",
        "docs/process/briefs/G1-S1.md",
        "docs/process/STATUS.md",
        ".github/workflows/ci.yml",
        ".caster/hooks/pre-commit",
        "caster.toml",
    ] {
        assert_denied(&write_at(&w, &head, rel), "R-LANE-04");
    }
    for cmd in ["rm -rf docs", "rm -rf .github", "rm -rf docs/process"] {
        assert_denied(&w.bash(&head, cmd), "R-LANE-04");
    }
}

#[test]
fn degraded_mode_gives_no_exemption() {
    let w = charter_world();
    record_charter(&w, "DOC0-S1", "alpha");
    let lane = charter_step(&w, "headless-doc0-s1", Role::Lane, "DOC0-S1");
    assert_passed(&write_at(&w, &lane, "specialists/alpha/canon/charter.md"));
    // The trusted config stops loading: the universal rules, with the built-in protected paths, and no exemption.
    std::fs::write(w.root().join("caster.toml"), "schema = 2\n[project\nid = ").unwrap();
    for rel in [
        "specialists/alpha/canon/charter.md",
        "specialists/alpha/proof/exam.toml",
    ] {
        let out = write_at(&w, &lane, rel);
        assert_denied(&out, "R-LANE-04");
        let msg = out.system_message.clone().unwrap_or_default();
        assert!(msg.contains("universal rules only"), "{msg}");
    }
}
