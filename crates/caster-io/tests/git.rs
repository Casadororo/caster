//! `gitx` against real repositories, every git call under the hermetic environment of `git_test_env`.

use caster_contracts::ErrorCode;
use caster_io::gitx::{Git, GitEnv, Ident, MergeTreeOutcome};
use caster_op::fakes::{GitTestEnv, git_test_env};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A work repository on `main` with a bare `origin`.
struct Repo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    origin: PathBuf,
    hermetic: GitTestEnv,
}

impl Repo {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let hermetic = git_test_env(tmp.path());
        let root = tmp.path().join("work");
        let origin = tmp.path().join("origin.git");
        let r = Self {
            root: root.clone(),
            origin: origin.clone(),
            hermetic,
            _tmp: tmp,
        };
        r.git_in(r.root.parent().unwrap(), &["init", "-q", "--bare", "origin.git"]);
        r.git_in(r.root.parent().unwrap(), &["init", "-q", "work"]);
        r.git(&["remote", "add", "origin", &origin.to_string_lossy()]);
        r
    }

    fn env(&self) -> GitEnv {
        GitEnv::new(
            self.hermetic.vars().iter().cloned(),
            self.hermetic.removed().iter().copied(),
        )
    }

    fn open(&self) -> Git {
        Git::open_with(&self.root, self.env()).unwrap()
    }

    fn cmd(&self, dir: &Path, args: &[&str]) -> Command {
        let mut c = Command::new("git");
        c.current_dir(dir).args(args);
        self.hermetic.apply(&mut c);
        c
    }

    fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.cmd(dir, args).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.root, args)
    }

    fn write(&self, rel: &str, content: &str) {
        let p = rel.split('/').fold(self.root.clone(), |p, s| p.join(s));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }

    /// Writes a file and commits it; returns the full SHA.
    fn commit(&self, rel: &str, content: &str, message: &str) -> String {
        self.write(rel, content);
        self.git(&["add", "--", rel]);
        self.git(&["commit", "-q", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn origin_ref(&self, name: &str) -> Option<String> {
        let out = self
            .cmd(&self.origin, &["rev-parse", "--verify", "--quiet", name])
            .output()
            .unwrap();
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn origin_refs(&self) -> String {
        self.git_in(&self.origin, &["for-each-ref", "--format=%(refname) %(objectname)"])
    }
}

fn canon(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap()
}

#[test]
fn git_push_uses_explicit_refspec() {
    let r = Repo::new();
    let a = r.commit("a.txt", "a\n", "A");
    r.git(&["branch", "other"]);
    r.git(&["push", "-q", "origin", "main", "other"]);
    // A push refspec that would force every branch, if git ever used it.
    r.git(&["config", "remote.origin.push", "+refs/heads/*:refs/heads/*"]);
    r.git(&["config", "push.default", "matching"]);
    // `other` diverges locally: pushing it would need a force.
    r.git(&["checkout", "-q", "other"]);
    r.git(&["commit", "-q", "--amend", "-m", "A rewritten"]);
    r.git(&["checkout", "-q", "main"]);
    let c = r.commit("c.txt", "c\n", "C");
    let before = r.origin_refs();

    let git = r.open();
    let out = git.push("origin", "main").unwrap();
    assert_eq!(out.refspec, "refs/heads/main:refs/heads/main");
    assert_eq!(out.old.as_deref(), Some(a.as_str()), "a fast-forward from A");
    assert_eq!(out.new, c);
    assert!(!out.up_to_date);
    assert_eq!(r.origin_ref("refs/heads/main").as_deref(), Some(c.as_str()));
    assert_eq!(
        r.origin_ref("refs/heads/other").as_deref(),
        Some(a.as_str()),
        "other was not forced"
    );
    let after = r.origin_refs();
    let changed: Vec<&str> = after.lines().filter(|l| !before.lines().any(|b| b == *l)).collect();
    assert_eq!(changed, [format!("refs/heads/main {c}")], "exactly one ref moved");

    let again = git.push("origin", "main").unwrap();
    assert!(again.up_to_date);

    // A local history that is not a fast-forward of the remote's is refused, never forced.
    r.git(&["reset", "-q", "--hard", &a]);
    r.commit("d.txt", "d\n", "D");
    let e = git.push("origin", "main").unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFastForward);
    assert_eq!(r.origin_ref("refs/heads/main").as_deref(), Some(c.as_str()));

    // A branch the remote does not have yet is created.
    r.git(&["branch", "lane/G1-S2"]);
    let new = git.push("origin", "lane/G1-S2").unwrap();
    assert_eq!(new.old, None);
    assert!(r.origin_ref("refs/heads/lane/G1-S2").is_some());
}

#[test]
fn io_git_push_refuses_bad_names_and_reports_hook_refusals() {
    let r = Repo::new();
    r.commit("a.txt", "a\n", "A");
    let git = r.open();
    assert_eq!(git.push("-x", "main").unwrap_err().code, ErrorCode::GitFailed);
    assert_eq!(git.push("origin", "bad..name").unwrap_err().code, ErrorCode::GitFailed);
    assert_eq!(git.push("origin", "--force").unwrap_err().code, ErrorCode::GitFailed);
    // A pre-push hook that refuses.
    let hooks = r.root.join("hooks");
    write_hook(&hooks, "pre-push", "#!/bin/sh\necho 'gate red' >&2\nexit 1\n");
    r.git(&["config", "core.hooksPath", &hooks.to_string_lossy().replace('\\', "/")]);
    let e = git.push("origin", "main").unwrap_err();
    assert_eq!(e.code, ErrorCode::GitFailed);
    assert!(r.origin_ref("refs/heads/main").is_none());
}

fn write_hook(dir: &Path, name: &str, script: &str) {
    fs::create_dir_all(dir).unwrap();
    let p = dir.join(name);
    fs::write(&p, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn io_git_open_finds_the_toplevel_and_git_dirs() {
    let r = Repo::new();
    r.commit("src/lib.rs", "x\n", "init");
    let git = Git::open_with(&r.root.join("src"), r.env()).unwrap();
    assert_eq!(canon(git.toplevel()), canon(&r.root));
    assert_eq!(canon(&git.common_dir().unwrap()), canon(&r.root.join(".git")));
    assert_eq!(canon(&git.git_dir().unwrap()), canon(&r.root.join(".git")));
    let bare = Git::open_with(&r.origin, r.env()).unwrap();
    assert_eq!(canon(bare.toplevel()), canon(&r.origin));
    let not_repo = r.root.parent().unwrap().join("plain");
    fs::create_dir_all(&not_repo).unwrap();
    assert_eq!(
        Git::open_with(&not_repo, r.env()).unwrap_err().code,
        ErrorCode::GitFailed
    );
    assert!(Git::open_with(&r.root.join("missing"), r.env()).is_err());
}

#[test]
fn io_git_head_and_branch() {
    let r = Repo::new();
    let git = r.open();
    assert!(git.head().is_err(), "no commit yet");
    let a = r.commit("a.txt", "a\n", "A");
    assert_eq!(git.head().unwrap(), a);
    assert_eq!(git.current_branch().unwrap().as_deref(), Some("main"));
    r.git(&["checkout", "-q", "--detach"]);
    assert_eq!(git.current_branch().unwrap(), None);
    assert_eq!(git.rev_parse("main").unwrap(), a);
}

#[test]
fn io_git_show_file_reads_committed_blobs() {
    let r = Repo::new();
    r.commit("caster.toml", "[project]\r\nid = \"x\"\r\n", "config");
    r.commit("docs/a b.md", "spaced\n", "docs");
    r.write("caster.toml", "edited in the worktree\n");
    let git = r.open();
    assert_eq!(
        git.show_file("HEAD", "caster.toml").unwrap().as_deref(),
        Some("[project]\r\nid = \"x\"\r\n"),
        "the committed bytes, not the worktree's"
    );
    assert_eq!(
        git.show_file("HEAD", "docs/a b.md").unwrap().as_deref(),
        Some("spaced\n")
    );
    assert_eq!(
        git.show_file("HEAD", "docs\\a b.md").unwrap().as_deref(),
        Some("spaced\n")
    );
    assert_eq!(git.show_file("HEAD", "nope.toml").unwrap(), None);
    assert_eq!(git.show_file("HEAD~1", "docs/a b.md").unwrap(), None);
    assert_eq!(
        git.show_file("no-such-rev", "caster.toml").unwrap_err().code,
        ErrorCode::GitFailed
    );
    assert!(git.show_file("--output=x", "caster.toml").is_err());
}

#[test]
fn io_git_log_reads_trailers_grep_and_days() {
    let r = Repo::new();
    r.write("old.txt", "o\n");
    r.git(&["add", "old.txt"]);
    let mut old = r.cmd(&r.root, &["commit", "-q", "-m", "Old work"]);
    old.env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z")
        .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z");
    assert!(old.status().unwrap().success());
    r.commit(
        "a.txt",
        "a\n",
        "G1-S2: parse the config\n\nBody text.\n\nSlice: G1-S2\nGate: passed full 3m",
    );
    r.commit("b.txt", "b\n", "Docs: notes");
    let git = r.open();
    let all = git.log("HEAD", None, None).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].subject, "Docs: notes", "newest first");
    let lane = &all[1];
    assert_eq!(lane.subject, "G1-S2: parse the config");
    assert_eq!(
        lane.trailers,
        [
            ("Slice".to_string(), "G1-S2".to_string()),
            ("Gate".to_string(), "passed full 3m".to_string())
        ]
    );
    assert!(lane.body.starts_with("Body text."));
    assert_eq!(lane.parents.len(), 1);
    assert_eq!(lane.author, "caster test");
    assert!(lane.when.is_some());
    let grep = git.log("HEAD", Some("G[0-9]+-S[0-9]+"), None).unwrap();
    assert_eq!(grep.len(), 1);
    let recent = git.log("HEAD", None, Some(30)).unwrap();
    assert_eq!(recent.len(), 2, "the 2020 commit is outside 30 days");
    let range = git.log("HEAD~1..HEAD", None, None).unwrap();
    assert_eq!(range.len(), 1);
    assert!(git.log("no-such-branch", None, None).is_err());
}

#[test]
fn io_git_changed_paths_and_ancestry() {
    let r = Repo::new();
    let a = r.commit("a.txt", "a\n", "A");
    r.git(&["mv", "a.txt", "moved.txt"]);
    r.git(&["commit", "-q", "-m", "move"]);
    let c = r.commit("docs/process/STATUS.md", "s\n", "status");
    let git = r.open();
    let mut changed = git.changed_paths(&format!("{a}..{c}")).unwrap();
    changed.sort();
    assert_eq!(changed, ["a.txt", "docs/process/STATUS.md", "moved.txt"]);
    assert!(git.is_ancestor(&a, &c).unwrap());
    assert!(!git.is_ancestor(&c, &a).unwrap());
    assert!(git.is_ancestor(&c, &c).unwrap());
    assert!(git.is_ancestor("nope", &c).is_err());
}

#[test]
fn io_git_refs_and_worktrees() {
    let r = Repo::new();
    r.commit("a.txt", "a\n", "A");
    r.git(&["branch", "lane/G1-S1"]);
    let wt = r.root.parent().unwrap().join("wt-g1-s2");
    r.git(&["worktree", "add", "-q", "-b", "lane/G1-S2", &wt.to_string_lossy()]);
    let git = r.open();
    let refs = git.refs("refs/heads/lane/").unwrap();
    let names: Vec<&str> = refs.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["refs/heads/lane/G1-S1", "refs/heads/lane/G1-S2"]);
    assert_eq!(refs[0].subject, "A");
    assert!(refs[0].when.is_some());
    assert_eq!(git.refs("").unwrap().len(), 3);
    let wts = git.worktrees().unwrap();
    assert_eq!(wts.len(), 2);
    assert_eq!(wts[0].branch.as_deref(), Some("main"));
    assert_eq!(canon(&wts[1].path), canon(&wt));
    assert_eq!(wts[1].branch.as_deref(), Some("lane/G1-S2"));
    assert_eq!(wts[1].head, git.rev_parse("lane/G1-S2").unwrap());
    let in_wt = git.at(&wt).unwrap();
    assert_eq!(in_wt.current_branch().unwrap().as_deref(), Some("lane/G1-S2"));
    assert_eq!(canon(&in_wt.common_dir().unwrap()), canon(&r.root.join(".git")));
}

#[test]
fn io_git_dirty_tree_and_index_match() {
    let r = Repo::new();
    r.commit("a.txt", "a\n", "A");
    let git = r.open();
    assert_eq!(git.dirty().unwrap(), 0);
    assert!(git.worktree_matches_index().unwrap());
    let clean_tree = git.write_tree().unwrap();
    assert_eq!(clean_tree, r.git(&["rev-parse", "HEAD^{tree}"]));

    r.write("a.txt", "changed\n");
    r.write("new.txt", "untracked\n");
    fs::write(r.root.join(".gitignore"), "ignored.txt\n").unwrap();
    r.write("ignored.txt", "x\n");
    assert_eq!(git.dirty().unwrap(), 3, "a.txt, new.txt and .gitignore");
    assert!(!git.worktree_matches_index().unwrap(), "unstaged change");
    r.git(&["add", "a.txt", ".gitignore"]);
    assert!(!git.worktree_matches_index().unwrap(), "an untracked file remains");
    r.git(&["add", "new.txt"]);
    assert!(git.worktree_matches_index().unwrap(), "ignored files do not count");
    assert_ne!(git.write_tree().unwrap(), clean_tree);
}

#[test]
fn io_git_first_parent_bringers_name_the_commit_and_path() {
    let r = Repo::new();
    let owner = r.commit(
        "kb/a.txt",
        "a bad case
",
        "owner's own",
    );
    let oid = r.git(&["rev-parse", "HEAD:kb/a.txt"]);
    // A lane brings the same bytes to another path; its merge does so against the first parent.
    r.git(&["checkout", "-q", "-b", "lane"]);
    r.commit(
        "kb/b.txt",
        "a bad case
",
        "lane copy",
    );
    r.git(&["checkout", "-q", "main"]);
    r.git(&["merge", "-q", "--no-ff", "-m", "merge the lane", "lane"]);
    let merge = r.git(&["rev-parse", "HEAD"]);
    let git = r.open();
    let found = git.first_parent_bringers(&merge, &oid).unwrap();
    assert_eq!(
        found,
        [(merge.clone(), "kb/b.txt".to_string()), (owner, "kb/a.txt".to_string())],
        "newest first, the lane's own commit off the first-parent line"
    );
    assert!(git.first_parent_bringers(&merge, &"0".repeat(40)).unwrap().is_empty());
    assert!(git.first_parent_bringers(&merge, "not-hex").is_err());
}

#[test]
fn io_git_merge_tree_clean_and_conflicts() {
    let r = Repo::new();
    let base = r.commit("shared.txt", "one\ntwo\n", "base");
    r.git(&["checkout", "-q", "-b", "lane"]);
    let lane_clean = r.commit("lane.txt", "l\n", "lane file");
    let lane_conflict = r.commit("shared.txt", "one\nLANE\n", "lane edit");
    r.git(&["checkout", "-q", "main"]);
    let main = r.commit("shared.txt", "one\nMAIN\n", "main edit");
    let git = r.open();
    match git.merge_tree("", &main, &lane_clean).unwrap() {
        MergeTreeOutcome::Clean { tree } => assert_eq!(tree.len(), 40),
        other => panic!("expected a clean merge, got {other:?}"),
    }
    match git.merge_tree(&base, &main, &lane_conflict).unwrap() {
        MergeTreeOutcome::Conflicts { tree, paths } => {
            assert_eq!(tree.len(), 40);
            assert_eq!(paths, ["shared.txt"]);
        }
        other => panic!("expected conflicts, got {other:?}"),
    }
    assert_eq!(git.head().unwrap(), main, "merge-tree touches no ref");
    assert_eq!(git.dirty().unwrap(), 0, "nor the worktree");
}

#[test]
fn io_git_cherry_pick_without_commit() {
    let r = Repo::new();
    r.commit("shared.txt", "one\n", "base");
    r.git(&["checkout", "-q", "-b", "lane"]);
    let add = r.commit("lane.txt", "l\n", "lane file");
    let edit = r.commit("shared.txt", "LANE\n", "lane edit");
    r.git(&["checkout", "-q", "main"]);
    let main = r.commit("shared.txt", "MAIN\n", "main edit");
    let git = r.open();
    git.cherry_pick_no_commit(std::slice::from_ref(&add)).unwrap();
    assert_eq!(git.head().unwrap(), main, "nothing committed");
    assert_eq!(fs::read_to_string(r.root.join("lane.txt")).unwrap(), "l\n");
    r.git(&["commit", "-q", "-m", "picked"]);
    let e = git.cherry_pick_no_commit(&[edit]).unwrap_err();
    assert_eq!(e.code, ErrorCode::MergeConflict);
    assert!(e.message.contains("shared.txt"), "{}", e.message);
    assert!(git.cherry_pick_no_commit(&["--abort".to_string()]).is_err());
    git.cherry_pick_no_commit(&[]).unwrap();
}

#[test]
fn io_git_commit_runs_the_pinned_hooks() {
    let r = Repo::new();
    r.commit("a.txt", "a\n", "A");
    let hooks = r.root.parent().unwrap().join("hooks");
    write_hook(&hooks, "pre-commit", "#!/bin/sh\necho ran > hook-ran.txt\nexit 0\n");
    r.write("b.txt", "b\n");
    r.git(&["add", "b.txt"]);
    let git = r.open();
    let sha = git
        .commit(
            "G1-S2: add b",
            "# Why\n\nBecause.",
            &[("Slice".into(), "G1-S2".into()), ("Executor".into(), "claude".into())],
            &hooks,
        )
        .unwrap();
    assert_eq!(sha, git.head().unwrap());
    assert!(r.root.join("hook-ran.txt").exists(), "the pinned pre-commit hook ran");
    let c = &git.log("HEAD", None, None).unwrap()[0];
    assert_eq!(c.subject, "G1-S2: add b");
    assert!(c.body.starts_with("# Why\n\nBecause."), "{:?}", c.body);
    assert_eq!(
        c.trailers,
        [
            ("Slice".to_string(), "G1-S2".to_string()),
            ("Executor".to_string(), "claude".to_string())
        ]
    );

    write_hook(
        &hooks,
        "pre-commit",
        "#!/bin/sh\necho 'gate: verify failed' >&2\nexit 1\n",
    );
    fs::remove_file(r.root.join("hook-ran.txt")).unwrap();
    r.write("c.txt", "c\n");
    r.git(&["add", "c.txt"]);
    let e = git.commit("refused", "", &[], &hooks).unwrap_err();
    assert_eq!(e.code, ErrorCode::GitFailed);
    assert!(e.message.contains("git commit failed"), "{}", e.message);
    assert_eq!(git.head().unwrap(), sha, "no commit was made");
}

#[test]
fn io_git_pinned_handle_runs_no_hook_and_refuses_a_filled_hooks_dir() {
    let r = Repo::new();
    r.commit(
        "a.txt", "a
", "A",
    );
    let hooks = r.root.parent().unwrap().join("hooks");
    write_hook(
        &hooks,
        "pre-commit",
        "#!/bin/sh
echo ran > hook-ran.txt
exit 0
",
    );
    r.git(&["config", "core.hooksPath", &hooks.to_string_lossy().replace('\\', "/")]);
    let empty = r.root.parent().unwrap().join("no-hooks");
    fs::create_dir_all(&empty).unwrap();
    let git = Git::open_pinned(&r.root, r.env(), &empty).unwrap();
    assert!(git.is_pinned() && git.at(&r.root).unwrap().is_pinned());
    r.write(
        "b.txt", "b
",
    );
    r.git(&["add", "b.txt"]);
    // The call's own hooks path comes before the pins, so the empty dir wins over it and over the config.
    git.commit("add b", "", &[], &hooks).unwrap();
    assert!(!r.root.join("hook-ran.txt").exists(), "no hook ran");
    write_hook(
        &empty,
        "post-checkout",
        "#!/bin/sh
exit 0
",
    );
    assert_eq!(git.head().unwrap_err().code, ErrorCode::PolicyDenied);
    assert_eq!(
        Git::open_pinned(&r.root, r.env(), &empty).unwrap_err().code,
        ErrorCode::PolicyDenied
    );
}

#[test]
fn io_git_handle_config_stays_under_the_pins() {
    let r = Repo::new();
    let a = r.commit("a.txt", "a\n", "A");
    let hooks = r.root.parent().unwrap().join("hooks");
    write_hook(&hooks, "post-checkout", "#!/bin/sh\necho ran > hook-ran.txt\nexit 0\n");
    let empty = r.root.parent().unwrap().join("no-hooks");
    fs::create_dir_all(&empty).unwrap();
    let own_hooks = vec![format!("core.hooksPath={}", hooks.to_string_lossy().replace('\\', "/"))];
    let git = Git::open_pinned(&r.root, r.env(), &empty)
        .unwrap()
        .with_config(&own_hooks)
        .unwrap();
    git.checkout_detached(&a).unwrap();
    assert!(
        !r.root.join("hook-ran.txt").exists(),
        "the pin wins over the handle's config"
    );
    // The handle's options reach every call: a file a revision has, restored literally through them.
    let files = git.tree_files(&a).unwrap();
    assert_eq!(
        files
            .iter()
            .map(|f| (f.mode.as_str(), f.path.as_str()))
            .collect::<Vec<_>>(),
        [("100644", "a.txt")]
    );
    fs::remove_file(r.root.join("a.txt")).unwrap();
    git.checkout_paths_from(&a, &["a.txt".to_string()]).unwrap();
    assert_eq!(fs::read_to_string(r.root.join("a.txt")).unwrap(), "a\n");
    assert!(!r.root.join("hook-ran.txt").exists());
    // Unpinned, the same option applies.
    let plain = Git::open_with(&r.root, r.env())
        .unwrap()
        .with_config(&own_hooks)
        .unwrap();
    plain.checkout_detached(&a).unwrap();
    assert!(r.root.join("hook-ran.txt").exists(), "the handle's hooks path applies");
    for bad in ["no-value", "=x", "-c=x", "a.b=x\ny"] {
        let e = git.clone().with_config(&[bad.to_string()]).unwrap_err();
        assert_eq!(e.code, ErrorCode::GitFailed, "{bad:?}");
    }
}

#[test]
fn io_git_commit_tree_is_deterministic_and_unsigned() {
    let r = Repo::new();
    let a = r.commit(
        "a.txt", "a
", "A",
    );
    let b = r.commit(
        "b.txt", "b
", "B",
    );
    // Countermanded: a signing program would fail here.
    r.git(&["config", "commit.gpgSign", "true"]);
    let git = r.open();
    let tree = git.tree(&b).unwrap();
    let ident = Ident {
        name: "caster",
        email: "proof@caster.invalid",
        date: "@0 +0000",
    };
    let one = git
        .commit_tree(
            &tree,
            &[&b, &a],
            "subject
",
            &ident,
        )
        .unwrap();
    assert_eq!(
        git.commit_tree(
            &tree,
            &[&b, &a],
            "subject
",
            &ident
        )
        .unwrap(),
        one
    );
    assert_eq!(
        r.git(&["rev-list", "--parents", "-n", "1", &one]),
        format!("{one} {b} {a}")
    );
    assert_eq!(
        r.git(&["log", "-1", "--format=%an <%ae> %at %cn %ct", &one]),
        "caster <proof@caster.invalid> 0 caster 0"
    );
    assert_eq!(r.git(&["for-each-ref", "--contains", &one]), "");
    assert_eq!(
        git.commit_tree(&tree, &["-x"], "m", &ident).unwrap_err().code,
        ErrorCode::GitFailed
    );
}

#[test]
fn io_git_index_entry_round_trips_after_an_add() {
    let r = Repo::new();
    r.commit("a.txt", "a\n", "A");
    let git = r.open();
    let staged = |g: &Git| g.staged_paths().unwrap();

    // A tracked path: the entry is HEAD's, and putting it back undoes an add.
    let before = git.index_entry("a.txt").unwrap().expect("a.txt is in the index");
    assert_eq!(before.mode, "100644");
    assert_eq!(before.oid, r.git(&["rev-parse", "HEAD:a.txt"]));
    r.write("a.txt", "changed\n");
    git.add(&["a.txt"]).unwrap();
    assert_eq!(staged(&git), ["a.txt"]);
    git.restore_index_entry("a.txt", Some(&before)).unwrap();
    assert!(staged(&git).is_empty(), "the add is undone");
    assert_eq!(
        fs::read_to_string(r.root.join("a.txt")).unwrap(),
        "changed\n",
        "the work tree stays"
    );

    // An untracked path has no entry, and putting "none" back removes the added one.
    r.write("new.txt", "n\n");
    assert_eq!(git.index_entry("new.txt").unwrap(), None);
    git.add(&["new.txt"]).unwrap();
    assert!(git.index_entry("new.txt").unwrap().is_some());
    git.restore_index_entry("new.txt", None).unwrap();
    assert_eq!(git.index_entry("new.txt").unwrap(), None);
    assert!(r.root.join("new.txt").is_file(), "the file stays");
    assert!(git.index_entry("-x").is_err(), "an option-like path is refused");
}

#[test]
fn io_git_integration_of_a_branch_without_commits_has_no_head() {
    // A repository just adopted: HEAD names `main`, which has no commit yet, and the work tree holds new files.
    let r = Repo::new();
    std::fs::write(
        r.root.join("PROMPT.md"),
        "# prompt
",
    )
    .unwrap();
    let git = r.open();
    let i = git.integration("main", "origin", 30).unwrap();
    assert_eq!(i.branch, "main");
    assert_eq!(i.head, "");
    assert_eq!((i.ahead, i.behind), (0, 0));
    assert_eq!(i.dirty, 1, "the untracked file");
    // A branch that is not HEAD's and does not exist stays an error.
    assert!(git.integration("nope", "origin", 30).is_err());
}

#[test]
fn io_git_integration_counts_ahead_behind_and_dirty() {
    let r = Repo::new();
    r.commit("a.txt", "a\n", "A");
    r.git(&["push", "-q", "origin", "main"]);
    r.git(&["fetch", "-q", "origin"]);
    let git = r.open();
    let i = git.integration("main", "origin", 30).unwrap();
    assert_eq!((i.ahead, i.behind, i.dirty), (0, 0, 0));
    assert_eq!(i.branch, "main");
    assert_eq!(i.head, r.git(&["rev-parse", "--short=7", "HEAD"]));

    // The remote moves on through another clone, and so does the local branch.
    let other = r.root.parent().unwrap().join("other");
    r.git_in(
        r.root.parent().unwrap(),
        &["clone", "-q", &r.origin.to_string_lossy(), &other.to_string_lossy()],
    );
    fs::write(other.join("remote.txt"), "r\n").unwrap();
    r.git_in(&other, &["add", "remote.txt"]);
    r.git_in(&other, &["commit", "-q", "-m", "remote"]);
    r.git_in(&other, &["push", "-q", "origin", "main"]);
    r.commit("b.txt", "b\n", "B");
    r.commit("c.txt", "c\n", "C");
    git.fetch("origin", "+refs/heads/main:refs/remotes/origin/main")
        .unwrap();
    r.write("dirty.txt", "x\n");
    let i = git.integration("main", "origin", 30).unwrap();
    assert_eq!((i.ahead, i.behind, i.dirty), (2, 1, 1));

    let none = git.integration("main", "upstream", 30).unwrap();
    assert_eq!((none.ahead, none.behind), (0, 0), "no tracking ref");
    assert!(git.integration("nope", "origin", 30).is_err());
}

#[test]
fn io_git_remote_url_and_fetch() {
    let r = Repo::new();
    let a = r.commit("a.txt", "a\n", "A");
    let git = r.open();
    assert_eq!(git.remote_url("origin", false).unwrap(), r.origin.to_string_lossy());
    assert_eq!(git.remote_url("origin", true).unwrap(), r.origin.to_string_lossy());
    assert_eq!(git.remote_url("nope", false).unwrap_err().code, ErrorCode::GitFailed);
    r.git(&["push", "-q", "origin", "main"]);
    git.fetch(&r.origin.to_string_lossy(), "+refs/heads/main:refs/caster/kimi/G1-S1")
        .unwrap();
    assert_eq!(r.git(&["rev-parse", "refs/caster/kimi/G1-S1"]), a);
    assert!(git.fetch("origin", "refs/heads/missing:refs/x").is_err());
}

#[test]
fn io_git_sparse_checkout_hides_paths() {
    let r = Repo::new();
    r.write("CLAUDE.md", "c\n");
    r.write("src/lib.rs", "x\n");
    r.write("docs/process/STATUS.md", "s\n");
    r.write(".caster/hooks/pre-commit", "#!/bin/sh\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "files"]);
    let git = r.open();
    git.sparse_checkout(&["/*".into(), "!/CLAUDE.md".into(), "!/docs/process/".into()])
        .unwrap();
    assert!(!r.root.join("CLAUDE.md").exists());
    assert!(!r.root.join("docs").join("process").join("STATUS.md").exists());
    assert!(r.root.join("src").join("lib.rs").exists());
    assert!(r.root.join(".caster").join("hooks").join("pre-commit").exists());
    assert!(git.sparse_checkout(&["a\nb".into()]).is_err());
}

#[test]
fn watched_files_move_with_the_repo() {
    let r = Repo::new();
    r.commit("a.txt", "a\n", "A");
    r.git(&["push", "-q", "origin", "main"]);
    let git = r.open();
    let w = git.watched(&["main"]);
    assert!(w.iter().any(|p| p.ends_with("HEAD")), "{w:?}");
    assert!(w.iter().any(|p| p.ends_with("index")));
    assert!(
        w.iter().any(|p| p.ends_with("refs/heads")),
        "path components, on any OS"
    );
    assert!(w.iter().any(|p| p.ends_with("refs/remotes/origin/main")));
    let s = Git::stamp(&w);
    assert_eq!(s.0.len(), w.len());
    assert!(s.0.iter().any(|t| t.is_some()), "HEAD exists");
    assert_eq!(Git::stamp(&w), s, "nothing changed, nothing to ask");
    fs::remove_dir_all(&r.root).unwrap();
    assert!(git.watched(&["main"]).is_empty());
}

#[test]
fn io_git_tree_names_the_tree_of_a_revision() {
    let r = Repo::new();
    let git = r.open();
    let a = r.commit("a.txt", "a\n", "A");
    let tree = git.tree(&a).unwrap();
    assert_eq!(tree.len(), 40);
    assert_eq!(tree, r.git(&["rev-parse", &format!("{a}^{{tree}}")]).trim());
    assert_eq!(git.tree("main").unwrap(), tree);
    assert_eq!(git.tree("HEAD").unwrap(), git.write_tree().unwrap());
    assert!(git.tree("--all").is_err());
    assert!(git.tree("no-such-branch").is_err());
}
