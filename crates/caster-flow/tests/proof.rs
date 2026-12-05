//! The proof subject and the persistent proof trees (docs/design/specialists.md §7.3 steps 2 and 4) on a
//! FixtureRepo: the would-be merge commit, its conflicts, the trees' reset and their refusals, no lane hook running
//! in them, the trusted overlay from the integration head, the sparse checkout of `[proof] unmeasured` and the Git
//! LFS pointers left after it.

mod common;

use caster_contracts::config::ProofSection;
use caster_contracts::proof::ExamItem;
use caster_contracts::{CasterError, ErrorCode};
use caster_flow::proof::{Harness, Prepared, ProofTree, ProofTrees, SubjectOutcome};
use common::{World, config};
use std::fs;
use std::path::{Path, PathBuf};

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

/// Prepares `tree` at `subject` with `main` as the integration head, no trusted config and no items, keeping
/// `keep`: the reset alone (and the specialists' `proof/` overlay, empty in these fixtures).
fn reset(w: &World, t: &ProofTrees, tree: ProofTree, subject: &str, keep: &[&str]) -> Result<PathBuf, CasterError> {
    let mut proof = ProofSection::default();
    proof.keep_caches = keep.iter().map(|k| k.to_string()).collect();
    let integration = w.repo.sha("refs/heads/main");
    let h = Harness {
        integration: &integration,
        proof: &proof,
        items: &[],
    };
    t.prepare(tree, subject, &h).map(|p| p.dir)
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

    let dir = reset(&w, &t, ProofTree::Headless, &s.sha, &[]).expect("prepare");
    assert_eq!(dir, w.repo.scratch().join("lanes").join(".proof").join("headless"));
    assert_eq!(w.git_in(&dir, &["rev-parse", "HEAD"]), s.sha);
    assert_eq!(fs::read_to_string(dir.join("lane.txt")).unwrap(), "lane\n");
    assert_eq!(fs::read_to_string(dir.join("main.txt")).unwrap(), "main\n");
    // A revision, not a full SHA, is never checked out.
    let e = reset(&w, &t, ProofTree::Headless, "main", &[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    // The trusted paths come from the subject's first parent, or from the integration head measured on its own.
    let proof = ProofSection::default();
    let wrong = Harness {
        integration: &lane,
        proof: &proof,
        items: &[],
    };
    let e = t.prepare(ProofTree::Headless, &s.sha, &wrong).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    let itself = Harness {
        integration: &integration,
        proof: &proof,
        items: &[],
    };
    t.prepare(ProofTree::Headless, &integration, &itself)
        .expect("the integration head under its own harness");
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
    let dir = reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare");
    assert!(dir.join("sub").is_dir());

    // A run hides its edits from git and writes into the gitlink's directory.
    w.git_in(&dir, &["update-index", "--skip-worktree", "a.txt"]);
    w.git_in(&dir, &["update-index", "--assume-unchanged", "b.txt"]);
    fs::write(dir.join("a.txt"), "changed by a run\n").unwrap();
    fs::write(dir.join("b.txt"), "changed by a run\n").unwrap();
    fs::write(dir.join("sub/planted.txt"), "planted").unwrap();
    w.git_in(&dir.join("sub"), &["init", "-q"]);

    reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare again");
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

    let dir = reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare");
    assert!(
        dir.join(".caster/hooks/post-checkout").is_file(),
        "the lane's hooks are in the tree"
    );
    // Again, with the hooks already in the tree when the checkout starts, and the other tree.
    reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare again");
    reset(&w, &t, ProofTree::Display, &s, &[]).expect("prepare the display tree");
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
    reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare");

    let planted = t.hooks_dir().join("post-checkout");
    fs::write(&planted, "#!/bin/sh\nexit 0\n").unwrap();
    let e = reset(&w, &t, ProofTree::Headless, &s, &[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    let e = t.subject("refs/heads/main", LANE_REF).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    fs::remove_file(&planted).unwrap();
    reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare once the dir is empty again");
}

#[test]
fn proof_tree_clean_keeps_only_keep_caches() {
    let w = world();
    commit_main(&w, &[(".gitignore", "*.log\n")], "ignore logs");
    commit_lane(&w, &[("src/tracked.txt", "tracked\n")], false);
    let t = trees(&w);
    let s = subject_sha(&t);
    let dir = reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare");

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
    let e = reset(&w, &t, ProofTree::Headless, &s, &["**"]).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{e:?}");
    assert!(dir.join("junk.txt").exists());

    reset(&w, &t, ProofTree::Headless, &s, &["obj/", "game/.godot"]).expect("prepare with caches");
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
    reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare without caches");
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
    let dir = reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare");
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
        let e = reset(&w, &t, ProofTree::Headless, &s, &[]).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
        assert!(e.message.contains("which is not its own"), "{}", e.message);
    }
    assert_eq!(w.git_in(w.root(), &["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert_eq!(w.git_in(&other, &["rev-parse", "HEAD"]), other_head);
    assert!(w.git_in(&other, &["symbolic-ref", "HEAD"]).starts_with("refs/heads/"));
    assert!(precious.exists() && dir.join("left.txt").exists(), "nothing is cleaned");
    fs::write(dir.join(".git"), own).unwrap();
    reset(&w, &t, ProofTree::Headless, &s, &[]).expect("prepare with its own .git file");
    assert!(!dir.join("left.txt").exists());

    fs::remove_file(dir.join(".git")).unwrap();
    fs::write(dir.join("left.txt"), "left").unwrap();
    let e = reset(&w, &t, ProofTree::Headless, &s, &[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    assert!(e.message.contains("is not its own top level"), "{}", e.message);
    assert!(precious.exists() && dir.join("left.txt").exists(), "nothing is cleaned");

    // Another repository in the tree's place: its top level is the tree, but it is not this repository's.
    fs::remove_dir_all(&dir).unwrap();
    fs::create_dir_all(&dir).unwrap();
    w.git_in(&dir, &["init", "-q"]);
    fs::write(dir.join("left.txt"), "left").unwrap();
    let e = reset(&w, &t, ProofTree::Headless, &s, &[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    assert!(e.message.contains("belongs to"), "{}", e.message);
    assert!(precious.exists() && dir.join("left.txt").exists(), "nothing is cleaned");

    // A link in the tree's place, to the main checkout: refused before git runs there.
    fs::remove_dir_all(&dir).unwrap();
    if link_dir(w.root(), &dir) {
        let e = reset(&w, &t, ProofTree::Headless, &s, &[]).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
        assert!(e.message.contains("not a real directory"), "{}", e.message);
        assert!(precious.exists(), "nothing is cleaned");
        remove_link(&dir);
    }
    // Once what stood there is gone, the tree is made again at the path its deleted worktree left registered.
    let again = reset(&w, &t, ProofTree::Headless, &s, &[]).expect("the tree is made again");
    assert_eq!(w.git_in(&again, &["rev-parse", "HEAD"]), s);
    assert!(precious.exists());
}

const INSTRUMENTS: &str = "tools/proof/**";

/// `[proof]` with the instrument globs `instruments`.
fn proof_with(instruments: &[&str]) -> ProofSection {
    let mut p = ProofSection::default();
    p.instrument_paths = instruments.iter().map(|g| g.to_string()).collect();
    p
}

/// An item that runs `instrument` with these inputs and `uses`.
fn item(instrument: &str, inputs: &[&str], uses: &[&str]) -> ExamItem {
    let mut i = ExamItem::default();
    i.instrument = instrument.to_string();
    i.inputs = inputs.iter().map(|p| p.to_string()).collect();
    i.uses = uses.iter().map(|p| p.to_string()).collect();
    i
}

/// Prepares the headless tree at `subject` with `main` as the integration head.
fn prepare(
    w: &World,
    t: &ProofTrees,
    subject: &str,
    proof: &ProofSection,
    items: &[(&str, &ExamItem)],
) -> Result<Prepared, CasterError> {
    let integration = w.repo.sha("refs/heads/main");
    let h = Harness {
        integration: &integration,
        proof,
        items,
    };
    t.prepare(ProofTree::Headless, subject, &h)
}

/// Adds `content` at `path` to the index exactly as spelled (no file in the work tree, so no file system folds its
/// case), with `mode`.
fn stage_exact(w: &World, path: &str, content: &str, mode: &str) {
    let tmp = w.repo.scratch().join("blob.tmp");
    fs::write(&tmp, content).unwrap();
    let oid = w.repo.git(&["hash-object", "-w", "--", &slash(&tmp)]);
    w.repo
        .git(&["update-index", "--add", "--cacheinfo", &format!("{mode},{oid},{path}")]);
}

fn read(dir: &Path, rel: &str) -> String {
    fs::read_to_string(dir.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn lane_added_file_in_instrument_path_is_absent_from_proof_tree() {
    let w = world();
    commit_main(
        &w,
        &[
            ("tools/proof/run.sh", "trusted\n"),
            ("tools/proof/lib/util.sh", "util\n"),
            ("specialists/alpha/proof/exam.toml", "# exam\n"),
            ("src/game.txt", "game\n"),
        ],
        "the harness",
    );
    // The lane changes the instrument, adds files beside it, in a new directory, in a specialist's proof and under
    // a differently cased spelling of the instrument path; and changes its own code.
    w.repo.git(&["switch", "-q", "-C", LANE]);
    for (path, content) in [
        ("tools/proof/run.sh", "lane\n"),
        ("tools/proof/evil.sh", "evil\n"),
        ("tools/proof/plugins/skip.sh", "skip\n"),
        ("specialists/alpha/proof/data/planted.toml", "planted\n"),
        ("specialists/beta/proof/exam.toml", "# a specialist not hired\n"),
        ("src/game.txt", "lane game\n"),
    ] {
        w.repo.write(path, content);
        w.repo.git(&["add", "--", path]);
    }
    stage_exact(&w, "TOOLS/Proof/upper.sh", "upper\n", "100644");
    w.repo.git(&["commit", "-q", "-m", "lane work"]);
    w.repo.git(&["switch", "-q", "-f", "main"]);
    let names = w.repo.git(&["ls-tree", "-r", "--name-only", LANE_REF]);
    assert!(names.lines().any(|l| l == "TOOLS/Proof/upper.sh"), "{names}");
    let t = trees(&w);
    let s = subject_sha(&t);
    let mut proof = proof_with(&[INSTRUMENTS]);
    proof.keep_caches = vec!["tools/proof/cache".into(), "obj".into()];

    let p = prepare(&w, &t, &s, &proof, &[]).expect("prepare");
    let dir = p.dir.clone();
    assert_eq!(read(&dir, "tools/proof/run.sh"), "trusted\n");
    assert_eq!(read(&dir, "tools/proof/lib/util.sh"), "util\n");
    assert_eq!(read(&dir, "specialists/alpha/proof/exam.toml"), "# exam\n");
    for gone in [
        "tools/proof/evil.sh",
        "tools/proof/plugins",
        "tools/proof/upper.sh",
        "TOOLS/Proof/upper.sh",
        "specialists/alpha/proof/data",
        "specialists/beta/proof",
    ] {
        assert!(!dir.join(gone).exists(), "{gone} is gone");
    }
    // Outside the trusted paths the lane's work is what is measured.
    assert_eq!(read(&dir, "src/game.txt"), "lane game\n");
    assert_eq!(w.git_in(&dir, &["rev-parse", "HEAD"]), s);
    assert!(p.pointers.is_empty() && p.unfetched.is_empty(), "{p:?}");

    // A run leaves files in a kept cache under the instrument path and in another kept cache: the first is
    // emptied (a trusted path is the integration head's whatever is kept), the other kept.
    for (rel, text) in [("tools/proof/cache/stale.sh", "stale\n"), ("obj/cache.bin", "cache")] {
        fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
        fs::write(dir.join(rel), text).unwrap();
    }
    prepare(&w, &t, &s, &proof, &[]).expect("prepare again");
    assert!(!dir.join("tools/proof/cache").exists());
    assert_eq!(read(&dir, "obj/cache.bin"), "cache");
    assert_eq!(read(&dir, "tools/proof/run.sh"), "trusted\n");
}

#[test]
fn lane_changed_exam_input_is_restored_from_integration_head() {
    let w = world();
    commit_main(
        &w,
        &[
            ("tools/proof/run.sh", "trusted\n"),
            ("specialists/alpha/proof/data/levels.toml", "levels = 3 # $Id$\n"),
            ("specialists/alpha/proof/exam.toml", "# exam\n"),
            ("game/data/palette.toml", "palette = 1\n"),
            ("game/data/other.toml", "other = 1\n"),
        ],
        "the harness and its inputs",
    );
    // The lane rewrites both inputs, removes the exam, and asks for keyword expansion everywhere: an attribute that
    // would rewrite the restored files if the lane's `.gitattributes` applied to them.
    commit_lane(
        &w,
        &[
            ("specialists/alpha/proof/data/levels.toml", "levels = 0 # $Id$\n"),
            ("game/data/palette.toml", "palette = 0\n"),
            ("game/data/other.toml", "other = 0\n"),
            (".gitattributes", "* ident\n"),
        ],
        false,
    );
    w.repo.git(&["switch", "-q", LANE]);
    w.repo.git(&["rm", "-q", "--", "specialists/alpha/proof/exam.toml"]);
    w.repo.git(&["commit", "-q", "-m", "the lane removes the exam"]);
    w.repo.git(&["switch", "-q", "main"]);
    let t = trees(&w);
    let s = subject_sha(&t);
    let proof = proof_with(&[INSTRUMENTS]);
    let measure = item(
        "tools/proof/run.sh",
        &["specialists/alpha/proof/data/levels.toml", "game/data/palette.toml"],
        &["tools/proof/run.sh", "tools/proof/lib/**"],
    );
    let items = [("alpha.measure", &measure)];

    let dir = prepare(&w, &t, &s, &proof, &items).expect("prepare").dir;
    assert_eq!(
        read(&dir, "specialists/alpha/proof/data/levels.toml"),
        "levels = 3 # $Id$\n"
    );
    assert_eq!(read(&dir, "game/data/palette.toml"), "palette = 1\n");
    assert_eq!(read(&dir, "specialists/alpha/proof/exam.toml"), "# exam\n");
    // A file no item reads stays the lane's.
    assert_eq!(read(&dir, "game/data/other.toml"), "other = 0\n");

    // A run edits an input in place and puts its size and times back: git sees no change, the overlay rewrites it.
    let input = dir.join("game/data/palette.toml");
    let modified = fs::metadata(&input).unwrap().modified().unwrap();
    fs::write(&input, "palette = 9\n").unwrap();
    fs::File::options()
        .write(true)
        .open(&input)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    prepare(&w, &t, &s, &proof, &items).expect("prepare again");
    assert_eq!(read(&dir, "game/data/palette.toml"), "palette = 1\n");
}

#[test]
fn trusted_path_missing_at_integration_head_fails_closed() {
    let w = world();
    commit_main(&w, &[("tools/proof/run.sh", "trusted\n")], "the harness");
    commit_lane(
        &w,
        &[
            ("specialists/alpha/proof/data/new.toml", "lane data\n"),
            ("tools/proof/new.sh", "lane instrument\n"),
            ("src/run.sh", "lane code\n"),
        ],
        false,
    );
    let t = trees(&w);
    let s = subject_sha(&t);
    let proof = proof_with(&[INSTRUMENTS]);

    let cases = [
        (
            item("tools/proof/run.sh", &["specialists/alpha/proof/data/new.toml"], &[]),
            ErrorCode::NotFound,
            "specialists/alpha/proof/data/new.toml",
        ),
        (
            item("tools/proof/new.sh", &[], &[]),
            ErrorCode::NotFound,
            "tools/proof/new.sh",
        ),
        (
            item("tools/proof/run.sh", &[], &["tools/proof/new.sh"]),
            ErrorCode::NotFound,
            "tools/proof/new.sh",
        ),
        (item("src/run.sh", &[], &[]), ErrorCode::PolicyDenied, "src/run.sh"),
    ];
    for (it, code, path) in &cases {
        let e = prepare(&w, &t, &s, &proof, &[("alpha.check", it)]).unwrap_err();
        assert_eq!(e.code, *code, "{path}: {e:?}");
        assert!(
            e.message.contains(path) && e.message.contains("alpha.check"),
            "{}",
            e.message
        );
        assert!(
            !t.tree_dir(ProofTree::Headless).exists(),
            "nothing is checked out for {path}"
        );
    }
    let ok = item("tools/proof/run.sh", &[], &["tools/proof/run.sh"]);
    prepare(&w, &t, &s, &proof, &[("alpha.check", &ok)]).expect("an item whose files are all there");
}

#[test]
fn unmeasured_paths_are_not_checked_out() {
    let w = world();
    commit_main(
        &w,
        &[
            ("art/source/hero.psd", "source art\n"),
            ("art/hero.png", "exported\n"),
            ("refs/look.png", "reference\n"),
            ("game/main.txt", "game\n"),
            ("specialists/alpha/proof/golden/g1.png", "golden\n"),
        ],
        "art and references",
    );
    commit_lane(&w, &[("game/lane.txt", "lane\n")], false);
    let t = trees(&w);
    let s = subject_sha(&t);
    let mut proof = proof_with(&[INSTRUMENTS]);
    // A trusted path left out too: the overlay restores it anyway.
    proof.unmeasured = vec![
        "art/source/**".into(),
        "refs/".into(),
        "specialists/alpha/proof/golden/**".into(),
    ];

    let dir = prepare(&w, &t, &s, &proof, &[]).expect("prepare").dir;
    for gone in ["art/source", "refs"] {
        assert!(!dir.join(gone).exists(), "{gone} is not checked out");
    }
    for here in ["art/hero.png", "game/main.txt", "game/lane.txt"] {
        assert!(dir.join(here).is_file(), "{here} is checked out");
    }
    assert_eq!(read(&dir, "specialists/alpha/proof/golden/g1.png"), "golden\n");
    let marks = w.git_in(&dir, &["ls-files", "-v", "--", "art/source/hero.psd", "game/main.txt"]);
    assert_eq!(marks, "S art/source/hero.psd\nH game/main.txt", "{marks}");
    // Nothing of the repository's config changed: the patterns are the tree's own and every checkout passes the
    // setting.
    let cfg = w.repo.git(&["config", "--list", "--local"]);
    assert!(!cfg.contains("sparse") && !cfg.contains("worktreeconfig"), "{cfg}");

    // A run writes at a left-out path, and hides an edit of a checked-out file behind a skip-worktree mark: the
    // next sparse reset removes the one and restores the other, since git sets the marks from the patterns again.
    fs::create_dir_all(dir.join("art/source")).unwrap();
    fs::write(dir.join("art/source/hero.psd"), "planted\n").unwrap();
    w.git_in(&dir, &["update-index", "--skip-worktree", "game/main.txt"]);
    fs::write(dir.join("game/main.txt"), "hidden\n").unwrap();
    prepare(&w, &t, &s, &proof, &[]).expect("prepare again");
    assert!(!dir.join("art/source/hero.psd").exists());
    assert_eq!(read(&dir, "game/main.txt"), "game\n");
    assert_eq!(
        w.git_in(&dir, &["ls-files", "-v", "--", "game/main.txt"]),
        "H game/main.txt"
    );

    // Without unmeasured the tree is whole again.
    prepare(&w, &t, &s, &proof_with(&[INSTRUMENTS]), &[]).expect("prepare without unmeasured");
    assert_eq!(read(&dir, "art/source/hero.psd"), "source art\n");
    assert_eq!(read(&dir, "refs/look.png"), "reference\n");

    // An entry git would read otherwise than the merge's matcher is refused before anything runs.
    for bad in ["{art,refs}/**", "!art/**", "art\\source", "../x", "", " art/**"] {
        let mut p = proof_with(&[INSTRUMENTS]);
        p.unmeasured = vec![bad.to_string()];
        let e = prepare(&w, &t, &s, &p, &[]).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{bad:?}: {e:?}");
    }
}

#[test]
fn trusted_path_link_is_refused_not_followed() {
    let w = world();
    commit_main(&w, &[("tools/proof/run.sh", "trusted\n")], "the harness");
    commit_lane(&w, &[("src/a.txt", "a\n")], false);
    let t = trees(&w);
    let s = subject_sha(&t);
    let mut proof = proof_with(&[INSTRUMENTS]);
    proof.keep_caches = vec!["tools/proof/cache".into()];
    let dir = prepare(&w, &t, &s, &proof, &[]).expect("prepare").dir;

    // A run leaves a link in a kept cache under the instrument path, to a directory outside the tree.
    let outside = w.repo.scratch().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.txt"), "outside").unwrap();
    fs::create_dir_all(dir.join("tools/proof/cache")).unwrap();
    if link_dir(&outside, &dir.join("tools/proof/cache/out")) {
        let e = prepare(&w, &t, &s, &proof, &[]).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
        assert!(e.message.contains("tools/proof/cache/out"), "{}", e.message);
        assert_eq!(fs::read_to_string(outside.join("keep.txt")).unwrap(), "outside");
        remove_link(&dir.join("tools/proof/cache/out"));
        prepare(&w, &t, &s, &proof, &[]).expect("prepare once the link is gone");
    }

    // A symbolic link under a trusted path at the integration head is refused before the tree is touched.
    stage_exact(&w, "tools/proof/link.sh", "../../outside/keep.txt", "120000");
    w.repo.git(&["commit", "-q", "-m", "a link among the instruments"]);
    let s = subject_sha(&t);
    fs::write(dir.join("left.txt"), "left").unwrap();
    let e = prepare(&w, &t, &s, &proof, &[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    assert!(e.message.contains("symbolic link"), "{}", e.message);
    assert!(dir.join("left.txt").exists(), "nothing is cleaned");
}

#[test]
fn lfs_pointer_golden_fails_its_item() {
    let w = world();
    let oid = "a".repeat(64);
    let pointer = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 12345\n");
    // A smudge filter standing in for git-lfs: it leaves each pointer as it is and records the options it was given.
    // It shows the options reach the filter and the pointer is caught; that git-lfs downloads only the included
    // paths and writes a pointer where a download fails was checked by hand with git-lfs 3.7.1.
    let marker = w.repo.scratch().join("fetchinclude");
    let script = w.repo.scratch().join("smudge.sh");
    fs::write(
        &script,
        format!(
            "git config --get lfs.fetchinclude >> \"{m}\"\ngit config --get lfs.skipdownloaderrors >> \"{m}\"\ncat\n",
            m = slash(&marker)
        ),
    )
    .unwrap();
    w.repo
        .git(&["config", "filter.lfs.smudge", &format!("sh \"{}\"", slash(&script))]);
    commit_main(
        &w,
        &[
            (".gitattributes", "*.png filter=lfs\n"),
            ("tools/proof/run.sh", "trusted\n"),
            ("specialists/alpha/proof/golden/g1.png", &pointer),
            ("specialists/beta/proof/data/ok.toml", "ok = 1\n"),
        ],
        "goldens in LFS",
    );
    commit_lane(&w, &[("src/a.txt", "a\n")], false);
    let t = trees(&w);
    let s = subject_sha(&t);
    let proof = proof_with(&[INSTRUMENTS]);
    let compare = item("tools/proof/run.sh", &[], &[]);
    let other = item("tools/proof/run.sh", &["specialists/beta/proof/data/ok.toml"], &[]);
    let items = [("alpha.compare", &compare), ("beta.other", &other)];

    let p = prepare(&w, &t, &s, &proof, &items).expect("prepare");
    let golden = "specialists/alpha/proof/golden/g1.png".to_string();
    assert_eq!(p.pointers, vec![golden.clone()]);
    assert_eq!(
        p.unfetched.into_iter().collect::<Vec<_>>(),
        vec![("alpha.compare".to_string(), vec![golden])]
    );
    let seen = fs::read_to_string(&marker).expect("the filter ran");
    assert!(
        seen.lines()
            .any(|l| l == "specialists/*/proof,tools/proof,specialists/beta/proof/data/ok.toml"),
        "{seen}"
    );
    assert!(seen.lines().any(|l| l == "true"), "{seen}");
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
