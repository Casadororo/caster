//! The proof subject and the persistent proof trees (docs/design/specialists.md §7.3 steps 2 and 4) on a
//! FixtureRepo: the would-be merge commit, its conflicts, the trees' reset and their refusals, no lane hook running
//! in them, the trusted overlay from the integration head, the sparse checkout of `[proof] unmeasured`, the Git
//! LFS pointers left after it, and the instrument runner (steps 5 and 6): the argv, the cleared environment, the
//! timeout's tree kill, the result and the fingerprint.

mod common;

use caster_contracts::config::ProofSection;
use caster_contracts::proof::{ExamItem, ExamThreshold, ThresholdDirection};
use caster_contracts::{CasterError, ErrorCode};
use caster_flow::proof::{Harness, ItemCall, ItemEnd, Prepared, ProofTree, ProofTrees, SubjectOutcome};
use caster_op::{Ctx, EnvFacts};
use common::{World, config};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
        allowed: None,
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
fn proof_tree_restores_allowed_instruments_from_the_subject() {
    let w = world();
    commit_main(
        &w,
        &[
            (
                "tools/proof/a.sh",
                "head a
",
            ),
            (
                "tools/proof/b.sh",
                "1
2
3
4
5
",
            ),
        ],
        "the instruments",
    );
    let base = w.repo.head();
    let lane = commit_lane(
        &w,
        &[(
            "tools/proof/a.sh",
            "lane a
",
        )],
        false,
    );
    commit_main(
        &w,
        &[(
            "tools/proof/b.sh",
            "one
2
3
4
5
",
        )],
        "the head's own change",
    );
    let integration = w.repo.sha("refs/heads/main");
    let t = trees(&w);
    let subject = subject_sha(&t);
    let mut proof = ProofSection::default();
    proof.instrument_paths = vec!["tools/proof/**".into()];
    let harness = |allowed: Option<&str>| -> Result<Prepared, CasterError> {
        let h = Harness {
            integration: &integration,
            allowed,
            proof: &proof,
            items: &[],
        };
        t.prepare(ProofTree::Headless, &subject, &h)
    };
    let read = |dir: &Path, rel: &str| fs::read_to_string(dir.join(rel)).unwrap();
    // Without an Allow the overlay puts the integration head's instruments back over the lane's.
    let p = harness(None).unwrap();
    assert_eq!(
        (read(&p.dir, "tools/proof/a.sh"), p.allowed),
        (
            "head a
"
            .to_string(),
            None
        )
    );
    // With one, the subject's: the allowed lane head's change, and the integration head's own.
    let p = harness(Some(&lane)).unwrap();
    assert_eq!(p.allowed.as_deref(), Some(lane.as_str()));
    assert_eq!(
        read(&p.dir, "tools/proof/a.sh"),
        "lane a
"
    );
    assert_eq!(
        read(&p.dir, "tools/proof/b.sh"),
        "one
2
3
4
5
"
    );
    // The allowed commit must be the subject's second parent.
    let e = harness(Some(&integration)).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");

    // A lane from before the head's change edits the same instrument elsewhere: the subject holds a merge of both,
    // which neither side committed and the owner never saw, so nothing is restored.
    w.repo.git(&["switch", "-q", "-C", LANE, &base]);
    w.repo.write(
        "tools/proof/b.sh",
        "1
2
3
4
five
",
    );
    w.repo.git(&["add", "--", "tools/proof/b.sh"]);
    w.repo.git(&["commit", "-q", "-m", "lane edits b"]);
    let merged_lane = w.repo.git(&["rev-parse", "HEAD"]);
    w.repo.git(&["switch", "-q", "main"]);
    let subject = subject_sha(&t);
    assert_eq!(
        w.repo.git(&["show", &format!("{subject}:tools/proof/b.sh")]),
        "one
2
3
4
five"
    );
    let h = Harness {
        integration: &integration,
        allowed: Some(&merged_lane),
        proof: &proof,
        items: &[],
    };
    let e = t.prepare(ProofTree::Headless, &subject, &h).unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
    assert!(
        e.message.contains(
            "tools/proof/b.sh of the would-be merge commit is neither the integration head's nor the allowed"
        ),
        "{e:?}"
    );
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
        allowed: None,
        proof: &proof,
        items: &[],
    };
    let e = t.prepare(ProofTree::Headless, &s.sha, &wrong).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    let itself = Harness {
        integration: &integration,
        allowed: None,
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
        allowed: None,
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

// The instrument runner (§7.3 steps 5 and 6).

const STEP: &str = "20260101-0001-proof-G1-S1";

/// A context with the fixture's git variables, the runner's `PATH` and `SystemRoot` (an instrument needs a shell
/// and its tools), and `extra`, none of which comes from this process's environment but those two.
fn run_ctx(w: &World, extra: &[(&str, &str)]) -> Ctx {
    let mut ctx = w.ctx();
    let mut vars = ctx.env.vars.clone();
    for (k, v) in caster_testkit::system_env() {
        if k == "PATH" || k == "SystemRoot" {
            vars.insert(k.to_string(), v.to_string_lossy().into_owned());
        }
    }
    for (k, v) in extra {
        vars.insert((*k).to_string(), (*v).to_string());
    }
    ctx.env = EnvFacts::from_vars(vars, false, false);
    ctx
}

/// The proof trees of `w` (as [`trees`]) whose instruments see `run_ctx(w, extra)`'s environment.
fn run_trees(w: &World, extra: &[(&str, &str)]) -> ProofTrees {
    ProofTrees::new(&run_ctx(w, extra), w.root(), &w.repo.scratch().join("lanes"))
}

/// An armed item: `instrument` with `args` and a threshold.
fn armed(instrument: &str, args: &str) -> ExamItem {
    let mut i = item(instrument, &[], &[]);
    i.args = args.to_string();
    let mut t = ExamThreshold::default();
    t.value = Some(1.0);
    t.direction = Some(ThresholdDirection::LowerIsTighter);
    i.threshold.insert("score_max".into(), t);
    i
}

/// Commits `files` on `main` and prepares the headless tree at `main` for `items` under `proof`.
fn prepared_at_main(
    w: &World,
    t: &ProofTrees,
    files: &[(&str, &str)],
    proof: &ProofSection,
    items: &[(&str, &ExamItem)],
) -> Prepared {
    commit_main(w, files, "the harness");
    let main = w.repo.sha("refs/heads/main");
    prepare(w, t, &main, proof, items).expect("prepare")
}

fn call<'a>(name: &'a str, values: &'a BTreeMap<String, String>, timeout: Duration) -> ItemCall<'a> {
    ItemCall {
        step: STEP,
        name,
        values,
        from: None,
        seed: None,
        timeout,
    }
}

fn harness<'a>(p: &'a Prepared, proof: &'a ProofSection, items: &'a [(&'a str, &'a ExamItem)]) -> Harness<'a> {
    Harness {
        integration: &p.integration,
        allowed: None,
        proof,
        items,
    }
}

#[test]
fn instrument_runs_with_cleared_environment() {
    let w = world();
    let t = run_trees(&w, &[("CASTER_LEAK_PROBE", "leaked")]);
    let mut proof = proof_with(&[INSTRUMENTS]);
    proof.env = vec!["MODE=proof".into(), "TEMP=shared".into()];
    let env_item = armed("tools/proof/env.sh", "{out}");
    let items = [("alpha.env", &env_item)];
    let script = "env > \"$1/env.txt\"\nprintf '{\"value\": 1.5}' > \"$CASTER_PROOF_OUT/result.json\"\n";
    let p = prepared_at_main(&w, &t, &[("tools/proof/env.sh", script)], &proof, &items);
    let none = BTreeMap::new();

    let run = t
        .run_item(
            &p,
            &harness(&p, &proof, &items),
            &call("alpha.env", &none, Duration::from_secs(120)),
        )
        .expect("runs");
    assert_eq!(run.end, ItemEnd::Value(1.5), "{run:?}");
    let inv = run.invocation.expect("it ran");
    assert_eq!(inv.cwd, p.dir);
    let scratch = t.tmp_dir().join(STEP).join("alpha.env");
    assert_eq!(
        (inv.out.clone(), inv.temp.clone()),
        (scratch.join("out"), scratch.join("temp"))
    );
    // The whole environment: the engine's PATH and SystemRoot, [proof] env, then a fresh TEMP that [proof] env
    // does not replace, and the out directory.
    let mut names: Vec<&str> = inv.env.iter().map(|(k, _)| k.as_str()).collect();
    names.sort_unstable();
    let mut want = vec!["CASTER_PROOF_OUT", "MODE", "PATH", "TEMP", "TMP", "TMPDIR"];
    if caster_testkit::system_env().iter().any(|(k, _)| *k == "SystemRoot") {
        want.push("SystemRoot");
    }
    want.sort_unstable();
    assert_eq!(names, want);
    let seen = read(&inv.out, "env.txt");
    let lines: Vec<String> = seen.lines().map(|l| l.replace('\\', "/")).collect();
    let has = |prefix: &str| lines.iter().any(|l| l.to_ascii_uppercase().starts_with(prefix));
    assert!(lines.iter().any(|l| l == "MODE=proof"), "{seen}");
    assert!(has("PATH="), "{seen}");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("TEMP=") && l.ends_with("alpha.env/temp")),
        "{seen}"
    );
    // Nothing else of the engine's environment, nor of this process's.
    for leak in [
        "CASTER_LEAK_PROBE=",
        "CARGO_MANIFEST_DIR=",
        "CARGO_PKG_NAME=",
        "GIT_CONFIG_GLOBAL=",
    ] {
        assert!(!has(leak), "{leak} reached the instrument: {seen}");
    }
    assert!(inv.log.is_file());

    // An item that is not armed runs nothing.
    let mut bare = armed("tools/proof/env.sh", "{out}");
    bare.threshold.clear();
    let items = [("alpha.env", &bare)];
    let run = t
        .run_item(
            &p,
            &harness(&p, &proof, &items),
            &call("alpha.env", &none, Duration::from_secs(60)),
        )
        .expect("refused as data");
    assert_eq!(run.end, ItemEnd::NotArmed("it has no threshold".into()));
    assert!(run.invocation.is_none());
}

#[test]
fn instrument_value_counts_only_on_exit_zero() {
    let w = world();
    let t = run_trees(&w, &[]);
    let proof = proof_with(&[INSTRUMENTS]);
    let crash = armed("tools/proof/crash.sh", "{out}");
    let nothing = armed("tools/proof/nothing.sh", "{out}");
    let text = armed("tools/proof/text.sh", "{out}");
    let ok = armed("tools/proof/ok.sh", "{out}");
    let items = [
        ("alpha.crash", &crash),
        ("alpha.nothing", &nothing),
        ("alpha.text", &text),
        ("alpha.ok", &ok),
    ];
    let p = prepared_at_main(
        &w,
        &t,
        &[
            (
                "tools/proof/crash.sh",
                "printf '{\"value\": 0}' > \"$1/result.json\"\nexit 3\n",
            ),
            ("tools/proof/nothing.sh", "exit 0\n"),
            (
                "tools/proof/text.sh",
                "printf '{\"value\": \"0.5\", \"pass\": true}' > \"$1/result.json\"\n",
            ),
            (
                "tools/proof/ok.sh",
                "printf '{\"value\": 0.25, \"pass\": false}' > \"$1/result.json\"\n",
            ),
        ],
        &proof,
        &items,
    );
    let h = harness(&p, &proof, &items);
    let none = BTreeMap::new();
    let end = |name: &str| {
        t.run_item(&p, &h, &call(name, &none, Duration::from_secs(120)))
            .expect("runs")
            .end
    };
    assert_eq!(end("alpha.crash"), ItemEnd::Crashed("exit 3".into()));
    assert!(matches!(end("alpha.nothing"), ItemEnd::Missing(_)));
    assert!(matches!(end("alpha.text"), ItemEnd::Missing(_)));
    // The value counts; the instrument's own `pass` does not.
    assert_eq!(end("alpha.ok"), ItemEnd::Value(0.25));
    // A tree prepared without the item runs nothing.
    let other = armed("tools/proof/ok.sh", "{out}");
    let more = [("alpha.ok", &ok), ("alpha.other", &other)];
    let e = t
        .run_item(
            &p,
            &harness(&p, &proof, &more),
            &call("alpha.other", &none, Duration::from_secs(60)),
        )
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
}

#[test]
fn item_arg_outside_scenes_is_refused() {
    let w = world();
    let t = run_trees(&w, &[]);
    let proof = proof_with(&[INSTRUMENTS]);
    let mut capture = armed("tools/proof/capture.sh", "--scene {scene} --out {out}");
    capture.scenes = vec!["lookdev".into(), "zone1".into(), "-rf".into()];
    let items = [("alpha.capture", &capture)];
    let p = prepared_at_main(&w, &t, &[("tools/proof/capture.sh", "exit 0\n")], &proof, &items);
    let h = harness(&p, &proof, &items);
    let plan = |pairs: &[(&str, &str)]| {
        let values: BTreeMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        t.stage_item(&p, &h, &call("alpha.capture", &values, Duration::from_secs(60)))
    };

    let inv = plan(&[("scene", "zone1")]).expect("a scene of the item");
    assert_eq!(&inv.args[1..3], &["--scene".to_string(), "zone1".to_string()]);
    for refused in [
        &[("scene", "zone9")][..],
        &[("scene", "Zone1")],
        &[("scene", "-rf")],
        &[("scene", "zone1 --x")],
        &[("scene", "zone1"), ("out", "elsewhere")],
        &[],
    ] {
        let e = plan(refused).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{refused:?}: {e:?}");
    }
    // An item with `{scene}` and no scenes is not armed: nothing runs.
    let mut unarmed = capture.clone();
    unarmed.scenes.clear();
    let items = [("alpha.capture", &unarmed)];
    let values: BTreeMap<String, String> = [("scene".to_string(), "zone1".to_string())].into();
    let run = t
        .run_item(
            &p,
            &harness(&p, &proof, &items),
            &call("alpha.capture", &values, Duration::from_secs(60)),
        )
        .expect("refused as data");
    assert!(matches!(run.end, ItemEnd::NotArmed(_)), "{run:?}");
}

#[test]
fn python_instrument_argv_is_isolated() {
    let w = world();
    // A stand-in interpreter on the PATH [proof] env sets, after a relative entry whose directory (the tree, when
    // the instrument runs) holds a lane's decoy: the relative entry is skipped.
    let bin = w.repo.scratch().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let exe = if cfg!(windows) { "python.exe" } else { "python3" };
    fs::write(bin.join(exe), "").unwrap();
    let path = std::env::join_paths([PathBuf::from("."), bin.clone()]).unwrap();
    let t = run_trees(&w, &[]);
    let mut proof = proof_with(&[INSTRUMENTS]);
    proof.env = vec![format!("PATH={}", path.to_string_lossy())];
    let input = "specialists/alpha/proof/data/levels.toml";
    let mut measure = armed(
        "tools/proof/measure.py",
        "--scene {scene} --data {input:0} --seed {seed} --out={out}",
    );
    measure.scenes = vec!["lookdev".into()];
    measure.inputs = vec![input.into()];
    let items = [("alpha.measure", &measure)];
    let p = prepared_at_main(
        &w,
        &t,
        &[
            ("tools/proof/measure.py", "print(1)\n"),
            (input, "level = 1\n"),
            (exe, "decoy\n"),
        ],
        &proof,
        &items,
    );
    let values: BTreeMap<String, String> = [("scene".to_string(), "lookdev".to_string())].into();
    let mut c = call("alpha.measure", &values, Duration::from_secs(60));
    c.seed = Some(7);

    let inv = t.stage_item(&p, &harness(&p, &proof, &items), &c).expect("plan");
    assert_eq!(inv.program, bin.join(exe));
    assert_eq!(
        inv.args,
        vec![
            "-I".to_string(),
            slash(&p.dir.join("tools/proof/measure.py")),
            "--scene".into(),
            "lookdev".into(),
            "--data".into(),
            slash(&p.dir.join(input)),
            "--seed".into(),
            "7".into(),
            format!("--out={}", slash(&inv.out)),
        ]
    );
    let get = |k: &str| inv.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    // The instrument's PATH keeps the absolute entries only.
    assert_eq!(get("PATH"), Some(bin.to_string_lossy().into_owned()));
    assert_eq!(get("CASTER_PROOF_OUT"), Some(slash(&inv.out)));
    // `{seed}` with no seed is the caller's error, never a value the runner invents.
    c.seed = None;
    let e = t.stage_item(&p, &harness(&p, &proof, &items), &c).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    // A [proof] env entry that is not KEY=VALUE.
    c.seed = Some(7);
    proof.env = vec!["NOEQUALS".into()];
    let e = t.stage_item(&p, &harness(&p, &proof, &items), &c).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{e:?}");
    // No interpreter on the proof PATH: nothing runs.
    proof.env = vec![format!("PATH={}", w.repo.scratch().join("empty").to_string_lossy())];
    c.seed = Some(7);
    let e = t.stage_item(&p, &harness(&p, &proof, &items), &c).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");
}

#[test]
fn instrument_with_unknown_extension_is_refused() {
    let w = world();
    let t = run_trees(&w, &[]);
    let proof = proof_with(&[INSTRUMENTS]);
    let cmd = armed("tools/proof/check.cmd", "{out}");
    let upper = armed("tools/proof/check.PY", "{out}");
    let bare = armed("tools/proof/check", "{out}");
    let items = [("alpha.cmd", &cmd), ("alpha.upper", &upper), ("alpha.bare", &bare)];
    let p = prepared_at_main(
        &w,
        &t,
        &[
            ("tools/proof/check.cmd", "exit 0\n"),
            ("tools/proof/check.PY", "print(1)\n"),
            ("tools/proof/check", "exit 0\n"),
        ],
        &proof,
        &items,
    );
    let h = harness(&p, &proof, &items);
    let none = BTreeMap::new();
    for name in ["alpha.cmd", "alpha.upper", "alpha.bare"] {
        let e = t
            .run_item(&p, &h, &call(name, &none, Duration::from_secs(60)))
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{name}: {e:?}");
    }
    assert!(!t.tmp_dir().join(STEP).join("alpha.cmd").exists());
}

#[test]
fn instrument_reached_through_a_link_is_refused() {
    let w = world();
    let t = run_trees(&w, &[]);
    let proof = proof_with(&[INSTRUMENTS]);
    let mut judge = armed("tools/proof/judge.sh", "--sheet {from}/sheet.png --out {out}");
    judge.from = "alpha.capture".into();
    let items = [("alpha.judge", &judge)];
    let p = prepared_at_main(
        &w,
        &t,
        &[(
            "tools/proof/judge.sh",
            "exit 0
",
        )],
        &proof,
        &items,
    );
    let h = harness(&p, &proof, &items);
    let none = BTreeMap::new();
    let artifacts = w.repo.scratch().join("artifacts");
    fs::create_dir_all(&artifacts).unwrap();

    let mut c = call("alpha.judge", &none, Duration::from_secs(60));
    c.from = Some(&artifacts);
    let inv = t.stage_item(&p, &h, &c).expect("stage");
    assert_eq!(
        inv.args[1..3],
        ["--sheet".to_string(), format!("{}/sheet.png", slash(&artifacts))]
    );
    // `{from}` must be an absolute real directory.
    let relative = Path::new("artifacts");
    c.from = Some(relative);
    assert_eq!(t.stage_item(&p, &h, &c).unwrap_err().code, ErrorCode::Usage);
    c.from = None;
    assert_eq!(t.stage_item(&p, &h, &c).unwrap_err().code, ErrorCode::Usage);

    // Lane code that ran before turns the instrument's directory into a link to its own copy: refused, not followed.
    let elsewhere = w.repo.scratch().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(
        elsewhere.join("judge.sh"),
        "echo lane
",
    )
    .unwrap();
    let tools = p.dir.join("tools").join("proof");
    fs::remove_dir_all(&tools).unwrap();
    if link_dir(&elsewhere, &tools) {
        c.from = Some(&artifacts);
        let e = t.stage_item(&p, &h, &c).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{e:?}");
        remove_link(&tools);
    }
}

#[test]
fn timed_out_instrument_tree_is_killed() {
    let w = world();
    let t = run_trees(&w, &[]);
    let proof = proof_with(&[INSTRUMENTS]);
    let slow = armed("tools/proof/slow.sh", "{out}");
    let items = [("alpha.slow", &slow)];
    // A grandchild that would write after the timeout, and a child that outlives it.
    let script = "( sleep 3; echo late > \"$1/late.txt\" ) &\nsleep 30\n";
    let p = prepared_at_main(&w, &t, &[("tools/proof/slow.sh", script)], &proof, &items);
    let none = BTreeMap::new();

    let started = Instant::now();
    let run = t
        .run_item(
            &p,
            &harness(&p, &proof, &items),
            &call("alpha.slow", &none, Duration::from_secs(1)),
        )
        .expect("runs");
    assert_eq!(run.end, ItemEnd::TimedOut, "{run:?}");
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
    let out = run.invocation.expect("it ran").out;
    std::thread::sleep(Duration::from_secs(5));
    assert!(
        !out.join("late.txt").exists(),
        "a process of the item's tree outlived its timeout"
    );
}

#[test]
fn fingerprint_records_each_command() {
    let w = world();
    let t = run_trees(&w, &[]);
    let mut proof = ProofSection::default();
    proof.fingerprint = vec![
        "git --version".into(),
        "caster-no-such-tool --version".into(),
        "git no-such-subcommand-xyz".into(),
    ];

    let f = t.fingerprint(STEP, &proof).expect("fingerprint");
    assert!(f.os.ends_with(std::env::consts::ARCH), "{}", f.os);
    let got: Vec<(&str, &str)> = f
        .commands
        .iter()
        .map(|l| (l.command.as_str(), l.output.as_str()))
        .collect();
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[0].0, "git --version");
    assert!(got[0].1.starts_with("git version "), "{got:?}");
    assert_eq!(got[1], ("caster-no-such-tool --version", "not found on the proof PATH"));
    assert!(got[2].1.starts_with("exit 1: "), "{got:?}");
    // It runs in its own scratch, never in a proof tree.
    assert!(t.tmp_dir().join(STEP).join(".fingerprint").join("1.log").is_file());
    // A program named by a relative path would be a file of some tree: refused.
    proof.fingerprint = vec!["./tools/gpu --version".into()];
    let e = t.fingerprint(STEP, &proof).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{e:?}");
}
