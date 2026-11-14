//! Shared support for the integration tests of the built `caster` binary (build plan §3 I2a, architecture §17).
//!
//! A [`World`] is a [`FixtureRepo`] (a real repository with a bare origin) plus the machine around it, all under
//! the fixture's scratch dir:
//!
//! | Dir | Role |
//! |---|---|
//! | `home/` | `HOME` and `USERPROFILE` of every spawned `caster` |
//! | `userconf/config.toml` | the user config (`CASTER_CONFIG`), with `ops.root` and `claude.home` below |
//! | `opsroot/` | the ops root; the project's ops dir is `opsroot/<project id>/` |
//! | `agent/` | the Claude Code home, empty: no credentials, no sessions |
//! | `appdata/`, `localdata/` | the platform data dirs, so nothing lands in the real ones |
//! | `exec/` | an executor's clone and home, outside every primary dir (architecture §12.2) |
//!
//! Every spawned `caster` starts from an empty environment (`env_clear`): the test runner's own variables, which
//! may hold agent markers, a session's entrypoint or a credential, never reach it. It gets the variables of
//! [`World::base_env`] and the hermetic git environment of `caster_op::fakes::git_test_env` (architecture §17).

#![allow(dead_code)]

use caster_testkit::FixtureRepo;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::OnceLock;

/// The project ID every world adopts.
pub const PROJECT: &str = "demo";

/// The verify command of every world: it needs no toolchain, only the repository's own README.
pub const VERIFY: &str = "test -f README.md";

/// The repository root, two levels above this crate.
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The `caster` binary under test.
pub fn caster_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_caster"))
}

/// A file of `crates/caster/tests/fixtures/`.
pub fn fixture(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// A path as text with forward slashes, the spelling caster writes into its JSON and the TOML files here use.
pub fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The result of one `caster` run.
#[derive(Debug)]
pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    fn from_output(out: Output) -> Self {
        Self {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    /// The one JSON document on stdout. Panics when stdout is not exactly one JSON value.
    pub fn json(&self) -> Value {
        one_json(&self.stdout).unwrap_or_else(|e| {
            panic!(
                "stdout is not exactly one JSON document ({e}); exit {}\nstdout: {}\nstderr: {}",
                self.code, self.stdout, self.stderr
            )
        })
    }
}

/// Parses `text` as exactly one JSON value, surrounding whitespace aside.
pub fn one_json(text: &str) -> Result<Value, String> {
    let mut it = serde_json::Deserializer::from_str(text).into_iter::<Value>();
    let first = match it.next() {
        Some(Ok(v)) => v,
        Some(Err(e)) => return Err(e.to_string()),
        None => return Err("empty".into()),
    };
    match it.next() {
        None => Ok(first),
        Some(_) => Err("more than one JSON document".into()),
    }
}

/// A fixture repository and the isolated machine around it.
pub struct World {
    pub repo: FixtureRepo,
    pub home: PathBuf,
    pub user_file: PathBuf,
    pub ops_root: PathBuf,
    pub agent_home: PathBuf,
    pub appdata: PathBuf,
    pub localdata: PathBuf,
    pub exec_clone: PathBuf,
    pub exec_home: PathBuf,
    /// TOML appended to the base user config.
    user_extra: String,
    /// Extra variables for every spawned `caster`.
    extra_env: Vec<(String, String)>,
}

impl World {
    /// The machine around `repo`, with a base user config.
    pub fn new(repo: FixtureRepo) -> Self {
        let s = repo.scratch().to_path_buf();
        let w = Self {
            home: s.join("home"),
            user_file: s.join("userconf").join("config.toml"),
            ops_root: s.join("opsroot"),
            agent_home: s.join("agent"),
            appdata: s.join("appdata"),
            localdata: s.join("localdata"),
            exec_clone: s.join("exec").join("clone"),
            exec_home: s.join("exec").join("home"),
            repo,
            user_extra: String::new(),
            extra_env: Vec::new(),
        };
        for d in [&w.home, &w.ops_root, &w.agent_home, &w.appdata, &w.localdata] {
            std::fs::create_dir_all(d).unwrap_or_else(|e| panic!("create {}: {e}", d.display()));
        }
        w.write_user_config();
        w
    }

    /// A world on `main` with a README committed and pushed, so the verify command passes from the start.
    pub fn with_readme() -> Self {
        let repo = FixtureRepo::new("main");
        repo.write("README.md", "# demo\n\nA fixture project.\n");
        repo.git(&["add", "--", "README.md"]);
        Self::new(repo.commit("Add the README", &[]).push())
    }

    /// The work tree of the main checkout.
    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// The scratch dir that holds everything.
    pub fn scratch(&self) -> &Path {
        self.repo.scratch()
    }

    /// The project's ops dir.
    pub fn ops(&self) -> PathBuf {
        self.ops_root.join(PROJECT)
    }

    /// Appends `toml` to the user config (an `[[executors]]` entry, say) and rewrites the file.
    pub fn user_config(&mut self, toml: &str) {
        self.user_extra.push_str(toml);
        self.write_user_config();
    }

    /// Adds a variable to every later `caster` spawn.
    pub fn set_env(&mut self, k: &str, v: &str) {
        self.extra_env.retain(|(name, _)| name != k);
        self.extra_env.push((k.to_string(), v.to_string()));
    }

    fn write_user_config(&self) {
        let text = format!(
            "schema = 1\n\n[claude]\nhome = '{}'\ncli = 'caster-test-no-claude'\n\n[ops]\nroot = '{}'\n\n\
             [quota]\nclaude = false\n{}",
            fwd(&self.agent_home),
            fwd(&self.ops_root),
            self.user_extra
        );
        let parent = self.user_file.parent().expect("the user config has a parent dir");
        std::fs::create_dir_all(parent).expect("create the user config dir");
        std::fs::write(&self.user_file, text).expect("write the user config");
    }

    /// The environment of every spawned `caster`: the system variables a Windows process needs, `PATH` (for
    /// git and sh), the isolated homes and data dirs, the user config, and the hermetic git environment.
    pub fn base_env(&self) -> Vec<(String, OsString)> {
        let mut env: Vec<(String, OsString)> = Vec::new();
        for k in PASSED {
            if let Some(v) = std::env::var_os(k) {
                env.push(((*k).to_string(), v));
            }
        }
        for (k, v) in self.repo.git_env().vars() {
            env.push((k.clone(), v.clone()));
        }
        let path = |p: &Path| p.as_os_str().to_os_string();
        env.push(("HOME".into(), path(&self.home)));
        env.push(("USERPROFILE".into(), path(&self.home)));
        env.push(("APPDATA".into(), path(&self.appdata)));
        env.push(("LOCALAPPDATA".into(), path(&self.localdata)));
        env.push(("XDG_CONFIG_HOME".into(), path(&self.appdata)));
        env.push(("XDG_DATA_HOME".into(), path(&self.localdata)));
        env.push(("CASTER_CONFIG".into(), path(&self.user_file)));
        env.push(("NO_COLOR".into(), "1".into()));
        for (k, v) in &self.extra_env {
            env.push((k.clone(), v.into()));
        }
        env
    }

    /// A `caster` command in `dir` with the world's environment and nothing else.
    pub fn cmd_with(&self, bin: &Path, dir: &Path) -> assert_cmd::Command {
        let mut cmd = assert_cmd::Command::new(bin);
        cmd.env_clear().current_dir(dir);
        for (k, v) in self.base_env() {
            cmd.env(k, v);
        }
        cmd
    }

    /// A `caster` command in `dir`.
    pub fn cmd(&self, dir: &Path) -> assert_cmd::Command {
        self.cmd_with(&caster_bin(), dir)
    }

    /// Runs `caster args…` in `dir`, with `vars` added.
    pub fn run_in(&self, dir: &Path, args: &[&str], vars: &[(&str, &str)]) -> Run {
        let mut cmd = self.cmd(dir);
        cmd.args(args);
        for (k, v) in vars {
            cmd.env(k, v);
        }
        Run::from_output(cmd.output().expect("caster spawns"))
    }

    /// Runs `caster args… --json` in `dir` and returns the envelope, checking that its exit code is the one the
    /// envelope implies (0 for ok, 10 for findings, the error's code otherwise).
    pub fn envelope_in(&self, dir: &Path, args: &[&str], vars: &[(&str, &str)]) -> (Value, i32) {
        let mut a: Vec<&str> = args.to_vec();
        a.push("--json");
        let run = self.run_in(dir, &a, vars);
        let env = run.json();
        assert_eq!(env["contract"], "caster/1", "caster {}: {}", args.join(" "), run.stdout);
        (env, run.code)
    }

    /// `caster args… --json` in `dir`; asserts `ok` and exit 0 and returns `data`.
    pub fn ok_in(&self, dir: &Path, args: &[&str], vars: &[(&str, &str)]) -> Value {
        let (env, code) = self.envelope_in(dir, args, vars);
        assert!(
            env["ok"] == true && code == 0,
            "caster {} failed (exit {code}): {env:#}",
            args.join(" ")
        );
        env["data"].clone()
    }

    /// `caster args… --json` at the main root; asserts `ok` and exit 0 and returns `data`.
    pub fn ok(&self, args: &[&str]) -> Value {
        self.ok_in(self.root(), args, &[])
    }

    /// `caster args… --json` at the main root; asserts a failure and returns the error and the exit code.
    pub fn fail(&self, args: &[&str]) -> (Value, i32) {
        let (env, code) = self.envelope_in(self.root(), args, &[]);
        assert!(env["ok"] == false, "caster {} succeeded: {env:#}", args.join(" "));
        (env["error"].clone(), code)
    }

    /// `caster hook <handler>` with `stdin`: exit 0 always; returns the answer (`Null` for an empty one).
    pub fn hook(&self, handler: &str, stdin: &str) -> Value {
        self.hook_with(handler, stdin, &[])
    }

    /// [`World::hook`] with extra variables in the hook's environment.
    pub fn hook_with(&self, handler: &str, stdin: &str, vars: &[(&str, &str)]) -> Value {
        let mut cmd = self.cmd(self.root());
        cmd.args(["hook", handler]).write_stdin(stdin.as_bytes().to_vec());
        for (k, v) in vars {
            cmd.env(k, v);
        }
        let run = Run::from_output(cmd.output().expect("caster hook spawns"));
        assert_eq!(run.code, 0, "hooks always exit 0: {run:?}");
        if run.stdout.trim().is_empty() {
            return Value::Null;
        }
        run.json()
    }

    /// The ledger's lines, parsed.
    pub fn ledger(&self) -> Vec<Value> {
        let path = self.ops().join("ledger.jsonl");
        std::fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("ledger line {l}: {e}")))
            .collect()
    }

    /// The ledger's `kind`s, in order.
    pub fn kinds(&self) -> Vec<String> {
        self.ledger()
            .iter()
            .map(|l| l["kind"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// Runs git in `dir` under the fixture's environment and identity; returns trimmed stdout. Panics on failure.
    pub fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let mut cmd = self.repo.git_command();
        cmd.current_dir(dir).args(args);
        let out = cmd.output().expect("git spawns");
        assert!(
            out.status.success(),
            "git {} failed: {}{}",
            args.join(" "),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Commits the staged changes in `dir` through the repository's hooks (no `--no-verify`).
    pub fn commit_in(&self, dir: &Path, message: &str) {
        self.git_in(dir, &["commit", "-q", "--cleanup=strip", "-m", message]);
    }

    /// Text with this world's scratch dir, in every spelling, replaced by `[scratch]`, and the separators of the
    /// paths below it written as `/`, so a golden reads the same on every OS.
    pub fn redact_paths(&self, text: &str) -> String {
        let redacted = redact_dir(text, self.scratch());
        static BELOW: OnceLock<Regex> = OnceLock::new();
        let below = BELOW.get_or_init(|| Regex::new(r#"\[scratch\][^"\s]*"#).expect("a valid regex"));
        below
            .replace_all(&redacted, |c: &regex::Captures| {
                c[0].replace("\\\\", "/").replace('\\', "/")
            })
            .into_owned()
    }
}

/// The process variables a spawned `caster` keeps: what Windows needs to start processes and find its system
/// files, the temp dirs, and `PATH` for git and sh. Nothing else of the runner's environment passes.
const PASSED: &[&str] = &[
    "PATH",
    "SYSTEMROOT",
    "SystemRoot",
    "WINDIR",
    "SYSTEMDRIVE",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "TMPDIR",
];

/// Replaces `dir` in `text`, as written natively, with forward slashes, and JSON-escaped, by `[scratch]`.
pub fn redact_dir(text: &str, dir: &Path) -> String {
    let native = dir.to_string_lossy().into_owned();
    let mut spellings = vec![native.replace('\\', "\\\\"), native.clone(), native.replace('\\', "/")];
    if let Ok(canon) = dunce_canonical(dir) {
        let c = canon.to_string_lossy().into_owned();
        spellings.push(c.replace('\\', "\\\\"));
        spellings.push(c.replace('\\', "/"));
        spellings.push(c);
    }
    let mut out = text.to_string();
    for s in spellings.iter().filter(|s| !s.is_empty()) {
        out = replace_ci(&out, s, "[scratch]");
    }
    out
}

/// The canonical path without the `\\?\` prefix Windows adds.
fn dunce_canonical(p: &Path) -> std::io::Result<PathBuf> {
    let c = p.canonicalize()?;
    let s = c.to_string_lossy();
    Ok(match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => c,
    })
}

/// Replaces `from` in `text` ignoring ASCII case (Windows paths compare that way).
fn replace_ci(text: &str, from: &str, to: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let needle = from.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(pos) = lower[i..].find(&needle) {
        out.push_str(&text[i..i + pos]);
        out.push_str(to);
        i += pos + needle.len();
    }
    out.push_str(&text[i..]);
    out
}

/// The redactions of every golden (architecture §17): timestamps, transaction IDs, SHAs and minute ages.
pub fn redact_volatile(text: &str) -> String {
    static RES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            (
                r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})?",
                "[ts]",
            ),
            (r"\b\d{8}-\d{6}-[0-9a-f]{6}\b", "[txn]"),
            (r"\b[0-9a-f]{64}\b", "[sha256]"),
            (r"\b[0-9a-f]{7,40}\b", "[sha]"),
            (r"\b\d{4}-\d{2}-\d{2}\b", "[date]"),
            (r#""(age_min|elapsed_ms|seconds)"(:\s*)[0-9.]+"#, "\"$1\"${2}0"),
        ]
        .into_iter()
        .map(|(re, to)| (Regex::new(re).expect("a valid redaction"), to))
        .collect()
    });
    let mut out = text.to_string();
    for (re, to) in res {
        out = re.replace_all(&out, *to).into_owned();
    }
    out
}

/// Fills `{name}` placeholders in a JSON template with JSON-escaped values.
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (k, v) in values {
        let escaped = serde_json::to_string(v).expect("a string serialises");
        let inner = &escaped[1..escaped.len() - 1];
        out = out.replace(&format!("{{{k}}}"), inner);
    }
    assert!(
        !Regex::new(r"\{[a-z_0-9]+\}").unwrap().is_match(&out),
        "an unfilled placeholder is left: {out}"
    );
    out
}

/// The directory of the `git` on `PATH`, for an executor's `path_extra`.
pub fn git_dir() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let exe = format!("git{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&path)
        .find(|d| d.join(&exe).is_file())
        .expect("git is on PATH")
}

/// A JSON value's keys, sorted, for compact assertions.
pub fn keys(v: &Value) -> Vec<String> {
    v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

/// The `kind` and `id` of each ledger line, as `kind id` (or `kind`).
pub fn kind_ids(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            let kind = l["kind"].as_str().unwrap_or_default();
            match l["id"].as_str() {
                Some(id) => format!("{kind} {id}"),
                None => kind.to_string(),
            }
        })
        .collect()
}

/// A map of the given pairs, for building inputs.
pub fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}
