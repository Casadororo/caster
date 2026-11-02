//! Temporary git repositories for the xtask tests.
//!
//! Every git spawn runs under the hermetic environment of architecture §17 (an empty global config, no system
//! config, an empty template dir, `LC_ALL=C`, `core.autocrlf=false`, `commit.gpgsign=false`,
//! `init.defaultBranch=main`), so the developer's own git config changes no result. It mirrors
//! `caster_op::fakes::git_test_env`, which does not exist yet when these tests are written (slice B0b).

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

pub struct Repo {
    _tmp: TempDir,
    pub root: PathBuf,
    scratch: PathBuf,
}

impl Repo {
    pub fn new() -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("xtask-test")
            .tempdir()
            .expect("temp dir");
        let root = tmp.path().join("repo");
        let scratch = tmp.path().join("scratch");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(scratch.join("template")).unwrap();
        std::fs::write(scratch.join("empty.gitconfig"), "").unwrap();
        let repo = Self {
            _tmp: tmp,
            root,
            scratch,
        };
        repo.git_ok(&["init", "-q"]);
        repo
    }

    /// A file outside the repository, for hash lists and term files.
    pub fn scratch_file(&self, name: &str, text: &str) -> PathBuf {
        let p = self.scratch.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    pub fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    /// Applies the hermetic environment to any command that may spawn git.
    pub fn hermetic(&self, cmd: &mut Command) {
        cmd.current_dir(&self.root)
            .env("GIT_CONFIG_GLOBAL", self.scratch.join("empty.gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TEMPLATE_DIR", self.scratch.join("template"))
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_COUNT", "3")
            .env("GIT_CONFIG_KEY_0", "core.autocrlf")
            .env("GIT_CONFIG_VALUE_0", "false")
            .env("GIT_CONFIG_KEY_1", "commit.gpgsign")
            .env("GIT_CONFIG_VALUE_1", "false")
            .env("GIT_CONFIG_KEY_2", "init.defaultBranch")
            .env("GIT_CONFIG_VALUE_2", "main")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("CASTER_GENERICITY_TERMS");
    }

    pub fn git(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new("git");
        self.hermetic(&mut cmd);
        cmd.args(args).output().expect("git runs")
    }

    pub fn git_ok(&self, args: &[&str]) -> String {
        let out = self.git(args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    pub fn path(&self) -> &Path {
        &self.root
    }
}

/// A SHA-256 hash list holding one term.
pub fn hash_list(term: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{}\n", hex::encode(Sha256::digest(term.as_bytes())))
}

/// The first 8 hex digits of a term's hash, as a hit reports it.
pub fn hash_prefix(term: &str) -> String {
    hash_list(term)[..8].to_string()
}
