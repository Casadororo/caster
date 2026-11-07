//! [`FixtureRepo`]: a real git repository with a bare origin, deterministic SHAs, and the subjects and trailers
//! of the default conventions (architecture §3.4, §17).

use caster_contracts::config::{CommitsSection, ProjectConfig};
use caster_op::fakes::{GitTestEnv, git_test_env};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The date of the first fixture commit, 2026-01-01T00:00:00Z, as Unix seconds. Every later commit is one
/// minute after the previous one, so commit order and SHAs are stable.
pub const FIXTURE_EPOCH: i64 = 1_767_225_600;

/// The `{executor}` written into merge subjects and the `Caster-Executor` trailer for an Agent lane.
pub const LANE_EXECUTOR: &str = "agent";

/// The fixed identity of every fixture commit.
const AUTHOR_NAME: &str = "caster test";
const AUTHOR_EMAIL: &str = "test@example.invalid";

/// The lane branch of `id`, in the default Agent-lane glob `worktree-agent-*` (architecture §3.4).
pub fn lane_branch(id: &str) -> String {
    format!("worktree-agent-{}", id.to_lowercase())
}

/// One lane: its branch, the integration commit it started from, and its head.
#[derive(Debug, Clone)]
struct Lane {
    branch: String,
    head: String,
}

/// A real git repository with a bare origin, a fixed author and fixed dates, built under
/// `caster_op::fakes::git_test_env`. Its subjects and trailers come from caster-core's default conventions.
///
/// The conventions and paths are those of the committed `caster.toml` ([`FixtureRepo::config`]), which start
/// as the defaults of `caster_contracts::config` (the values caster-core loads when a key is absent).
#[derive(Debug)]
pub struct FixtureRepo {
    _dir: Option<tempfile::TempDir>,
    scratch: PathBuf,
    root: PathBuf,
    origin: PathBuf,
    branch: String,
    env: GitTestEnv,
    commits: u32,
    config: ProjectConfig,
    lanes: BTreeMap<String, Lane>,
}

impl FixtureRepo {
    /// An empty repository on `branch`, with a bare origin. The branch holds one empty root commit, so lanes
    /// have a base; nothing is pushed yet.
    pub fn new(branch: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("caster-fixture")
            .tempdir()
            .expect("create a temporary dir for the fixture repository");
        let scratch = dir.path().to_path_buf();
        let root = scratch.join("work");
        let origin = scratch.join("origin.git");
        std::fs::create_dir_all(&root).expect("create the fixture work tree");
        std::fs::create_dir_all(&origin).expect("create the fixture origin");
        let env = git_test_env(&scratch);
        let mut config = ProjectConfig::default();
        config.git.integration_branch = branch.to_string();
        let mut repo = Self {
            _dir: Some(dir),
            scratch,
            root,
            origin,
            branch: branch.to_string(),
            env,
            commits: 0,
            config,
            lanes: BTreeMap::new(),
        };
        repo.git_in(&repo.origin.clone(), &["init", "-q", "--bare", "-b", branch]);
        repo.git(&["init", "-q", "-b", branch]);
        let origin = repo.origin.to_string_lossy().into_owned();
        repo.git(&["remote", "add", "origin", &origin]);
        repo.commit_message("Initial commit", &[], true);
        repo
    }

    /// The work tree.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The bare origin.
    pub fn origin(&self) -> &Path {
        &self.origin
    }

    /// The scratch dir that holds the work tree and the origin; it is also `HOME` for git.
    pub fn scratch(&self) -> &Path {
        &self.scratch
    }

    /// The integration branch.
    pub fn branch(&self) -> &str {
        &self.branch
    }

    /// The hermetic git environment every git call of this fixture runs under.
    pub fn git_env(&self) -> &GitTestEnv {
        &self.env
    }

    /// The configuration the fixture follows: the defaults, then the last [`FixtureRepo::config`].
    pub fn project_config(&self) -> &ProjectConfig {
        &self.config
    }

    /// Commits a `caster.toml`. The fixture then writes briefs, subjects and trailers by its `[paths]` and
    /// `[commits]`. Panics when the text is not a valid project config.
    pub fn config(mut self, toml: &str) -> Self {
        let mut config: ProjectConfig =
            toml::from_str(toml).unwrap_or_else(|e| panic!("the fixture caster.toml does not parse: {e}"));
        if config.git.integration_branch != self.branch {
            // The fixture's branch is the integration branch; a config naming another one would not match it.
            config.git.integration_branch = self.branch.clone();
        }
        self.write("caster.toml", toml);
        self.git(&["add", "--", "caster.toml"]);
        self.commit_message("Add caster.toml", &[], false);
        self.config = config;
        self
    }

    /// Commits a brief for `id` with the brief subject and trailers.
    pub fn brief(self, id: &str) -> Self {
        let text = brief_text(id);
        self.brief_with(id, &text)
    }

    /// Commits `text` as the brief for `id`, with the brief subject and trailers.
    pub fn brief_with(mut self, id: &str, text: &str) -> Self {
        let rel = format!("{}/{id}.md", self.config.paths.briefs.trim_end_matches('/'));
        self.write(&rel, text);
        self.git(&["add", "--", &rel]);
        let subject = fill(
            &self.commits_cfg().brief,
            &[("ids", id), ("id", id), ("summary", &format!("brief for {id}"))],
        );
        let trailers = [("Caster-Slice", id), ("Caster-Stage", "brief")];
        self.commit_message(&subject, &trailers, false);
        self
    }

    /// A lane branch for `id` with one lane commit writing `files` (path, content). The branch starts at the
    /// integration branch's head, and the work tree is back on the integration branch afterwards.
    pub fn lane(mut self, id: &str, files: &[(&str, &str)]) -> Self {
        let branch = lane_branch(id);
        let exists = self.lanes.contains_key(id);
        if exists {
            self.git(&["switch", "-q", &branch]);
        } else {
            self.git(&["switch", "-q", "-c", &branch]);
        }
        for (path, content) in files {
            self.write(path, content);
            self.git(&["add", "--", path]);
        }
        let subject = fill(
            &self.commits_cfg().lane,
            &[("id", id), ("ids", id), ("summary", &format!("lane work for {id}"))],
        );
        let trailers = [("Caster-Slice", id), ("Caster-Stage", "lane")];
        let head = self.commit_message(&subject, &trailers, files.is_empty());
        self.git(&["switch", "-q", &self.branch.clone()]);
        self.lanes.insert(id.to_string(), Lane { branch, head });
        self
    }

    /// Merges `id`'s lane into the integration branch with the merge subject and trailers: the lane's changes
    /// land as one commit (as `merge finish` does), whose `Caster-Source` is the lane head.
    pub fn merge(mut self, id: &str) -> Self {
        let lane = self
            .lanes
            .get(id)
            .cloned()
            .unwrap_or_else(|| panic!("no lane for {id}: call `.lane({id:?}, …)` before `.merge`"));
        self.git(&["merge", "-q", "--squash", &lane.branch]);
        let sha7 = &lane.head[..7];
        let subject = fill(
            &self.commits_cfg().merge,
            &[
                ("id", id),
                ("ids", id),
                ("executor", LANE_EXECUTOR),
                ("sha7", sha7),
                ("summary", &format!("merge {id}")),
            ],
        );
        let trailers = [
            ("Caster-Slice", id),
            ("Caster-Stage", "merge"),
            ("Caster-Source", lane.head.as_str()),
            ("Caster-Executor", LANE_EXECUTOR),
        ];
        self.commit_message(&subject, &trailers, true);
        self
    }

    /// A plan commit for `track` naming `ids`, with the plan subject and one `Caster-Plan` trailer per ID. It
    /// writes the plan file of `[paths] plan` with one `[[slice]]` entry per ID (architecture §6.6).
    pub fn plan(mut self, track: &str, ids: &[&str]) -> Self {
        let rel = self.config.paths.plan.clone();
        let mut text = String::new();
        for id in ids {
            text.push_str(&format!("[[slice]]\nid = \"{id}\"\ntitle = \"Fixture slice {id}\"\n\n"));
        }
        self.write(&rel, &text);
        self.git(&["add", "--", &rel]);
        let joined = ids.join(", ");
        let subject = fill(
            &self.commits_cfg().plan,
            &[
                ("track", track),
                ("ids", &joined),
                ("summary", &format!("plan {track}")),
            ],
        );
        let trailers: Vec<(&str, &str)> = ids.iter().map(|id| ("Caster-Plan", *id)).collect();
        self.commit_message(&subject, &trailers, false);
        self
    }

    /// An owner commit with the owner subject and `Caster-Stage: owner`, with no file change.
    pub fn owner(mut self, summary: &str) -> Self {
        let subject = fill(&self.commits_cfg().owner, &[("summary", summary)]);
        self.commit_message(&subject, &[("Caster-Stage", "owner")], true);
        self
    }

    /// Pushes the integration branch to the origin with an explicit refspec.
    pub fn push(self) -> Self {
        let refspec = format!("refs/heads/{0}:refs/heads/{0}", self.branch);
        self.git(&["push", "-q", "origin", &refspec]);
        self
    }

    /// An arbitrary commit, with no file change.
    pub fn commit(mut self, subject: &str, trailers: &[(&str, &str)]) -> Self {
        self.commit_message(subject, trailers, true);
        self
    }

    /// The full SHA of `rev`.
    pub fn sha(&self, rev: &str) -> String {
        self.git(&["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")])
    }

    /// The full SHA of the integration branch's head.
    pub fn head(&self) -> String {
        self.sha(&format!("refs/heads/{}", self.branch))
    }

    /// The head of `id`'s lane branch, when it has one.
    pub fn lane_head(&self, id: &str) -> Option<&str> {
        self.lanes.get(id).map(|l| l.head.as_str())
    }

    /// The subject of `rev`.
    pub fn subject(&self, rev: &str) -> String {
        self.git(&["log", "-1", "--format=%s", rev])
    }

    /// The trailers of `rev`, in order.
    pub fn trailers(&self, rev: &str) -> Vec<(String, String)> {
        let out = self.git(&["log", "-1", "--format=%(trailers:only,unfold)", rev]);
        out.lines()
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect()
    }

    /// Runs git in the work tree under the fixture's environment and returns trimmed stdout. Panics on failure.
    pub fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.root, args)
    }

    /// A `git` command for the work tree with the fixture's environment and identity applied, for callers that
    /// need the raw output or a failing status.
    pub fn git_command(&self) -> Command {
        let mut cmd = self.env.git(&self.root);
        self.identity(&mut cmd, self.commits);
        cmd
    }

    /// Writes a file in the work tree (creating its parents) without staging it.
    pub fn write(&self, rel: &str, content: &str) {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("create {}: {e}", parent.display()));
        }
        std::fs::write(&path, content).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    }

    fn commits_cfg(&self) -> &CommitsSection {
        &self.config.commits
    }

    fn identity(&self, cmd: &mut Command, n: u32) {
        let date = format!("@{} +0000", FIXTURE_EPOCH + i64::from(n) * 60);
        cmd.env("GIT_AUTHOR_NAME", AUTHOR_NAME)
            .env("GIT_AUTHOR_EMAIL", AUTHOR_EMAIL)
            .env("GIT_COMMITTER_NAME", AUTHOR_NAME)
            .env("GIT_COMMITTER_EMAIL", AUTHOR_EMAIL)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date);
    }

    fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let mut cmd = self.env.git(dir);
        self.identity(&mut cmd, self.commits);
        cmd.args(args);
        let out = cmd
            .output()
            .unwrap_or_else(|e| panic!("spawn git {}: {e}", args.join(" ")));
        assert!(
            out.status.success(),
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Commits the index with `subject` and `trailers` at the next fixed date; returns the new SHA.
    fn commit_message(&mut self, subject: &str, trailers: &[(&str, &str)], allow_empty: bool) -> String {
        let mut message = subject.to_string();
        if !trailers.is_empty() {
            message.push_str("\n\n");
            for (k, v) in trailers {
                message.push_str(&format!("{k}: {v}\n"));
            }
        }
        let mut cmd = self.env.git(&self.root);
        self.identity(&mut cmd, self.commits);
        cmd.args(["commit", "-q", "--no-verify", "--cleanup=strip", "-F", "-"]);
        if allow_empty {
            cmd.arg("--allow-empty");
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().expect("spawn git commit");
        child
            .stdin
            .take()
            .expect("git commit stdin")
            .write_all(message.as_bytes())
            .expect("write the commit message");
        let out = child.wait_with_output().expect("wait for git commit");
        assert!(
            out.status.success(),
            "git commit {subject:?} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        self.commits += 1;
        self.git(&["rev-parse", "HEAD"])
    }
}

/// Fills `{name}` placeholders of a subject template (architecture §3.4); `{date}` is the fixture epoch's day.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (k, v) in values {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out = out.replace("{date}", "2026-01-01");
    if let Some(track) = values.iter().find(|(k, _)| *k == "id").map(|(_, v)| *v) {
        out = out.replace("{track}", track.split('-').next().unwrap_or(track));
    }
    out
}

/// A complete brief for `id` in the format of architecture §6.6, with an acceptance block and every section.
pub fn brief_text(id: &str) -> String {
    let key = id.to_lowercase();
    format!(
        "# {id}: Fixture slice {id}\n\
         <!-- caster mode=FULL executor=claude effort=high -->\n\
         ## Goal\n\
         Add the fixture file for {id}.\n\
         ## Inputs\n\
         - `README.md`\n\
         ## Behaviours\n\
         - The fixture file exists and holds one line.\n\
         ## Code map\n\
         - `src/{key}.txt:1` - the fixture file\n\
         ## Acceptance\n\
         ```acceptance\n\
         run: git status --short\n\
         entry: tests/fixture.rs::fixture_{key_ident}\n\
         ```\n\
         ## Out of scope\n\
         Everything else.\n\
         ## Coordination\n\
         touches: src/{key}.txt\n\
         ## Stop rule\n\
         Stop when the acceptance passes.\n\
         ## Effort\n\
         One hour.\n",
        key_ident = key.replace(|c: char| !c.is_ascii_alphanumeric(), "_"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_repo_has_a_bare_origin_and_a_root_commit() {
        let repo = FixtureRepo::new("main");
        assert!(repo.root().join(".git").is_dir());
        assert_eq!(repo.git(&["rev-parse", "--is-bare-repository"]), "false");
        let bare = repo.git_in(repo.origin(), &["rev-parse", "--is-bare-repository"]);
        assert_eq!(bare, "true");
        assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]), "1");
        assert_eq!(repo.git(&["branch", "--show-current"]), "main");
    }

    #[test]
    fn fixture_repo_shas_are_deterministic() {
        let build = || {
            FixtureRepo::new("main")
                .config("[project]\nname = \"fixture\"\n")
                .brief("G1-S1")
                .lane("G1-S1", &[("src/g1-s1.txt", "one\n")])
                .merge("G1-S1")
                .commit("Plain commit", &[("Caster-Stage", "owner")])
        };
        let a = build();
        let b = build();
        assert_eq!(a.head(), b.head());
        assert_eq!(a.lane_head("G1-S1"), b.lane_head("G1-S1"));
        // Fixed dates: the first commit is at the epoch, one minute per commit after it.
        let first = a.git(&["log", "--reverse", "--format=%at %ct %an <%ae>", "HEAD"]);
        let line = first.lines().next().unwrap();
        assert_eq!(
            line,
            format!("{FIXTURE_EPOCH} {FIXTURE_EPOCH} caster test <test@example.invalid>")
        );
    }

    #[test]
    fn fixture_repo_writes_default_subjects_and_trailers() {
        let repo = FixtureRepo::new("main")
            .brief("G2-S3")
            .lane("G2-S3", &[("src/a.txt", "a\n")]);
        assert_eq!(repo.subject("HEAD"), "Brief G2-S3: brief for G2-S3");
        assert_eq!(
            repo.trailers("HEAD"),
            vec![
                ("Caster-Slice".to_string(), "G2-S3".to_string()),
                ("Caster-Stage".to_string(), "brief".to_string())
            ]
        );
        assert!(repo.root().join("docs/process/briefs/G2-S3.md").is_file());
        let lane = repo.lane_head("G2-S3").unwrap().to_string();
        assert_eq!(repo.subject(&lane), "G2-S3: lane work for G2-S3");
        assert_eq!(
            repo.trailers(&lane)[1],
            ("Caster-Stage".to_string(), "lane".to_string())
        );
        // The work tree is back on the integration branch, without the lane's file.
        assert_eq!(repo.git(&["branch", "--show-current"]), "main");
        assert!(!repo.root().join("src/a.txt").exists());

        let repo = repo.merge("G2-S3");
        let sha7 = &lane[..7];
        assert_eq!(
            repo.subject("HEAD"),
            format!("G2-S3 merged (agent {sha7}): merge G2-S3")
        );
        let t = repo.trailers("HEAD");
        assert!(t.contains(&("Caster-Stage".to_string(), "merge".to_string())));
        assert!(t.contains(&("Caster-Source".to_string(), lane.clone())));
        assert!(t.contains(&("Caster-Executor".to_string(), "agent".to_string())));
        assert_eq!(std::fs::read_to_string(repo.root().join("src/a.txt")).unwrap(), "a\n");
        assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]), "3");
    }

    #[test]
    fn fixture_repo_follows_the_committed_config() {
        let repo = FixtureRepo::new("trunk")
            .config("[paths]\nbriefs = \"process/b\"\n[commits]\nbrief = \"Briefing {ids} - {summary}\"\n")
            .brief("D1");
        assert!(repo.root().join("process/b/D1.md").is_file());
        assert_eq!(repo.subject("HEAD"), "Briefing D1 - brief for D1");
        assert_eq!(repo.project_config().git.integration_branch, "trunk");
        assert_eq!(
            repo.git(&["show", "HEAD~1:caster.toml"]).lines().next(),
            Some("[paths]")
        );
    }

    #[test]
    fn fixture_repo_push_reaches_the_origin() {
        let repo = FixtureRepo::new("main").commit("One", &[]).push();
        let remote = repo.git_in(repo.origin(), &["rev-parse", "refs/heads/main"]);
        assert_eq!(remote, repo.head());
    }

    #[test]
    fn fixture_brief_has_every_section() {
        let text = brief_text("G1-S2");
        for heading in [
            "## Goal",
            "## Inputs",
            "## Behaviours",
            "## Code map",
            "## Acceptance",
            "## Out of scope",
            "## Coordination",
            "## Stop rule",
            "## Effort",
        ] {
            assert!(text.contains(heading), "{heading}");
        }
        assert!(text.starts_with("# G1-S2: "));
        assert!(text.contains("entry: tests/fixture.rs::fixture_g1_s2\n"));
    }

    /// The default subject templates compiled into parse regexes as architecture §3.4 describes (each
    /// placeholder a capture, `{ids}` a list), tried in an order where no broader template shadows a narrower
    /// one. caster-core owns the production compiler; this mirror keeps the fixture honest within its own wave,
    /// and the integration tests check the two against each other.
    fn classify(subject: &str) -> Option<&'static str> {
        let c = CommitsSection::default();
        let id = "[A-Za-z][A-Za-z0-9]*(?:-[A-Za-z0-9]+)*";
        let compile = |t: &str| {
            let mut re = regex::escape(t);
            for (ph, cap) in [
                ("{ids}", format!("{id}(?:, {id})*")),
                ("{id}", id.to_string()),
                ("{summary}", ".+".to_string()),
                ("{executor}", "[a-z][a-z0-9_-]*".to_string()),
                ("{sha7}", "[0-9a-f]{7,40}".to_string()),
                ("{date}", "[0-9]{4}-[0-9]{2}-[0-9]{2}".to_string()),
                ("{track}", "[A-Za-z0-9]+".to_string()),
            ] {
                re = re.replace(&regex::escape(ph), &format!("(?:{cap})"));
            }
            regex::Regex::new(&format!("^{re}$")).unwrap()
        };
        [
            ("merge", c.merge.as_str()),
            ("brief", c.brief.as_str()),
            ("plan", c.plan.as_str()),
            ("owner", c.owner.as_str()),
            ("lane", c.lane.as_str()),
        ]
        .into_iter()
        .find(|(_, t)| compile(t).is_match(subject))
        .map(|(kind, _)| kind)
    }

    #[test]
    fn fixture_subjects_and_trailers_classify_back_to_their_kind() {
        let repo = FixtureRepo::new("main")
            .plan("G7", &["G7-S1", "G7-S2"])
            .brief("G7-S1")
            .lane("G7-S1", &[("src/g7.txt", "g7\n")])
            .merge("G7-S1")
            .owner("sign off milestone");
        let lane = repo.lane_head("G7-S1").unwrap().to_string();
        let cases = [
            ("HEAD~3", "plan"),
            ("HEAD~2", "brief"),
            (lane.as_str(), "lane"),
            ("HEAD~1", "merge"),
            ("HEAD", "owner"),
        ];
        for (rev, kind) in cases {
            let subject = repo.subject(rev);
            assert_eq!(classify(&subject), Some(kind), "{rev}: {subject}");
            let trailers = repo.trailers(rev);
            match kind {
                "plan" => assert_eq!(
                    trailers,
                    vec![
                        ("Caster-Plan".to_string(), "G7-S1".to_string()),
                        ("Caster-Plan".to_string(), "G7-S2".to_string())
                    ]
                ),
                _ => assert!(
                    trailers.contains(&("Caster-Stage".to_string(), kind.to_string())),
                    "{rev}: {trailers:?}"
                ),
            }
        }
        assert_eq!(repo.subject("HEAD~3"), "Plan G7: plan G7");
        assert_eq!(repo.subject("HEAD"), "Owner 2026-01-01: sign off milestone");
        let plan = std::fs::read_to_string(repo.root().join("docs/process/plan.toml")).unwrap();
        let parsed: toml::Table = toml::from_str(&plan).unwrap();
        assert_eq!(parsed["slice"].as_array().unwrap().len(), 2);
        assert_eq!(classify("Unrelated subject"), None);
    }

    #[test]
    fn fixture_fill_replaces_every_placeholder() {
        let s = fill(
            "Plan {track} on {date}: {summary}",
            &[("id", "G4-S1"), ("summary", "plan it")],
        );
        assert_eq!(s, "Plan G4 on 2026-01-01: plan it");
    }
}
