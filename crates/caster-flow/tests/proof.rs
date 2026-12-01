//! The proof subject and the persistent proof trees (docs/design/specialists.md §7.3 steps 2 and 4) on a
//! FixtureRepo: the would-be merge commit, its conflicts, the trees' reset and their refusals, and no lane hook
//! running in them.

mod common;

use caster_contracts::ErrorCode;
use caster_flow::proof::{ProofTree, ProofTrees, SubjectOutcome};
use common::{World, config};
use std::fs;
use std::path::Path;

const LANE: &str = "lane/G1-S1";
const LANE_REF: &str = "refs/heads/lane/G1-S1";

fn world() -> World {
    World::with_config(&config())
}

/// The proof trees of `w` under `<scratch>/lanes`, outside the main checkout (as the default `../<id>-lanes`).
fn trees(w: &World) -> ProofTrees {
    trees_at(w, &w.repo.scratch().join("lanes"))
}

fn trees_at(w: &World, worktrees: &Path) -> ProofTrees {
    ProofTrees::new(&w.ctx(), w.root(), worktrees)
}

/// Commits `files` on `main` in the main checkout.
fn commit_main(w: &World, files: &[(&str, &str)], subject: &str) {
    for (path, content) in files {
        w.repo.write(path, content);
        w.repo.git(&["add", "--", path]);
    }
    w.repo.git(&["commit", "-q", "-m", subject]);
}

/// Commits `files` on the lane branch (made from `main` when new; `exec` files executable), then switches back to
/// `main`. Returns the lane head.
fn commit_lane(w: &World, files: &[(&str, &str)], exec: bool) -> String {
    w.repo.git(&["switch", "-q", "-C", LANE]);
    for (path, content) in files {
        w.repo.write(path, content);
        if exec {
            w.repo.git(&["add", "--chmod=+x", "--", path]);
        } else {
            w.repo.git(&["add", "--", path]);
        }
    }
    w.repo.git(&["commit", "-q", "-m", "lane work"]);
    let head = w.repo.git(&["rev-parse", "HEAD"]);
    w.repo.git(&["switch", "-q", "main"]);
    head
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn subject_sha(t: &ProofTrees) -> String {
    t.subject("refs/heads/main", LANE_REF)
        .expect("subject")
        .ready()
        .expect("no conflict")
        .sha
}

#[test]
fn proof_subject_is_the_would_be_merge_commit() {
    let w = world();
    let lane = commit_lane(&w, &[("lane.txt", "lane\n")], false);
    commit_main(&w, &[("main.txt", "main\n")], "main moves on");
    let integration = w.repo.head();
    let status = w.repo.git(&["status", "--porcelain"]);
    let t = trees(&w);

    let s = t
        .subject("refs/heads/main", LANE_REF)
        .expect("subject")
        .ready()
        .expect("no conflict");
    assert_eq!(
        (s.integration.as_str(), s.lane.as_str()),
        (integration.as_str(), lane.as_str())
    );
    // Integration head first, lane head second, and the merged tree.
    let parents = w.repo.git(&["rev-list", "--parents", "-n", "1", &s.sha]);
    assert_eq!(parents, format!("{} {integration} {lane}", s.sha));
    assert_eq!(w.repo.git(&["rev-parse", &format!("{}^{{tree}}", s.sha)]), s.tree);
    let files = w.repo.git(&["ls-tree", "-r", "--name-only", &s.sha]);
    for f in ["caster.toml", "lane.txt", "main.txt"] {
        assert!(files.lines().any(|l| l == f), "{f} in the subject: {files}");
    }
    // The same pair gives the same commit, and no ref names it.
    assert_eq!(subject_sha(&t), s.sha);
    assert_eq!(w.repo.git(&["for-each-ref", "--contains", &s.sha]), "");
    // The main checkout is untouched.
    assert_eq!(w.repo.git(&["rev-parse", "HEAD"]), integration);
    assert_eq!(w.repo.git(&["status", "--porcelain"]), status);

    let dir = t.prepare(ProofTree::Headless, &s.sha, &[]).expect("prepare");
    assert_eq!(dir, w.repo.scratch().join("lanes").join(".proof").join("headless"));
    assert_eq!(w.git_in(&dir, &["rev-parse", "HEAD"]), s.sha);
    assert_eq!(fs::read_to_string(dir.join("lane.txt")).unwrap(), "lane\n");
    assert_eq!(fs::read_to_string(dir.join("main.txt")).unwrap(), "main\n");
    // A revision, not a full SHA, is never checked out.
    let e = t.prepare(ProofTree::Headless, "main", &[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
}

#[test]
fn proof_subject_conflict_names_the_paths() {
    let w = world();
    commit_main(&w, &[("shared.txt", "base\n")], "base");
    commit_lane(&w, &[("shared.txt", "lane\n"), ("other.txt", "other\n")], false);
    commit_main(&w, &[("shared.txt", "main\n")], "main changes it too");
    let t = trees(&w);

    let out = t.subject("refs/heads/main", LANE_REF).expect("subject");
    assert_eq!(out, SubjectOutcome::Conflicts(vec!["shared.txt".to_string()]));
    let e = out.ready().unwrap_err();
    assert_eq!(e.code, ErrorCode::MergeConflict);
    assert!(e.message.contains("shared.txt"), "{}", e.message);
    assert!(
        !t.tree_dir(ProofTree::Headless).exists(),
        "no tree is made for a conflict"
    );
}

#[test]
fn proof_subject_takes_only_full_shas_or_branch_refs() {
    let w = world();
    let lane = commit_lane(&w, &[("lane.txt", "lane\n")], false);
    // A tag named like the lane branch would win over it for a short name.
    let first = w.repo.sha("refs/heads/main~1");
    w.repo.git(&["tag", LANE, &first]);
    let t = trees(&w);

    for (integration, lane_rev) in [
        ("main", LANE_REF),
        ("refs/heads/main", LANE),
        ("refs/heads/main", "refs/heads/"),
    ] {
        let e = t.subject(integration, lane_rev).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{integration} {lane_rev}: {e:?}");
    }
    let s = t
        .subject("refs/heads/main", LANE_REF)
        .expect("subject")
        .ready()
        .expect("no conflict");
    assert_eq!(s.lane, lane);
    let by_sha = t
        .subject(&w.repo.head(), &lane)
        .expect("subject")
        .ready()
        .expect("no conflict");
    assert_eq!(by_sha.sha, s.sha);
}

#[test]
fn proof_tree_reset_clears_index_marks_and_gitlink_dirs() {
    let w = world();
    let first = w.repo.head();
    commit_lane(&w, &[("a.txt", "a\n"), ("b.txt", "b\n")], false);
    // The lane also commits a gitlink: `sub` names a commit, as a submodule would.
    w.repo.git(&["switch", "-q", LANE]);
    w.repo
        .git(&["update-index", "--add", "--cacheinfo", &format!("160000,{first},sub")]);
    w.repo.git(&["commit", "-q", "-m", "a gitlink"]);
    w.repo.git(&["switch", "-q", "main"]);
    let t = trees(&w);
    let s = subject_sha(&t);
    let dir = t.prepare(ProofTree::Headless, &s, &[]).expect("prepare");
    assert!(dir.join("sub").is_dir());

    // A run hides its edits from git and writes into the gitlink's directory.
    w.git_in(&dir, &["update-index", "--skip-worktree", "a.txt"]);
    w.git_in(&dir, &["update-index", "--assume-unchanged", "b.txt"]);
    fs::write(dir.join("a.txt"), "changed by a run\n").unwrap();
    fs::write(dir.join("b.txt"), "changed by a run\n").unwrap();
    fs::write(dir.join("sub/planted.txt"), "planted").unwrap();
    w.git_in(&dir.join("sub"), &["init", "-q"]);

    t.prepare(ProofTree::Headless, &s, &[]).expect("prepare again");
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "a\n");
    assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "b\n");
    let marks = w.git_in(&dir, &["ls-files", "-v"]);
    assert!(marks.lines().all(|l| l.starts_with("H ")), "{marks}");
    assert!(dir.join("sub").is_dir());
    assert_eq!(
        fs::read_dir(dir.join("sub")).unwrap().count(),
        0,
        "the gitlink's directory is empty"
    );
}

#[test]
fn proof_tree_git_runs_no_lane_hook() {
    let w = world();
    let marker = w.repo.scratch().join("hook-ran");
    let m = slash(&marker);
    let hooks: Vec<(String, String)> = ["post-checkout", "reference-transaction", "post-index-change"]
        .iter()
        .map(|h| {
            (
                format!(".caster/hooks/{h}"),
                format!("#!/bin/sh\necho {h} >> \"{m}\"\n"),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = hooks.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect();
    commit_lane(&w, &files, true);
    // The project's hooks path is relative, as caster installs it: a checkout runs the hooks of the commit it
    // checks out. Set after the lane commit, so building the fixture runs none.
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
    assert!(!marker.exists());
    let t = trees(&w);
    let s = subject_sha(&t);

    let dir = t.prepare(ProofTree::Headless, &s, &[]).expect("prepare");
    assert!(
        dir.join(".caster/hooks/post-checkout").is_file(),
        "the lane's hooks are in the tree"
    );
    // Again, with the hooks already in the tree when the checkout starts, and the other tree.
    t.prepare(ProofTree::Headless, &s, &[]).expect("prepare again");
    t.prepare(ProofTree::Display, &s, &[])
        .expect("prepare the display tree");
    assert!(
        !marker.exists(),
        "a lane hook ran: {}",
        fs::read_to_string(&marker).unwrap_or_default()
    );
    // The control: the same checkout through plain git runs them.
    w.git_in(&dir, &["checkout", "-q", "-f", "--detach", &s]);
    let ran = fs::read_to_string(&marker).expect("a plain checkout runs the lane's hooks");
    assert!(ran.contains("post-checkout"), "{ran}");
}

#[test]
fn proof_tree_refuses_a_filled_hooks_dir() {
    let w = world();
    commit_lane(&w, &[("lane.txt", "lane\n")], false);
    let t = trees(&w);
    let s = subject_sha(&t);
    t.prepare(ProofTree::Headless, &s, &[]).expect("prepare");

    let planted = t.hooks_dir().join("post-checkout");
    fs::write(&planted, "#!/bin/sh\nexit 0\n").unwrap();
    let e = t.prepare(ProofTree::Headless, &s, &[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    let e = t.subject("refs/heads/main", LANE_REF).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    fs::remove_file(&planted).unwrap();
    t.prepare(ProofTree::Headless, &s, &[])
        .expect("prepare once the dir is empty again");
}

#[test]
fn proof_tree_clean_keeps_only_keep_caches() {
    let w = world();
    commit_main(&w, &[(".gitignore", "*.log\n")], "ignore logs");
    commit_lane(&w, &[("src/tracked.txt", "tracked\n")], false);
    let t = trees(&w);
    let s = subject_sha(&t);
    let dir = t.prepare(ProofTree::Headless, &s, &[]).expect("prepare");

    // What a run leaves behind.
    let put = |rel: &str, text: &str| {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    put("obj/cache.bin", "cache");
    put("game/.godot/imported.bin", "imported");
    put("sub/obj/nested.bin", "not anchored");
    put("junk.txt", "junk");
    put("build.log", "ignored");
    put("src/tracked.txt", "changed by a run");
    put("nested/file.txt", "in a nested repository");
    w.git_in(&dir.join("nested"), &["init", "-q"]);

    // An entry that is not a plain directory path is refused before anything is removed.
    let e = t.prepare(ProofTree::Headless, &s, &["**".to_string()]).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{e:?}");
    assert!(dir.join("junk.txt").exists());

    let keep = vec!["obj/".to_string(), "game/.godot".to_string()];
    t.prepare(ProofTree::Headless, &s, &keep).expect("prepare with caches");
    assert_eq!(fs::read_to_string(dir.join("obj/cache.bin")).unwrap(), "cache");
    assert_eq!(
        fs::read_to_string(dir.join("game/.godot/imported.bin")).unwrap(),
        "imported"
    );
    for gone in ["sub", "junk.txt", "build.log", "nested"] {
        assert!(!dir.join(gone).exists(), "{gone} is removed");
    }
    assert_eq!(fs::read_to_string(dir.join("src/tracked.txt")).unwrap(), "tracked\n");

    // Without keep_caches the caches go too.
    t.prepare(ProofTree::Headless, &s, &[]).expect("prepare without caches");
    assert!(!dir.join("obj").exists() && !dir.join("game").exists());
}

#[test]
fn proof_tree_clean_refuses_a_foreign_toplevel() {
    let w = world();
    commit_lane(&w, &[("lane.txt", "lane\n")], false);
    // Worktrees inside the main checkout: a proof tree that lost its `.git` file resolves to the main checkout.
    let worktrees = w.root().join("lanes");
    let t = trees_at(&w, &worktrees);
    let s = subject_sha(&t);
    let dir = t.prepare(ProofTree::Headless, &s, &[]).expect("prepare");
    let precious = w.root().join("precious.txt");
    fs::write(&precious, "untracked in the main checkout").unwrap();

    fs::write(dir.join("left.txt"), "left").unwrap();

    // A `.git` file rewritten to name the main checkout's git dir, or another worktree's admin dir: the top level
    // and the common dir still match, but a checkout would move that checkout's HEAD and index.
    let own = fs::read_to_string(dir.join(".git")).unwrap();
    let other = w.worktree("G1-S2");
    let other_head = w.git_in(&other, &["rev-parse", "HEAD"]);
    let other_admin = w.git_in(&other, &["rev-parse", "--absolute-git-dir"]);
    for gitdir in [slash(&w.common()), other_admin] {
        fs::write(dir.join(".git"), format!("gitdir: {gitdir}\n")).unwrap();
        let e = t.prepare(ProofTree::Headless, &s, &[]).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
        assert!(e.message.contains("which is not its own"), "{}", e.message);
    }
    assert_eq!(w.git_in(w.root(), &["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert_eq!(w.git_in(&other, &["rev-parse", "HEAD"]), other_head);
    assert!(w.git_in(&other, &["symbolic-ref", "HEAD"]).starts_with("refs/heads/"));
    assert!(precious.exists() && dir.join("left.txt").exists(), "nothing is cleaned");
    fs::write(dir.join(".git"), own).unwrap();
    t.prepare(ProofTree::Headless, &s, &[])
        .expect("prepare with its own .git file");
    assert!(!dir.join("left.txt").exists());

    fs::remove_file(dir.join(".git")).unwrap();
    fs::write(dir.join("left.txt"), "left").unwrap();
    let e = t.prepare(ProofTree::Headless, &s, &[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    assert!(e.message.contains("is not its own top level"), "{}", e.message);
    assert!(precious.exists() && dir.join("left.txt").exists(), "nothing is cleaned");

    // Another repository in the tree's place: its top level is the tree, but it is not this repository's.
    fs::remove_dir_all(&dir).unwrap();
    fs::create_dir_all(&dir).unwrap();
    w.git_in(&dir, &["init", "-q"]);
    fs::write(dir.join("left.txt"), "left").unwrap();
    let e = t.prepare(ProofTree::Headless, &s, &[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    assert!(e.message.contains("belongs to"), "{}", e.message);
    assert!(precious.exists() && dir.join("left.txt").exists(), "nothing is cleaned");

    // A link in the tree's place, to the main checkout: refused before git runs there.
    fs::remove_dir_all(&dir).unwrap();
    if link_dir(w.root(), &dir) {
        let e = t.prepare(ProofTree::Headless, &s, &[]).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
        assert!(e.message.contains("not a real directory"), "{}", e.message);
        assert!(precious.exists(), "nothing is cleaned");
        remove_link(&dir);
    }
    // Once what stood there is gone, the tree is made again at the path its deleted worktree left registered.
    let again = t.prepare(ProofTree::Headless, &s, &[]).expect("the tree is made again");
    assert_eq!(w.git_in(&again, &["rev-parse", "HEAD"]), s);
    assert!(precious.exists());
}

/// A link at `link` to the directory `target`: a symbolic link, or on Windows without the right to make one a
/// junction, which needs none. Whether one was made (on Windows one must be).
fn link_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(target, link).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(target, link).is_ok()
        || std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link.to_string_lossy().replace('/', "\\"))
            .arg(target.to_string_lossy().replace('/', "\\"))
            .output()
            .is_ok_and(|o| o.status.success());
    #[cfg(windows)]
    assert!(linked, "neither a symbolic link nor a junction could be made");
    linked
}

/// Removes the link itself, never what it points to.
fn remove_link(link: &Path) {
    let _ = fs::remove_file(link).or_else(|_| fs::remove_dir(link));
}
