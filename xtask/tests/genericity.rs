//! `xtask genericity` end to end, on temporary repositories with a test-only term.

mod support;

use assert_cmd::Command;
use support::{Repo, hash_list, hash_prefix};

const TERM: &str = "zorblax";

fn xtask(repo: &Repo) -> Command {
    let mut std_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"));
    repo.hermetic(&mut std_cmd);
    let mut cmd = Command::from_std(std_cmd);
    cmd.arg("genericity").arg("--root").arg(repo.path());
    cmd
}

fn with_hashes(repo: &Repo) -> Command {
    let hashes = repo.scratch_file("genericity.sha256", &hash_list(TERM));
    let mut cmd = xtask(repo);
    cmd.arg("--hashes").arg(hashes);
    cmd
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn genericity_detects_hashed_term() {
    let repo = Repo::new();
    repo.write("docs/notes.md", "line one\nThe ZorblaxConfig loader.\n");
    repo.write("src/lib.rs", "// clean\n");
    repo.git_ok(&["add", "."]);
    let out = with_hashes(&repo).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!("docs/notes.md:2: denied term (sha256 {})", hash_prefix(TERM))),
        "{text}"
    );
    assert!(
        !text.to_lowercase().contains(TERM),
        "a hit never prints the term: {text}"
    );
    assert!(!text.contains("src/lib.rs"));
}

#[test]
fn genericity_passes_clean_tree() {
    let repo = Repo::new();
    repo.write("README.md", "A generic project.\n");
    repo.write("src/main.rs", "fn main() {}\n");
    repo.git_ok(&["add", "."]);
    repo.git_ok(&["commit", "-q", "-m", "init"]);
    let out = with_hashes(&repo).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(stdout(&out).contains("2 files scanned"), "{}", stdout(&out));
}

#[test]
fn genericity_flags_denied_term_in_path() {
    let repo = Repo::new();
    repo.write("crates/zorblax/x.rs", "// clean\n");
    repo.write("fixtures/ZorblaxNotes.toml", "clean = true\n");
    repo.write("src/lib.rs", "// clean\n");
    repo.git_ok(&["add", "."]);
    let prefix = hash_prefix(TERM);

    for staged in [false, true] {
        let mut cmd = with_hashes(&repo);
        if staged {
            cmd.arg("--staged");
        }
        let out = cmd.output().unwrap();
        let text = stdout(&out);
        assert_eq!(out.status.code(), Some(1), "staged={staged}: {text}");
        for path in ["crates/zorblax/x.rs", "fixtures/ZorblaxNotes.toml"] {
            assert!(
                text.contains(&format!("{path}:0: denied term in the path (sha256 {prefix})")),
                "staged={staged}: {text}"
            );
        }
        assert!(!text.contains("src/lib.rs"), "staged={staged}: {text}");
        assert!(text.contains("2 hit(s)"), "staged={staged}: {text}");
    }

    // A tracked file deleted from the working tree keeps its path in the full-tree scan.
    repo.git_ok(&["commit", "-q", "-m", "init"]);
    std::fs::remove_file(repo.path().join("crates/zorblax/x.rs")).unwrap();
    let out = with_hashes(&repo).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(stdout(&out).contains("crates/zorblax/x.rs:0:"), "{}", stdout(&out));
}

#[test]
fn genericity_exemption_applies_to_full_tree_only() {
    let repo = Repo::new();
    repo.write("fixtures/genericity-exempt.txt", "# temporary\nlegacy/**\n");
    repo.write("legacy/old.rs", "const NAME: &str = \"zorblax\";\n");
    repo.git_ok(&["add", "."]);

    let full = with_hashes(&repo).output().unwrap();
    assert_eq!(full.status.code(), Some(0), "{}", stdout(&full));
    assert!(stdout(&full).contains("1 exempt"), "{}", stdout(&full));

    let staged = with_hashes(&repo).arg("--staged").output().unwrap();
    assert_eq!(
        staged.status.code(),
        Some(1),
        "the exemption never applies to --staged: {}",
        stdout(&staged)
    );
    assert!(stdout(&staged).contains("legacy/old.rs:1:"));
}

#[test]
fn genericity_staged_reads_the_index_not_the_worktree() {
    let repo = Repo::new();
    repo.write("a.txt", "clean\n");
    repo.git_ok(&["add", "a.txt"]);
    repo.write("a.txt", "zorblax\n");
    let out = with_hashes(&repo).arg("--staged").output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "an unstaged edit is not scanned: {}",
        stdout(&out)
    );

    repo.git_ok(&["add", "a.txt"]);
    repo.write("a.txt", "clean again\n");
    let out = with_hashes(&repo).arg("--staged").output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "the staged blob is scanned: {}",
        stdout(&out)
    );
}

#[test]
fn genericity_untracked_files_only_on_request() {
    let repo = Repo::new();
    repo.write("tracked.txt", "clean\n");
    repo.git_ok(&["add", "."]);
    repo.write("new.txt", "zorblax\n");
    assert_eq!(with_hashes(&repo).output().unwrap().status.code(), Some(0));
    assert_eq!(
        with_hashes(&repo).arg("--untracked").output().unwrap().status.code(),
        Some(1)
    );
}

#[test]
fn genericity_terms_file_adds_plain_terms() {
    let repo = Repo::new();
    repo.write("a.txt", "the Quux-Zork team\n");
    repo.git_ok(&["add", "."]);
    let terms = repo.scratch_file("terms.txt", "# extra\nquux zork\n");
    let out = with_hashes(&repo).arg("--terms").arg(&terms).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(!stdout(&out).to_lowercase().contains("quux"));

    let mut std_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"));
    repo.hermetic(&mut std_cmd);
    let hashes = repo.scratch_file("genericity.sha256", &hash_list(TERM));
    std_cmd
        .args(["genericity", "--root"])
        .arg(repo.path())
        .arg("--hashes")
        .arg(hashes);
    std_cmd.env("CASTER_GENERICITY_TERMS", &terms);
    assert_eq!(
        std_cmd.output().unwrap().status.code(),
        Some(1),
        "the variable names the same file"
    );
}

#[test]
fn genericity_fails_closed_without_hash_list() {
    let repo = Repo::new();
    repo.write("a.txt", "clean\n");
    repo.git_ok(&["add", "."]);
    let out = xtask(&repo)
        .arg("--hashes")
        .arg(repo.path().join("missing.sha256"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn genericity_default_hash_list_is_well_formed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/genericity.sha256");
    let text = std::fs::read_to_string(path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(!lines.is_empty());
    for l in lines {
        assert_eq!(l.len(), 64, "one lowercase SHA-256 per line");
        assert!(l.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)));
    }
}
