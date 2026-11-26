//! The staged-content checks (`scripts/git-hooks/staged-content`), run as a temporary repository's pre-commit by a
//! real `git commit`; this repository's own pre-commit (`scripts/git-hooks/pre-commit`) runs them after the gate.
//! The script runs this package's xtask binary through `CASTER_XTASK`.

mod support;

use std::path::Path;
use std::process::{Command, Output};
use support::Repo;

fn hook_source() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/git-hooks/staged-content");
    std::fs::read_to_string(path).expect("the staged-content checks exist")
}

/// A repository whose `core.hooksPath` is `scripts/git-hooks`, with a copy of the checks as its pre-commit.
fn hooked_repo() -> Repo {
    let repo = Repo::new();
    repo.write("scripts/git-hooks/pre-commit", hook_source());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let p = repo.path().join("scripts/git-hooks/pre-commit");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    repo.git_ok(&["config", "core.hooksPath", "scripts/git-hooks"]);
    repo
}

fn commit(repo: &Repo, extra_env: &[(&str, &Path)]) -> Output {
    let mut cmd = Command::new("git");
    repo.hermetic(&mut cmd);
    cmd.env("CASTER_XTASK", env!("CARGO_BIN_EXE_xtask"));
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.args(["commit", "-q", "-m", "change"])
        .output()
        .expect("git commit runs")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A fake private key, built at run time so that this file holds no key header itself.
fn fake_private_key() -> String {
    let dashes = "-".repeat(5);
    let kind = ["RSA", "PRIVATE", "KEY"].join(" ");
    let body = format!("MIIB{}", "A".repeat(60));
    format!("{dashes}BEGIN {kind}{dashes}\n{body}\n{dashes}END {kind}{dashes}\n")
}

#[test]
fn staged_checks_is_lf_posix_sh() {
    let text = hook_source();
    assert!(text.starts_with("#!/bin/sh\n"));
    assert!(!text.contains('\r'), "the hook must have LF line endings");
}

#[test]
fn staged_checks_accepts_clean_change() {
    let repo = hooked_repo();
    repo.write("src/lib.rs", "pub fn answer() -> u32 {\n    42\n}\n");
    repo.write("scripts/run.sh", "#!/bin/sh\necho ok\n");
    repo.git_ok(&["add", "src", "scripts"]);
    let out = commit(&repo, &[]);
    assert!(out.status.success(), "a clean change commits: {}", stderr(&out));
    assert!(repo.git_ok(&["log", "--oneline"]).contains("change"));
}

#[test]
fn staged_checks_refuses_private_key_header() {
    let repo = hooked_repo();
    let key = fake_private_key();
    repo.write("config/deploy.pem", &key);
    repo.git_ok(&["add", "config"]);
    let out = commit(&repo, &[]);
    assert!(!out.status.success(), "a staged private key is refused");
    let err = stderr(&out);
    assert!(
        err.contains("secret pattern (private key) in config/deploy.pem"),
        "{err}"
    );
    assert!(!err.contains("MIIB"), "the value is never echoed: {err}");
    assert!(
        repo.git(&["rev-parse", "--verify", "-q", "HEAD"]).stdout.is_empty(),
        "nothing was committed"
    );
}

#[test]
fn staged_checks_refuses_crlf_shell_script() {
    let repo = hooked_repo();
    repo.write("scripts/run.sh", "#!/bin/sh\r\necho ok\r\n");
    repo.git_ok(&["add", "scripts"]);
    let out = commit(&repo, &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("CRLF line endings in scripts/run.sh"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn staged_checks_refuses_file_over_one_mib() {
    let repo = hooked_repo();
    repo.write("data/big.bin", vec![b'a'; 1024 * 1024 + 1]);
    repo.write("data/ok.bin", vec![b'a'; 1024 * 1024]);
    repo.git_ok(&["add", "data"]);
    let out = commit(&repo, &[]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("staged file over 1 MiB: data/big.bin"), "{err}");
    assert!(!err.contains("data/ok.bin"), "exactly 1 MiB passes: {err}");
}

#[test]
fn staged_checks_refuses_denied_term() {
    let repo = hooked_repo();
    let terms = repo.scratch_file("terms.txt", "zorblax\n");
    repo.write("notes.md", "Built for Zorblax.\n");
    repo.git_ok(&["add", "notes.md"]);
    let out = commit(&repo, &[("CASTER_GENERICITY_TERMS", &terms)]);
    assert!(!out.status.success(), "a denied term in a staged blob is refused");
    let all = format!("{}{}", String::from_utf8_lossy(&out.stdout), stderr(&out));
    assert!(all.contains("notes.md:1: denied term"), "{all}");
    assert!(
        !all.to_lowercase().contains("zorblax"),
        "the term is never printed: {all}"
    );
}

#[test]
fn staged_checks_ignores_unstaged_content() {
    let repo = hooked_repo();
    repo.write("a.txt", "clean\n");
    repo.git_ok(&["add", "a.txt"]);
    let key = fake_private_key();
    repo.write("a.txt", &key);
    repo.write("untracked.pem", &key);
    let out = commit(&repo, &[]);
    assert!(out.status.success(), "only staged content counts: {}", stderr(&out));
}
