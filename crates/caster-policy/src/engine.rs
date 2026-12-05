//! The rule engine behind [`crate::check_bash`] and [`crate::check_path`].
//!
//! A [`View`] reduces a spec to the actor, the roots in comparison-key form, the pattern sets and the deny lists.
//! A command is lexed once; each segment then goes through the rules in a fixed order (environment, owner and
//! denied commands, git, background, reviewer allowlist, context guard, project rules, written paths, read paths),
//! and the first deny wins. An ask (the context guard in `warn` mode) is returned only when nothing denies.

use crate::git::{self, GitArg, GitCall, GitGlobal};
use crate::lex::Sep;
use crate::lex::{self, Def, Dialect, Fresh, Seg, Word, command_name};
use crate::paths::{self, ExemptSet, PatternSet, Reach, inside, key, key_str};
use crate::{Access, Actor, BashRule, CommandMatch, FailMode, GlobalFlag, GuardMode, PolicySpec, Shell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// A rule a check can report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    Git01,
    Git02,
    Git03,
    Git04,
    Lane04,
    Path01,
    /// The command name is computed at run time.
    Dynamic,
    /// The command cannot be parsed.
    Parse,

    Own01,

    Claude01,

    Ctx01,

    Lane01,

    Lane02,

    Path02,

    Path03,

    Rev01,

    Rev02,

    Proj,
}

/// The rule ID a check reports for a command it cannot parse (with `FailMode::Closed`).
pub const RULE_UNPARSABLE: &str = "PARSE";
/// The rule ID a check reports for a command whose name is only known when it runs.
pub const RULE_DYNAMIC: &str = "DYNAMIC";

impl Rule {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Rule::Git01 => "R-GIT-01",
            Rule::Git02 => "R-GIT-02",
            Rule::Git03 => "R-GIT-03",
            Rule::Git04 => "R-GIT-04",
            Rule::Lane04 => "R-LANE-04",
            Rule::Path01 => "R-PATH-01",
            Rule::Dynamic => RULE_DYNAMIC,
            Rule::Parse => RULE_UNPARSABLE,

            Rule::Own01 => "R-OWN-01",

            Rule::Claude01 => "R-CLAUDE-01",

            Rule::Ctx01 => "R-CTX-01",

            Rule::Lane01 => "R-LANE-01",

            Rule::Lane02 => "R-LANE-02",

            Rule::Path02 => "R-PATH-02",

            Rule::Path03 => "R-PATH-03",

            Rule::Rev01 => "R-REV-01",

            Rule::Rev02 => "R-REV-02",

            Rule::Proj => "R-PROJ-*",
        }
    }
}

/// What a rule found; the texts are built from it.
#[derive(Debug, Clone, PartialEq, Eq)]

pub(crate) enum What {
    Unparsable,
    Dynamic,
    Ambiguous(String),
    RawPush(String),
    NoVerify,
    NoVerifyShort,
    HooksPathOverride,
    ConfigEnv,
    ConfigInclude,
    ExecPath,
    HooksPathConfig,
    GitEnv(String),
    Rewrite(String, String),
    /// A git command that writes or swaps a replace ref (R-GIT-03, E3).
    ReplaceRef(String),
    CheckoutProtected(String),
    Worktree(String),
    CleanOutsideScratch,
    ConfigWrite,
    Owner(String),
    /// A `caster` command that records a review or decides a finding, run by an agent that may not (R-LANE-02, E3).
    ReviewWrite(String),
    /// A `caster` command that stages, finishes or aborts a merge, run by an engine step role (R-LANE-02, E3).
    MergeWrite(String),
    /// A launch of the desktop app, described (R-OWN-01).
    AppLaunch(String),
    /// A script run whose file the reader found but could not read in full, so R-OWN-01 cannot clear it.
    AppScriptUnread(String),
    DeniedCommand(String),
    Background,
    BackgroundOp,
    Detached(String),
    BulkDiff(String),
    LogRead(String),
    Secret(String),
    OpsWrite(String),
    Outside(String, &'static str),
    Protected(String),
    /// A protected path the charter exemption names, written in a shape it does not lift R-LANE-04 from (not the
    /// command's first segment, a cwd or key that may not be the path written): specialists §9.3. True for a tool's
    /// write, whose only such shape is a key that may not be the path written.
    ProtectedShape(String, bool),
    Decisions(String),
    ReviewRead(String),
    NotAllowed(String),
    NetMember,
    ReviewerEnv(String),
    ScratchOnly(String),
    ReviewerWrite,
    Project(String, String),
    NotLiteral(String),
    /// A write target whose key may not be what the shell writes through it, and why.
    Unprovable(String, &'static str),
    /// A write after the command's cwd stopped being known, and why it did.
    CwdUnknown(String, &'static str),
    /// A reviewer's command of an allowlisted CLI whose op is not known: the word the reading stopped at before the
    /// op's words were all read, and why (R-REV-01).
    CliUnread(String, &'static str),
    /// An allowlisted command that may not run the program it names, and why: a program named by a path, looked up
    /// in the current directory, run by a runner or from a scratch dir, or pointed at one (R-REV-01).
    ByName(String, &'static str),
    /// An allowlisted command run after the cwd stopped being known, and why it did (R-REV-01).
    ReviewerCwd(String, &'static str),
    /// A word of a command that may still be an owner command, which the shell may turn into other or several words
    /// (R-OWN-01).
    OwnerUnread(String),
    /// sh arithmetic that may evaluate data, which runs any command substitution the data holds (SEC.c).
    Arith(String),
    /// A writing tool that runs a command only known when it runs, and why (SEC.c).
    ToolRuns(String, &'static str),
    /// A command that sets or removes a variable marking the agent's environment, as written (R-OWN-01, SEC.c2).
    MarkerEdit(String),
    /// A wrapper that starts a program without the agent's marker, which a strict agent never runs whatever the
    /// program (R-OWN-01, SEC.c2).
    MarkerDrop(String),
    /// A wrapper (another environment, a console of its own, or one whose input or applet this check does not read)
    /// and the word of what it runs that names caster or an owner command, or is only known when it runs (R-OWN-01,
    /// SEC.c2).
    OwnerWrapped(String, String),
    /// An alias or function named like an owner command's program, or whose value names one or is computed, and why
    /// (R-OWN-01, SEC.c2).
    OwnerDef(String, &'static str),
    /// An alias, or a function given as text, which makes a later command name run another command (DYNAMIC, SEC.c2).
    Defines(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    pub rule: Rule,
    pub what: What,
}

fn hit(rule: Rule, what: What) -> Hit {
    Hit { rule, what }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Out {
    Allow,
    Deny(Hit),
    Ask(Hit),
}

/// The actor, normalized for the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]

pub(crate) enum Kind {
    Interactive,
    Orchestrator,
    Lane,
    Fixer,
    Reviewer,
    BriefWriter,
    Merger,
    Scribe,
    Digest,
    Subagent,
}

impl Kind {
    fn of(actor: Actor) -> Kind {
        match actor {
            Actor::Interactive => Kind::Interactive,
            Actor::Orchestrator => Kind::Orchestrator,
            Actor::Lane => Kind::Lane,
            Actor::Fixer => Kind::Fixer,
            Actor::Reviewer => Kind::Reviewer,
            Actor::BriefWriter => Kind::BriefWriter,
            Actor::Merger => Kind::Merger,
            Actor::Scribe => Kind::Scribe,
            Actor::Digest => Kind::Digest,
            Actor::Subagent => Kind::Subagent,
        }
    }

    /// Every subagent role (R-GIT-04, R-LANE-01, the dynamic-command denial).
    fn subagent(self) -> bool {
        matches!(
            self,
            Kind::Lane
                | Kind::Fixer
                | Kind::Reviewer
                | Kind::BriefWriter
                | Kind::Merger
                | Kind::Scribe
                | Kind::Digest
                | Kind::Subagent
        )
    }

    /// Subagents: a command no rule can read is refused.
    fn strict(self) -> bool {
        self.subagent()
    }

    /// The roles that may not change protected paths (R-LANE-04).
    fn guards_protected(self) -> bool {
        matches!(self, Kind::Lane | Kind::Fixer | Kind::Subagent)
    }

    fn reviewer(self) -> bool {
        matches!(self, Kind::Reviewer | Kind::Digest)
    }
}

/// Where a command runs: the facts the frozen `check_bash` cannot take as arguments.
pub(crate) struct At<'a> {
    pub cwd: PathBuf,
    pub branch: Option<String>,
    pub canon: &'a dyn Fn(&Path) -> Option<PathBuf>,
    /// Reads a script file a command runs (`BashContext::read_script`); `None`: scripts are not read. Only the
    /// primary side's desktop-app check reads scripts.
    pub read: Option<Reader<'a>>,
}

/// A caller's script reader: the text-only form (`BashContext::read_script`) or the form that also reports a
/// file it could not read in full (`BashContext::read_script_file`).
#[derive(Clone, Copy)]

pub(crate) enum Reader<'a> {
    Text(crate::ReadScript<'a>),
    File(crate::ReadScriptFile<'a>),
}

/// A spec reduced to what the rules compare against.
pub(crate) struct View<'a> {
    pub kind: Kind,
    integration: String,
    protected_branches: Vec<String>,
    hooks_path: String,
    home: Option<PathBuf>,
    repo: Option<String>,
    repo_path: Option<PathBuf>,
    worktree: Option<String>,
    integ: Option<String>,
    roots: Vec<String>,

    briefs: Option<String>,

    reviews: Vec<String>,

    decisions: Vec<String>,
    ops: Option<String>,
    git_caster: Option<String>,
    secret: Arc<PatternSet>,
    protected: Arc<PatternSet>,
    /// `protected_exempt`: the protected paths a lane or fixer may change after all.
    exempt: Arc<ExemptSet>,
    denied: &'a [CommandMatch],
    fail: FailMode,
    owner: &'a [Vec<String>],
    tests: Vec<TestSeg>,
    deny_bash: &'a [BashRule],
    ctx_guard: GuardMode,
    read_commands: &'a [Vec<String>],
    withheld_commands: &'a [Vec<String>],
    global_flags: &'a [GlobalFlag],
    marker_vars: &'a [String],
}

fn opt_key(p: &Option<PathBuf>) -> Option<String> {
    p.as_ref().filter(|p| !p.as_os_str().is_empty()).map(|p| key(p))
}

/// A root-relative path (`docs/process/reviews`) placed under every root, so the copy in a lane worktree is
/// covered as well as the one in the main checkout.
fn under_roots(path: Option<&String>, anchors: &[&String], roots: &[String]) -> Vec<String> {
    let Some(path) = path else { return Vec::new() };
    let mut out = vec![path.clone()];
    for anchor in anchors {
        if let Some(rel) = paths::relative(path, anchor)
            && !rel.is_empty()
        {
            for root in roots {
                let candidate = format!("{}/{}", root.trim_end_matches('/'), rel);
                if !out.contains(&candidate) {
                    out.push(candidate);
                }
            }
        }
    }
    out
}

impl<'a> View<'a> {
    pub(crate) fn from_policy(p: &'a PolicySpec) -> View<'a> {
        let home = p.roots.home.clone().filter(|h| !h.as_os_str().is_empty());
        let repo_path = (!p.roots.repo.as_os_str().is_empty()).then(|| p.roots.repo.clone());
        let repo = repo_path.as_ref().map(|r| key(r));
        let worktree = opt_key(&p.roots.worktree);
        let integ = opt_key(&p.roots.integration);
        let mut roots: Vec<String> = Vec::new();
        for r in [&worktree, &integ, &repo].into_iter().flatten() {
            if !roots.contains(r) {
                roots.push(r.clone());
            }
        }
        let anchors: Vec<String> = [&repo, &integ].into_iter().flatten().cloned().collect();
        let anchors: Vec<&String> = anchors.iter().collect();
        // `paths.status` is also named by `protected_paths`; the root keeps it covered when that list is edited.
        let status = under_roots(opt_key(&p.roots.status).as_ref(), &anchors, &roots);
        let (protected, secret, exempt) = compiled_sets(p, home.as_deref(), &roots, &status);
        View {
            kind: Kind::of(p.actor),
            integration: p.integration.clone(),
            protected_branches: p.protected.clone(),
            hooks_path: p.hooks_path.clone(),
            home,
            repo,
            repo_path,
            worktree,
            integ,
            briefs: opt_key(&p.roots.briefs),
            reviews: under_roots(opt_key(&p.roots.reviews).as_ref(), &anchors, &roots),
            decisions: under_roots(opt_key(&p.roots.decisions).as_ref(), &anchors, &roots),
            ops: opt_key(&p.roots.ops),
            git_caster: opt_key(&p.roots.git_common).map(|g| format!("{g}/caster")),
            roots,
            secret,
            protected,
            exempt,
            denied: &p.denied_commands,
            fail: p.fail,
            owner: &p.owner_commands,
            tests: test_segments(&p.test_commands),
            deny_bash: &p.deny_bash,
            ctx_guard: p.orchestrator_guard,
            read_commands: &p.read_commands,
            withheld_commands: &p.withheld_commands,
            global_flags: &p.global_flags,
            marker_vars: &p.marker_vars,
        }
    }

    pub(crate) fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// The directory a command runs in when the caller does not say: the lane worktree, the integration
    /// worktree for the merger, else the main root.
    pub(crate) fn default_cwd(&self) -> PathBuf {
        if self.kind == Kind::Merger
            && let Some(i) = &self.integ
        {
            return PathBuf::from(i);
        }
        let in_lane = matches!(
            self.kind,
            Kind::Lane | Kind::Fixer | Kind::Subagent | Kind::Reviewer | Kind::Digest
        );
        let lane = self.worktree.as_ref().map(PathBuf::from);
        let main = self.repo_path.clone();
        let (first, second) = if in_lane { (lane, main) } else { (main, lane) };
        first.or(second).unwrap_or_else(|| PathBuf::from("/"))
    }

    fn protected_branch(&self, branch: &str) -> bool {
        let b = branch.trim();
        let b = b
            .strip_prefix("refs/heads/")
            .or_else(|| b.strip_prefix("heads/"))
            .unwrap_or(b);
        if b.is_empty() {
            return false;
        }
        self.protected_branches.iter().any(|pat| {
            if pat == b {
                return true;
            }
            globset::GlobBuilder::new(pat)
                .literal_separator(false)
                .case_insensitive(true)
                .build()
                .map(|g| g.compile_matcher().is_match(b))
                .unwrap_or(false)
        }) || (cfg!(windows) && self.protected_branches.iter().any(|p| p.eq_ignore_ascii_case(b)))
    }

    /// The branch checked out in `dir` (a key), as far as the check can tell without reading the repository.
    fn branch_in(&self, dir: &str, at: &At, initial: bool) -> Option<String> {
        if initial && at.branch.is_some() {
            return at.branch.clone();
        }
        if let Some(w) = &self.worktree
            && inside(dir, w)
        {
            return None;
        }
        let in_main = [&self.integ, &self.repo].into_iter().flatten().any(|r| inside(dir, r));
        (in_main || initial).then(|| self.integration.clone())
    }

    fn ambiguous_denied(&self) -> bool {
        !(matches!(self.kind, Kind::Orchestrator | Kind::Interactive) && self.fail == FailMode::Open)
    }

    fn fail(&self) -> Out {
        match self.fail {
            FailMode::Open => Out::Allow,
            _ => Out::Deny(hit(Rule::Parse, What::Unparsable)),
        }
    }

    // ---- commands ---------------------------------------------------------------------------------------------

    pub(crate) fn command(&self, command: &str, shell: Shell, background: bool, at: &At) -> Out {
        if background && self.kind.subagent() {
            return Out::Deny(hit(Rule::Lane01, What::Background));
        }
        let mut st = St::new(at.cwd.clone());
        self.command_in(command, shell, at, &mut st)
    }

    fn command_in(&self, command: &str, shell: Shell, at: &At, st: &mut St) -> Out {
        st.inexact |= inexact_text(command);
        let segs = match lex::lex(command, shell) {
            Ok(s) => s,
            Err(_) => return self.fail(),
        };
        let dotnet = dotnet_env_assignments(command);
        if let Some(name) = dotnet.iter().flatten().find(|n| git_env_denied(n, "1")) {
            return Out::Deny(hit(Rule::Git02, What::GitEnv(name.clone())));
        }
        // SEC.c2: setting or removing a marker variable of this process, or one whose name is computed.
        if self.kind != Kind::Interactive
            && let Some(name) = dotnet.into_iter().find(|n| n.as_deref().is_none_or(|n| self.marker(n)))
        {
            let name = name.unwrap_or_else(|| "...".into());
            return Out::Deny(hit(
                Rule::Own01,
                What::MarkerEdit(format!("[Environment]::SetEnvironmentVariable('{name}')")),
            ));
        }
        if self.kind != Kind::Interactive
            && let Some(what) = pwsh_marker_code(command, &segs)
        {
            return Out::Deny(hit(Rule::Own01, what));
        }
        let mut ask = None;
        for i in 0..segs.len() {
            match self.segment(&segs, i, st, at) {
                Out::Allow => {}
                Out::Deny(h) => return Out::Deny(h),
                Out::Ask(h) => {
                    ask.get_or_insert(h);
                }
            }
        }
        ask.map_or(Out::Allow, Out::Ask)
    }

    fn segment(&self, segs: &[Seg], i: usize, st: &mut St, at: &At) -> Out {
        st.segments += 1;
        let seg = &segs[i];
        // Arithmetic that may evaluate data runs what the data holds (SEC.c): a computed command, as `eval "$x"` is.
        if let Some(text) = &seg.arith {
            if self.kind.strict() {
                return Out::Deny(hit(Rule::Dynamic, What::Arith(text.clone())));
            }
            return Out::Allow;
        }
        // `set -x` (here or in a bash that inherits it) expands `PS4` as a prompt before each command it traces, and
        // a `$(cmd)` there runs `cmd`.
        if self.kind.strict()
            && let Some((k, v)) = seg.env.iter().find(|(k, v)| k == "PS4" && v.contains(['$', '`']))
        {
            return Out::Deny(hit(Rule::Dynamic, What::Arith(format!("{k}={v}"))));
        }
        if seg.funcdef {
            st.lose_cwd(CWD_FUNCTION);
        }
        for (k, v) in &seg.env {
            if git_env_denied(k, v) {
                return Out::Deny(hit(Rule::Git02, What::GitEnv(k.clone())));
            }
        }
        if seg.chdir.is_some() {
            st.inexact = true;
        }
        let cwd = match &seg.chdir {
            Some(w) => match self.literal(w) {
                Some(t) => self.abs(&t, &st.cwd, at),
                None => {
                    if self.kind.strict() {
                        return Out::Deny(hit(Rule::Dynamic, What::NotLiteral(w.text.clone())));
                    }
                    st.cwd.clone()
                }
            },
            None => st.cwd.clone(),
        };

        if self.kind != Kind::Interactive
            && let Some(what) = self.app_launch(seg, &cwd, at)
        {
            return Out::Deny(hit(Rule::Own01, what));
        }
        // SEC.c2: an alias or a function from text makes a later command name run another command.
        if let Some(h) = self.definition(seg) {
            return Out::Deny(h);
        }
        // SEC.c2: the agent's marker is the environment's; an agent leaves it as it is. A segment with no words (an
        // assignment) is refused here; one with words after the rules that name its command.
        let edit = (self.kind != Kind::Interactive)
            .then(|| self.marker_edit(seg))
            .flatten();
        if seg.words.is_empty()
            && let Some(e) = &edit
        {
            return Out::Deny(hit(Rule::Own01, What::MarkerEdit(e.clone())));
        }

        if seg.net_member && self.kind.reviewer() {
            return Out::Deny(hit(Rule::Rev01, What::NetMember));
        }
        if seg.words.is_empty() {
            return self.redirects(seg, &cwd, st, at);
        }
        if seg.dynamic {
            if self.kind.strict() {
                return Out::Deny(hit(Rule::Dynamic, What::Dynamic));
            }
            // A computed command in another environment or console may be caster or an owner command (SEC.c2).
            if self.kind != Kind::Interactive
                && let Some(form) = self.fresh_form(seg)
            {
                return Out::Deny(hit(Rule::Own01, What::OwnerWrapped(form, seg.words[0].text.clone())));
            }
            return self.redirects(seg, &cwd, st, at);
        }
        let argv = seg.argv();
        let name = command_name(&argv[0]);
        let mut ask: Option<Hit> = None;
        macro_rules! take {
            ($out:expr) => {
                match $out {
                    Out::Allow => {}
                    Out::Deny(h) => return Out::Deny(h),
                    Out::Ask(h) => {
                        ask.get_or_insert(h);
                    }
                }
            };
        }

        if self.kind != Kind::Interactive
            && let Some(cmd) = self
                .owner
                .iter()
                .find(|pat| matches_prefix(&argv, pat) && !owner_exception(&argv, pat))
        {
            return Out::Deny(hit(Rule::Own01, What::Owner(cmd.join(" "))));
        }
        if self.kind != Kind::Interactive
            && let Some(word) = self.owner_unread(seg)
        {
            return Out::Deny(hit(Rule::Own01, What::OwnerUnread(word)));
        }
        // R-LANE-02 (E3): only the orchestrator and the engine record reviews and decide findings; a lane, a fixer,
        // a brief writer (every engine step role that is not read-only, whose allowlist R-REV-01 keeps) and every
        // other subagent never does.

        if matches!(
            self.kind,
            Kind::Lane | Kind::Fixer | Kind::BriefWriter | Kind::Merger | Kind::Scribe | Kind::Subagent
        ) && let Some(cmd) = REVIEW_WRITES.iter().find(|pat| {
            let pat: Vec<String> = pat.iter().map(|w| (*w).to_string()).collect();
            matches_prefix(&argv, &pat)
        }) {
            return Out::Deny(hit(Rule::Lane02, What::ReviewWrite(cmd.join(" "))));
        }
        // R-LANE-02 (E3): the engine stages, finishes and aborts its merges itself, so no engine step role does: a
        // lane, a fixer, a brief writer, a reviewer (the planner and the decider act as one) or the digest. The 0.1
        // flow's merger keeps them, as do the orchestrator and the owner.

        if matches!(
            self.kind,
            Kind::Lane | Kind::Fixer | Kind::BriefWriter | Kind::Reviewer | Kind::Digest
        ) && let Some(cmd) = MERGE_WRITES.iter().find(|pat| {
            let pat: Vec<String> = pat.iter().map(|w| (*w).to_string()).collect();
            matches_prefix(&argv, &pat)
        }) {
            return Out::Deny(hit(Rule::Lane02, What::MergeWrite(cmd.join(" "))));
        }
        if self.denied.iter().any(|cm| matches_command(cm, &argv)) {
            return Out::Deny(hit(self.denied_rule(), What::DeniedCommand(name.clone())));
        }
        if let Some(e) = edit {
            return Out::Deny(hit(Rule::Own01, What::MarkerEdit(e)));
        }
        // SEC.c2: what a launcher starts has neither the agent's marker nor the agent as an ancestor, so caster's own
        // check of an owner act sees no agent, and under another name (a copy) this check does not see caster.
        if self.kind != Kind::Interactive && OTHER_ENVIRONMENTS.contains(&name.as_str()) {
            return Out::Deny(hit(Rule::Own01, What::MarkerDrop(name.clone())));
        }
        if self.kind != Kind::Interactive
            && let Some(h) = self.owner_wrapped(seg)
        {
            return Out::Deny(h);
        }
        if !self.secret.is_empty() && (credential_command(&argv, &name) || seg.words.iter().any(secret_variable)) {
            return Out::Deny(hit(Rule::Path01, What::Secret(name.clone())));
        }
        if name == "git" {
            take!(self.git(seg, segs, i, &cwd, st, at));
        } else if name == "gh" {
            for what in [["gh", "repo", "sync"], ["gh", "pr", "merge"]] {
                let pat: Vec<String> = what.iter().map(|s| s.to_string()).collect();
                if matches_prefix(&argv, &pat) {
                    return Out::Deny(hit(Rule::Git01, What::RawPush(what.join(" "))));
                }
            }
            if gh_api_writes_refs(&argv) {
                return Out::Deny(hit(Rule::Git01, What::RawPush("gh api".into())));
            }
        }

        {
            take!(self.background(seg, segs, i, &name));
            if self.kind.reviewer() {
                take!(self.reviewer_env(seg));
            }
            if self.kind.reviewer() && name != "git" {
                take!(self.reviewer_command(seg, &argv, &name));
            }
            if self.kind.reviewer() {
                take!(self.reviewer_program(seg, &name, &cwd, st, at));
            }
            // SEC.c2: whatever a strict agent runs without its marker may be caster under another name (a copy, a
            // link), so the wrapper is refused, not the program.
            if self.kind.strict()
                && let Some(form) = self.drops_marker(seg)
            {
                return Out::Deny(hit(Rule::Own01, What::MarkerDrop(form)));
            }
            take!(self.context_guard(seg, segs, i, &name));
            take!(self.project_rules(seg, &name));
        }
        // Arguments completed from standard input (`xargs`) can turn a listed command into anything.
        if seg.stdin_args && self.kind.strict() && (name == "git" || name == "gh" || self.names_a_listed_command(&name))
        {
            return Out::Deny(hit(Rule::Dynamic, What::Dynamic));
        }
        take!(self.written_paths(seg, &name, &cwd, st, at));
        // SEC.c: a command a writing tool runs for itself is checked as a command of its own.
        if seg.dialect == Dialect::Sh || PROGRAM_WRITERS.contains(&name.as_str()) {
            for run in tool_runs(&seg.words, &name) {
                match run {
                    ToolRun::Text(cmd) => take!(self.nested_here(&cmd, at, st)),
                    ToolRun::Computed(why) if self.kind.strict() => {
                        return Out::Deny(hit(Rule::Dynamic, What::ToolRuns(name.clone(), why)));
                    }
                    ToolRun::Computed(_) => {}
                }
            }
        }
        take!(self.read_paths(seg, &name, &cwd, at));
        if matches!(
            name.as_str(),
            "cd" | "pushd" | "chdir" | "set-location" | "sl" | "popd" | "pop-location" | "push-location"
        ) {
            self.change_dir(seg, &name, st, at);
        }
        if seg.dialect == Dialect::Sh && matches!(name.as_str(), "source" | ".") {
            st.lose_cwd(CWD_SOURCE);
        }
        ask.map_or(Out::Allow, Out::Ask)
    }

    /// How a segment launches the desktop app (R-OWN-01, app.md §4.1), or `None`: `caster app` and `caster-app`
    /// by any path (wrappers such as `Start-Process`, `start`, `cmd /c`, `sh -c` and `cargo run -p` are unwrapped
    /// by the lexer first), `cargo run` of the app's manifest, a launcher or a .NET call whose arguments name the
    /// app (`explorer.exe`, `rundll32`, `Invoke-Item` ...), a PowerShell `-Command` or `-EncodedCommand` line
    /// that names it, inline interpreter code that names it, and a script file whose text names it when the
    /// caller gave a reader (or that the reader found but could not read in full: [`crate::ScriptFile`]).
    fn app_launch(&self, seg: &Seg, cwd: &Path, at: &At) -> Option<What> {
        if let Some(how) = self.app_command(seg, cwd) {
            return Some(What::AppLaunch(how));
        }
        self.app_script(seg, cwd, at)
    }

    /// The command-line forms of [`Self::app_launch`]: everything but a script file.
    fn app_command(&self, seg: &Seg, cwd: &Path) -> Option<String> {
        if seg.pwsh_text.as_deref().is_some_and(names_app) {
            return Some("a PowerShell command that names the desktop app".into());
        }
        let first = seg.words.first()?;
        let argv = seg.argv();
        let name = command_name(&first.text);
        if name == APP_BINARY {
            return Some(format!("`{APP_BINARY}`"));
        }
        if matches_prefix(&argv, &APP_COMMAND.map(String::from)) {
            return Some("`caster app`".into());
        }
        let args = &argv[1..];
        if name == "cargo" && cargo_runs_app(&argv) {
            return Some("`cargo run` of the desktop app".into());
        }
        if in_app_crate(cwd) && dev_run(&argv, &name) {
            return Some(format!("`{name}` run in the desktop app's crate"));
        }
        if (APP_LAUNCHERS.contains(&name.as_str()) || first.text.contains("::")) && names_app(&args.join(" ")) {
            return Some(format!("`{name}` with the desktop app"));
        }
        if inline_code(&argv, &name) && args.iter().any(|a| names_app(a)) {
            return Some(format!("`{name}` code that names the desktop app"));
        }
        None
    }

    /// The script-file form of [`Self::app_launch`]: a script whose text names the app, or one the reader found
    /// but did not pass as text (larger than [`crate::SCRIPT_MAX_BYTES`], not UTF-8, a read error, a network
    /// path), which the check cannot clear. A file run by its path is a script too, with or without a `#!` line
    /// (a shell runs a text file without one as a script), unless it is a native executable
    /// ([`crate::ScriptFile::Binary`]). Only the text-only reader (`BashContext::read_script`), which may hand over a
    /// binary as text, keeps the older rule that a file run by its path counts only with a `#!` line.
    fn app_script(&self, seg: &Seg, cwd: &Path, at: &At) -> Option<What> {
        let read = at.read?;
        let name = command_name(&seg.words.first()?.text);
        let (word, by_path) = script_word(seg, &name)?;
        let path = self.abs(&self.literal(word)?, cwd, at);
        let file = match read {
            Reader::Text(read) => {
                let text = read(&path)?;
                if by_path && !text.starts_with("#!") {
                    return None;
                }
                crate::ScriptFile::Text(text)
            }
            Reader::File(read) => read(&path)?,
        };
        match file {
            crate::ScriptFile::Text(text) => names_app(&text)
                .then(|| What::AppLaunch(format!("the script `{}`, which names the desktop app", word.text))),
            crate::ScriptFile::Binary if by_path => None,
            crate::ScriptFile::Binary | crate::ScriptFile::Unreadable { .. } => {
                Some(What::AppScriptUnread(word.text.clone()))
            }
        }
    }

    /// R-OWN-01 (SEC.d): the word of a command that may still turn out to be an owner command when the shell
    /// expands it, or `None`. The command is read as its CLI reads it ([`read_cli`], with `global_flags`): when the
    /// reading stops before the op is known, while the op words read so far still begin an owner command's, and the
    /// word it stopped at or one after it is a glob or a variable (`caster g?`, `caster $X`, `caster ask $X`), the
    /// shell may make that owner command of it (fail closed). An owner command written out is
    /// the literal deny list's.
    fn owner_unread(&self, seg: &Seg) -> Option<String> {
        let name = command_name(&seg.words.first()?.text);
        let ops: Vec<&[String]> = self
            .owner
            .iter()
            .filter(|p| p.len() > 1 && command_name(&p[0]) == name)
            .map(|p| &p[1..])
            .collect();
        if ops.is_empty() {
            return None;
        }
        let line = read_cli(seg, self.global_flags);
        line.stop.as_ref()?;
        if !ops
            .iter()
            .any(|op| op.len() > line.words.len() && op.starts_with(&line.words))
        {
            return None;
        }
        seg.words
            .iter()
            .skip(line.at)
            .take_while(|w| w.text != "--" || w.quoted)
            .find(|w| splits(w, seg.dialect))
            .map(|w| w.text.clone())
    }

    // ---- the agent's marker, wrappers and aliases (SEC.c2) ----------------------------------------------------------

    /// Whether setting `name` may change a variable that marks an agent's environment: one of `marker_vars` (compared
    /// ignoring case), or a name only known when it runs (`$V`, `%V%`, `!V!`, a backtick, a glob, a brace).
    fn marker(&self, name: &str) -> bool {
        let name = name.trim();
        // A glob or a brace the shell expands may name one too (`unset CLAUDE*` after `touch CLAUDECODE`).
        name.contains(['$', '%', '!', '`', '*', '?', '[', '{', '('])
            || self.marker_vars.iter().any(|m| m.eq_ignore_ascii_case(name))
    }

    /// Whether removing `name` may remove the agent's marker: a marker variable, or any variable when the spec lists
    /// none (fail closed).
    fn removed_marker(&self, name: &str) -> bool {
        self.marker_vars.is_empty() || self.marker(name)
    }

    /// The command that sets or removes a marker variable, in this shell or for the command it runs, as the deny
    /// names it, or `None`: an assignment (`X=v cmd`, `export X=v`, `env X=v`, `$env:X = ..`, `Set-Item env:X`,
    /// cmd's `set X=`), a builtin that removes, hides or stops exporting one (`unset`, `export -n`, `declare +x`,
    /// `local`) or reads a value into one (`read`, `mapfile`, `getopts`, `printf -v`), and a PowerShell command other
    /// than a read that names one, or every one, on the `env:` drive (`Remove-Item env:X`, `Clear-Item env:*`).
    fn marker_edit(&self, seg: &Seg) -> Option<String> {
        if let Some((k, _)) = seg.env.iter().find(|(k, _)| self.marker(k)) {
            return Some(format!("{k}="));
        }
        if let Some(v) = seg.loop_var.as_ref().filter(|v| self.marker(v)) {
            return Some(format!("for {v} in"));
        }
        let first = seg.words.first()?;
        let name = command_name(&first.text);
        match seg.dialect {
            Dialect::Sh
                if matches!(
                    name.as_str(),
                    "unset" | "export" | "declare" | "typeset" | "local" | "readonly"
                ) =>
            {
                let removes = name == "unset";
                let is_opt = |w: &&Word| !w.quoted && w.text.starts_with(['-', '+']);
                // A name reference (`declare -n r=X`) makes `r=v` set `X`: its target is a name like any other.
                let nameref = name != "unset"
                    && name != "export"
                    && seg
                        .words
                        .iter()
                        .skip(1)
                        .filter(is_opt)
                        .any(|w| w.text[1..].contains('n'));
                seg.words
                    .iter()
                    .skip(1)
                    .filter(|w| !is_opt(w))
                    .find(|w| {
                        let (var, target) = match w.text.split_once('=') {
                            Some((var, target)) => (var, Some(target)),
                            None => (w.text.as_str(), None),
                        };
                        let named = if removes {
                            self.removed_marker(var)
                        } else {
                            self.marker(var)
                        };
                        named || (nameref && target.is_none_or(|t| self.marker(t)))
                    })
                    .map(|w| format!("{name} {}", w.text))
            }
            Dialect::Sh
                if matches!(
                    name.as_str(),
                    "read" | "readarray" | "mapfile" | "getopts" | "printf" | "let"
                ) =>
            {
                builtin_assigns(&name, &seg.words[1..])
                    .into_iter()
                    .find(|v| self.marker(v))
                    .map(|v| format!("{name} {v}"))
            }
            Dialect::Pwsh if !PWSH_ENV_READS.contains(&name.as_str()) => seg.words.iter().skip(1).find_map(|w| {
                env_drive_name(&w.text)
                    .filter(|n| n.is_empty() || paths::has_glob_meta(n) || self.removed_marker(n))
                    .map(|_| format!("{} {}", first.text, w.text))
            }),
            _ => None,
        }
    }

    /// The form that starts this segment's command without the agent's marker, outermost first: an environment
    /// cleared or replaced (`env -i`, `exec -c`, `sudo`, `wsl`, `Start-Process -UseNewEnvironment`), or a marker
    /// variable removed (`env -u X`).
    fn drops_marker(&self, seg: &Seg) -> Option<String> {
        seg.fresh
            .iter()
            .find_map(|f| match f {
                Fresh::Cleared(form) => Some(form.clone()),
                Fresh::Unset(n) if self.removed_marker(n) => Some(format!("env -u {n}")),
                _ => None,
            })
            .or_else(|| hidden_drop(seg))
    }

    /// The form that starts this segment's command without the agent's marker ([`Self::drops_marker`]) or in a
    /// console of its own (`start`, `Start-Process`), outermost first.
    fn fresh_form(&self, seg: &Seg) -> Option<String> {
        self.drops_marker(seg).or_else(|| {
            seg.fresh.iter().find_map(|f| match f {
                Fresh::Console(c) => Some(c.clone()),
                _ => None,
            })
        })
    }

    /// R-OWN-01, every agent: a command started without the agent's marker, in a console of its own
    /// ([`Self::fresh_form`]), or behind a wrapper whose input or applet this check does not see (`xargs`, `busybox`,
    /// `wsl`), when a word of what it runs names caster or an owner command ([`Self::owner_named`]); where the marker
    /// is dropped, also when a word is only known when it runs.
    fn owner_wrapped(&self, seg: &Seg) -> Option<Hit> {
        let dropped = self.drops_marker(seg);
        let hiding = || {
            seg.wrappers
                .iter()
                .find(|w| HIDING_WRAPPERS.contains(&command_name(w).as_str()))
                .cloned()
        };
        let form = self.fresh_form(seg).or_else(hiding)?;
        if let Some(named) = self.owner_run(seg) {
            return Some(hit(Rule::Own01, What::OwnerWrapped(form, named)));
        }
        if dropped.is_some()
            && let Some(w) = seg.words.iter().find(|w| splits(w, seg.dialect))
        {
            return Some(hit(Rule::Own01, What::OwnerWrapped(form, w.text.clone())));
        }
        None
    }

    /// The command names of the owner commands' programs (`caster` and the other owner programs) and the desktop app's.
    fn owner_programs(&self) -> Vec<String> {
        self.owner
            .iter()
            .filter_map(|p| p.first())
            .map(|n| command_name(n))
            .chain([APP_BINARY.to_string()])
            .collect()
    }

    /// The first word of `texts`, each split at blanks and shell punctuation, that names an owner command's program or
    /// the desktop app's (by any path or extension), else the first run of words that is an owner op (`go`, `engine
    /// start`, compared ignoring case), else `None`.
    fn owner_named<'t>(&self, texts: impl Iterator<Item = &'t str>) -> Option<String> {
        let tokens = owner_tokens(texts);
        self.owner_program_in(&tokens).or_else(|| self.owner_op_in(&tokens))
    }

    /// The token that names an owner command's program or the desktop app's.
    fn owner_program_in(&self, tokens: &[&str]) -> Option<String> {
        let programs = self.owner_programs();
        tokens
            .iter()
            .find(|t| programs.contains(&command_name(t)))
            .map(|t| (*t).to_string())
    }

    /// The first run of tokens that is an owner op, compared ignoring case.
    fn owner_op_in(&self, tokens: &[&str]) -> Option<String> {
        self.owner_ops().find_map(|op| {
            tokens
                .windows(op.len())
                .any(|w| w.iter().zip(op).all(|(a, b)| a.eq_ignore_ascii_case(b)))
                .then(|| op.join(" "))
        })
    }

    /// The owner commands' op words (`go`, `engine start`).
    fn owner_ops(&self) -> impl Iterator<Item = &[String]> + Clone {
        self.owner.iter().filter(|p| p.len() > 1).map(|p| &p[1..])
    }

    /// The owner command this segment's words may run (SEC.c2): a word naming an owner command's program anywhere
    /// ([`Self::owner_named`]), else an owner op where its program would read one, past caster's global options
    /// ([`read_cli`]: `./c -C dir go`); anywhere after the program only when that reading stops before the op is known
    /// or a word holds blanks. So `xargs go vet` and `wsl docker compose up` run no owner op.
    fn owner_run(&self, seg: &Seg) -> Option<String> {
        let tokens = owner_tokens(seg.words.iter().map(|w| w.text.as_str()));
        if let Some(p) = self.owner_program_in(&tokens) {
            return Some(p);
        }
        let line = read_cli(seg, self.global_flags);
        let begins = |long: &[String], short: &[String]| {
            long.len() >= short.len() && long.iter().zip(short).all(|(a, b)| a.eq_ignore_ascii_case(b))
        };
        if let Some(op) = self.owner_ops().find(|op| begins(&line.words, op)) {
            return Some(op.join(" "));
        }
        let unread = line.words.iter().any(|w| w.contains(char::is_whitespace))
            || (line.stop.is_some() && self.owner_ops().any(|op| begins(op, &line.words)));
        if unread {
            self.owner_op_in(tokens.get(1..).unwrap_or_default())
        } else {
            None
        }
    }

    /// An alias, or a function given as text, makes a later command name run another command, which this check reads
    /// by its name. For every agent, a definition named like an owner command's program (or the app's), or whose
    /// value names caster or an owner command or is only known when it runs, is R-OWN-01's. Any other alias, or
    /// function from text, is R-REV-01's for the reviewer (none is on its allowlist) and DYNAMIC for every other
    /// strict agent. A function whose body was read as commands passes: they are checked where they stand.
    fn definition(&self, seg: &Seg) -> Option<Hit> {
        if self.kind == Kind::Interactive {
            return None;
        }
        let defs = definitions(seg);
        let programs = self.owner_programs();
        for d in &defs {
            let bare = def_name(&d.name.text);
            if programs.contains(&command_name(bare)) {
                return Some(hit(Rule::Own01, What::OwnerDef(bare.to_string(), DEF_NAMED_LIKE_OWNER)));
            }
            if splits(&d.name, seg.dialect) {
                return Some(hit(Rule::Own01, What::OwnerDef(d.name.text.clone(), DEF_COMPUTED)));
            }
            if let Some(v) = &d.value {
                if let Some(named) = self.owner_named(std::iter::once(v.text.as_str())) {
                    return Some(hit(Rule::Own01, What::OwnerDef(named, DEF_RUNS_OWNER)));
                }
                if splits(v, seg.dialect) {
                    return Some(hit(Rule::Own01, What::OwnerDef(v.text.clone(), DEF_COMPUTED)));
                }
            }
        }
        let d = defs.iter().find(|d| d.alias || d.value.is_some())?;
        if self.kind.reviewer() {
            let what = if d.alias { "an alias" } else { "a function from text" };
            return Some(hit(Rule::Rev01, What::NotAllowed(format!("{what} `{}`", d.name.text))));
        }
        self.kind
            .strict()
            .then(|| hit(Rule::Dynamic, What::Defines(d.name.text.clone())))
    }

    fn denied_rule(&self) -> Rule {
        Rule::Claude01
    }

    fn names_a_listed_command(&self, name: &str) -> bool {
        if self
            .owner
            .iter()
            .any(|p| p.first().is_some_and(|n| command_name(n) == name))
        {
            return true;
        }
        self.denied.iter().any(|cm| match cm {
            CommandMatch::Name { name: n, .. } => command_name(n) == name,
            CommandMatch::Sha256 { basename_sha256 } => {
                crate::sha256::hex(name.as_bytes()).eq_ignore_ascii_case(basename_sha256)
            }
        })
    }

    /// A change of directory. The cwd stays known only where the shell's own steps can be followed exactly: a
    /// top-level `cd` (not in a subshell, a pipeline, a compound command or a nested shell, where it may not last
    /// or not run) to a directory that exists now (else the `cd` may fail and leave the cwd as it was), named so
    /// that `CDPATH` cannot move it (`/`, `~`, `.` or `..` first), and not through a link and `..` (where a shell's
    /// logical `cd` and the real directory part). Otherwise the cwd becomes the likeliest guess, no longer known.
    fn change_dir(&self, seg: &Seg, name: &str, st: &mut St, at: &At) {
        if matches!(name, "popd" | "pop-location") {
            st.lose_cwd(CWD_POPD);
            return;
        }
        let scoped = seg.depth > 0 || seg.scoped;
        // `pushd +N`, `-N` or `-n` rotates or keeps the directory stack, which this command does not show.
        if matches!(name, "pushd" | "push-location")
            && seg.words.iter().skip(1).any(|w| {
                let t = w.text.as_str();
                t == "-n" || (t.len() > 1 && t.starts_with(['+', '-']) && t[1..].bytes().all(|b| b.is_ascii_digit()))
            })
        {
            return st.lose_cwd(CWD_POPD);
        }
        let target = seg
            .words
            .iter()
            .skip(1)
            .find(|w| !w.text.starts_with('-') || w.text == "-");
        let text = match target {
            None => match self.home() {
                Some(h) => h.to_string_lossy().into_owned(),
                None => return st.lose_cwd(CWD_COMPUTED),
            },
            Some(w) if w.text == "-" => return st.lose_cwd(CWD_POPD),
            Some(w) => match self.literal(w) {
                Some(t) => t,
                None => return st.lose_cwd(CWD_COMPUTED),
            },
        };
        // A glob or a brace the shell expands names a directory only it knows (SEC.d: `cd bui*/x`); its text stays
        // the likeliest guess.
        let expanded = target.is_some_and(|w| w.glob || w.extglob || w.brace || paths::has_glob_meta(&w.text));
        let (dir, unsure) = self.abs_checked(&text, &st.cwd, at);
        let logical = paths::normalize_logical(&text, &st.cwd, self.home(), at.canon);
        let cdpath = seg.dialect == Dialect::Sh
            && matches!(name, "cd" | "pushd")
            && !(text.starts_with(['/', '\\'])
                || text.as_bytes().get(1) == Some(&b':')
                || matches!(text.split(['/', '\\']).next(), Some("." | "..")));
        let exists = (at.canon)(&dir).is_some();
        st.cwd = dir;
        if scoped {
            st.lose_cwd(CWD_SCOPED);
        } else if expanded {
            st.lose_cwd(CWD_COMPUTED);
        } else if cdpath {
            st.lose_cwd(CWD_CDPATH);
        } else if !exists {
            st.lose_cwd(CWD_MISSING);
        } else if unsure.is_some() || key(&logical) != key(&st.cwd) {
            st.lose_cwd(CWD_LINK);
        }
    }

    // ---- git --------------------------------------------------------------------------------------------------

    fn git(&self, seg: &Seg, segs: &[Seg], i: usize, cwd: &Path, st: &mut St, at: &At) -> Out {
        let argv = seg.argv();
        let call = git::parse(&argv);
        // A computed subcommand or global option can be anything.
        let sub_index = argv
            .iter()
            .position(|a| Some(a) == call.subcommand.as_ref())
            .unwrap_or(argv.len());
        if self.kind.strict() && seg.words.iter().take(sub_index + 1).skip(1).any(|w| w.dynamic) {
            return Out::Deny(hit(Rule::Dynamic, What::Dynamic));
        }
        // The directory git works in.
        let mut dir = cwd.to_path_buf();
        let mut initial = true;
        for g in &call.globals {
            if let GitGlobal::Dir(d) = g {
                match self
                    .literal(&Word::lit(d.clone()))
                    .filter(|_| !seg_word_dynamic(seg, d))
                {
                    Some(t) => dir = self.abs(&t, &dir, at),
                    None if self.kind.strict() => return Out::Deny(hit(Rule::Dynamic, What::NotLiteral(d.clone()))),
                    None => {}
                }
                initial = false;
            }
        }
        // `-c alias.<sub>=...`: what the alias runs is what counts.
        if let Some(sub) = &call.subcommand
            && let Some(alias) = call.globals.iter().find_map(|g| match g {
                GitGlobal::Config { key, value: Some(v) } if key.eq_ignore_ascii_case(&format!("alias.{sub}")) => {
                    Some(v.clone())
                }
                _ => None,
            })
        {
            let rest = argv[sub_index + 1..]
                .iter()
                .map(|a| quote_sh(a))
                .collect::<Vec<_>>()
                .join(" ");
            let shell = alias.starts_with('!');
            let expanded = match alias.strip_prefix('!') {
                Some(shell) => format!("{shell} {rest}"),
                None => {
                    let globals = argv[1..sub_index]
                        .iter()
                        .map(|a| quote_sh(a))
                        .collect::<Vec<_>>()
                        .join(" ");
                    format!("git {globals} {alias} {rest}")
                }
            };
            // A `!` alias is a shell command git runs from the top of the work tree; any other is git itself.
            let out = if shell {
                self.nested(&expanded, at, st)
            } else {
                self.nested_here(&expanded, at, st)
            };
            if out != Out::Allow {
                return out;
            }
        }
        for g in &call.globals {
            match g {
                GitGlobal::Config { key, value } => {
                    let lk = key.to_lowercase();
                    if lk == "core.hookspath" && !self.hooks_path_ok(value.as_deref(), &dir, at) {
                        return Out::Deny(hit(Rule::Git02, What::HooksPathOverride));
                    }
                    if lk.starts_with("include.") || lk.starts_with("includeif.") {
                        return Out::Deny(hit(Rule::Git02, What::ConfigInclude));
                    }
                }
                GitGlobal::ConfigEnv(_) => return Out::Deny(hit(Rule::Git02, What::ConfigEnv)),
                GitGlobal::ExecPath(Some(_)) => return Out::Deny(hit(Rule::Git02, What::ExecPath)),
                _ => {}
            }
        }
        let Some(sub) = call.subcommand.as_deref() else {
            return Out::Allow;
        };
        let pos = call.positionals();
        // R-GIT-01: the only route to the remote is `caster push`.
        if matches!(sub, "push" | "send-pack" | "http-push") || (sub == "subtree" && pos.first() == Some(&"push")) {
            return Out::Deny(hit(Rule::Git01, What::RawPush(format!("git {sub}"))));
        }
        // R-GIT-02: never skip the hooks or swap the hooks dir.
        if call.args.iter().any(git::is_no_verify) {
            return Out::Deny(hit(Rule::Git02, What::NoVerify));
        }
        if let Some(GitArg::Ambiguous { written, .. }) = call.args.iter().find(|a| {
            matches!(a, GitArg::Ambiguous { candidates, .. }
                if candidates.iter().any(|c| c == "no-verify" || c == "verify"))
        }) {
            return Out::Deny(hit(Rule::Git02, What::Ambiguous(written.clone())));
        }
        if matches!(sub, "commit" | "merge")
            && call
                .args
                .iter()
                .any(|a| matches!(a, GitArg::Opt { letter: Some('n'), .. }))
        {
            return Out::Deny(hit(Rule::Git02, What::NoVerifyShort));
        }
        if sub == "config" && config_writes_hooks_path(&call) {
            return Out::Deny(hit(Rule::Git02, What::HooksPathConfig));
        }
        // R-GIT-03: no replace ref, for any agent (E3). A replace ref makes one commit read as another for every git
        // that honours it: a reviewed commit, a lane's head, a protected branch's history.
        if self.kind != Kind::Interactive && writes_replace_ref(sub, &argv) {
            return Out::Deny(hit(Rule::Git03, What::ReplaceRef(format!("git {sub}"))));
        }
        // R-GIT-03: no history rewrite on protected branches.
        let branch = self.branch_in(&key(&dir), at, initial);
        if let Some(h) = self.rewrite(sub, &call, branch.as_deref()) {
            return Out::Deny(h);
        }
        // R-GIT-04: subagents stay on their branch and leave git config alone.
        if self.kind.strict()
            && let Some(h) = self.git_subagent(sub, &call, &dir, at)
        {
            return Out::Deny(h);
        }

        {
            if self.kind.reviewer()
                && let Some(h) = reviewer_git(sub, &call)
            {
                return Out::Deny(h);
            }
            let ctx = self.context_git(sub, &call, segs, i);
            if ctx != Out::Allow {
                return ctx;
            }
        }
        // A git command that works in another checkout is a write there.
        if !initial
            && !git_reads_only(sub, &call)
            && let Some(h) = self.confinement(&key(&dir), Reach::File)
        {
            return Out::Deny(h);
        }
        // Files git itself removes or moves.
        if matches!(sub, "rm" | "mv") {
            let reach = Reach::Tree;
            for p in &pos {
                let (target, unsure) = self.abs_checked(p, &dir, at);
                // A pathspec with magic (`:/x`, `:(top)x`) names paths from elsewhere than its text.
                // Nor under `-C`, `--work-tree` or `--git-dir`, which move where git resolves a pathspec.
                let relocated = call
                    .globals
                    .iter()
                    .any(|g| matches!(g, GitGlobal::Dir(_) | GitGlobal::WorkTree(_) | GitGlobal::GitDir(_)));
                // The word the pathspec came from, for what the shell did to it.
                let word = seg
                    .words
                    .iter()
                    .find(|w| w.text == *p)
                    .cloned()
                    .unwrap_or_else(|| Word {
                        glob: paths::has_glob_meta(p),
                        ..Word::lit(*p)
                    });
                let exact = seg.depth == 0
                    && !relocated
                    && !word.brace
                    && unsure.is_none()
                    && shell_exact(p, paths::has_glob_meta(p))
                    && !p.starts_with(':');
                if let Some(h) = self.write_verdict(&key(&target), reach, paths::has_glob_meta(p), true, exact, st) {
                    return Out::Deny(h);
                }
                if let Some(why) = unsure.or_else(|| self.unprovable(&word))
                    && self.writes_guarded()
                {
                    return Out::Deny(self.not_placed(p, why));
                }
            }
        }
        // SEC.c: the paths other git commands write: an output file, an archive or bundle, a clone's directory, the
        // paths a checkout or restore writes. A pathspec is git's: its globs reach below, and magic places it elsewhere
        // than its text.
        let (writes, unplaced) = git_written(sub, &seg.words[sub_index.min(seg.words.len())..]);
        if let Some(why) = unplaced
            && self.writes_guarded()
        {
            return Out::Deny(self.not_placed(&format!("git {sub}"), why));
        }
        // `--work-tree`, `--git-dir` (whose config can name any work tree) and `-c core.worktree` move the tree git
        // writes and the directory it resolves paths from: a git command that writes under one cannot be placed.
        let moved = call.globals.iter().find_map(|g| match g {
            GitGlobal::WorkTree(_) => Some("--work-tree"),
            GitGlobal::GitDir(_) => Some("--git-dir"),
            GitGlobal::Config { key, .. } if key.eq_ignore_ascii_case("core.worktree") => Some("core.worktree"),
            _ => None,
        });
        if let Some(how) = moved
            && (!git_reads_only(sub, &call) || !writes.is_empty())
            && self.writes_guarded()
        {
            return Out::Deny(self.not_placed(
                &format!("git {how} {sub}"),
                "moves the work tree git writes and resolves paths from",
            ));
        }
        let relocated = call
            .globals
            .iter()
            .any(|g| matches!(g, GitGlobal::Dir(_) | GitGlobal::WorkTree(_) | GitGlobal::GitDir(_)));
        for gw in writes {
            let w = if gw.pathspec {
                if gw.word.text.starts_with(':') && self.writes_guarded() {
                    return Out::Deny(self.not_placed(
                        &gw.word.text,
                        "a pathspec with magic names paths from elsewhere than its text",
                    ));
                }
                pathspec_target(&gw.word)
            } else {
                gw.word
            };
            if let Some(h) = self.target(&w, gw.reach, true, seg.depth == 0 && !relocated, &dir, st, at) {
                return Out::Deny(h);
            }
        }
        // Commands git runs for us.
        if sub == "rebase" {
            for a in &call.args {
                if let GitArg::Opt {
                    name, value: Some(v), ..
                } = a
                    && name == "exec"
                {
                    let out = self.nested(v, at, st);
                    if out != Out::Allow {
                        return out;
                    }
                }
            }
        }
        if sub == "submodule" && pos.first() == Some(&"foreach") {
            let script = pos[1..].join(" ");
            let out = self.nested(&script, at, st);
            if out != Out::Allow {
                return out;
            }
        }
        if sub == "bisect" && pos.first() == Some(&"run") && pos.len() > 1 {
            let script = pos[1..].iter().map(|a| quote_sh(a)).collect::<Vec<_>>().join(" ");
            let out = self.nested(&script, at, st);
            if out != Out::Allow {
                return out;
            }
        }
        Out::Allow
    }

    /// A command git runs for this one (an alias, `rebase --exec`, `submodule foreach`, `bisect run`): in a shell of
    /// its own, from the top of the work tree or a submodule, so its cwd is not this command's and no change of
    /// directory in it outlasts it.
    fn nested(&self, command: &str, at: &At, st: &mut St) -> Out {
        self.nested_in(command, at, st, true)
    }

    /// A git alias that is git itself: it works in this command's cwd.
    fn nested_here(&self, command: &str, at: &At, st: &mut St) -> Out {
        self.nested_in(command, at, st, false)
    }

    fn nested_in(&self, command: &str, at: &At, st: &mut St, from_top: bool) -> Out {
        if st.nest >= lex::MAX_DEPTH {
            return self.fail();
        }
        st.nest += 1;
        let (cwd, known, why) = (st.cwd.clone(), st.cwd_known, st.cwd_why);
        if from_top {
            st.lose_cwd(CWD_GIT_RUNS);
        }
        let out = self.command_in(command, Shell::Sh, at, st);
        (st.cwd, st.cwd_known, st.cwd_why) = (cwd, known, why);
        st.nest -= 1;
        out
    }

    pub(crate) fn abs_checked(&self, text: &str, cwd: &Path, at: &At) -> (PathBuf, Option<&'static str>) {
        let expanded = expand_home_vars(text, self.home());
        paths::normalize_checked(&expanded, cwd, self.home(), at.canon)
    }

    fn hooks_path_ok(&self, value: Option<&str>, dir: &Path, at: &At) -> bool {
        let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else {
            return false;
        };
        let configured = self.hooks_path.trim();
        if configured.is_empty() {
            return false;
        }
        let rel = |s: &str| key_str(s.trim_start_matches("./"));
        if !Path::new(v).is_absolute() && !v.starts_with('/') && !v.starts_with('~') && rel(v) == rel(configured) {
            return true;
        }
        let given = key(&self.abs(v, dir, at));
        [&self.repo, &self.integ, &self.worktree]
            .into_iter()
            .flatten()
            .any(|root| given == key_str(&format!("{root}/{}", configured.trim_start_matches("./"))))
    }

    fn rewrite(&self, sub: &str, call: &GitCall, branch: Option<&str>) -> Option<Hit> {
        let on_protected = branch.is_some_and(|b| self.protected_branch(b));
        let cur = branch.unwrap_or_default().to_string();
        let has = |n: &str| call.has(n) || (self.ambiguous_denied() && call.ambiguous_with(n));
        let deny = |what: &str, b: &str| Some(hit(Rule::Git03, What::Rewrite(what.to_string(), b.to_string())));
        let pos = call.positionals();
        match sub {
            "reset" => {
                for mode in ["hard", "soft", "keep", "merge"] {
                    if has(mode) && on_protected {
                        return deny(&format!("git reset --{mode}"), &cur);
                    }
                }
            }
            "rebase" => {
                if ["abort", "quit", "show-current-patch", "edit-todo"]
                    .iter()
                    .any(|n| call.has(n))
                {
                    return None;
                }
                let before = call.positionals_before_dashdash();
                if let Some(b) = before.get(1)
                    && self.protected_branch(b)
                {
                    return deny("git rebase", b);
                }
                if on_protected {
                    return deny("git rebase", &cur);
                }
            }
            "commit" => {
                if has("amend") && on_protected {
                    return deny("git commit --amend", &cur);
                }
            }
            "filter-branch" => {
                if on_protected
                    || pos.iter().any(|p| self.protected_branch(p))
                    || call.args.iter().any(|a| matches!(a, GitArg::Unknown { written, .. } if written == "--all" || written == "--branches"))
                {
                    return deny("git filter-branch", if on_protected { &cur } else { "the protected branches" });
                }
            }
            "filter-repo" => {
                let refs = call
                    .args
                    .iter()
                    .any(|a| matches!(a, GitArg::Unknown { written, .. } if written == "--refs"));
                if on_protected || !refs || pos.iter().any(|p| self.protected_branch(p)) {
                    return deny("git filter-repo", if on_protected { &cur } else { "every branch" });
                }
            }
            "branch" => {
                let del = has("delete") || has("D");
                let mv = has("move") || has("M") || has("copy") || has("C");
                let force = has("force") || has("D") || has("M") || has("C");
                if del || mv {
                    if let Some(b) = pos.iter().find(|p| self.protected_branch(p)) {
                        return deny(&format!("git branch {}", if del { "-D" } else { "-m" }), b);
                    }
                    if mv && pos.len() == 1 && on_protected {
                        return deny("git branch -m", &cur);
                    }
                } else if force && let Some(b) = pos.first().filter(|b| self.protected_branch(b)) {
                    return deny("git branch -f", b);
                }
            }
            "checkout" => {
                if let Some(b) = call.value("B").filter(|b| self.protected_branch(b)) {
                    return deny("git checkout -B", b);
                }
            }
            "switch" => {
                if let Some(b) = call.value("force-create").filter(|b| self.protected_branch(b)) {
                    return deny("git switch -C", b);
                }
            }
            "update-ref" => {
                if let Some(b) = pos
                    .iter()
                    .find(|p| self.protected_branch(p.trim_start_matches("refs/heads/")))
                {
                    return deny("git update-ref", b);
                }
            }
            _ => {}
        }
        None
    }

    fn git_subagent(&self, sub: &str, call: &GitCall, dir: &Path, at: &At) -> Option<Hit> {
        match sub {
            "checkout" => {
                if ["b", "B", "orphan", "detach", "patch"].iter().any(|n| call.has(n)) {
                    return None;
                }
                let before = call.positionals_before_dashdash();
                if before.len() == 1 && !call.has_dashdash() && self.protected_branch(before[0]) {
                    return Some(hit(Rule::Git04, What::CheckoutProtected(before[0].to_string())));
                }
                if before.len() == 1 && call.has_dashdash() {
                    return None;
                }
                None
            }
            "switch" => {
                if ["create", "force-create", "orphan", "detach"]
                    .iter()
                    .any(|n| call.has(n))
                {
                    return None;
                }
                call.positionals()
                    .first()
                    .filter(|b| self.protected_branch(b))
                    .map(|b| hit(Rule::Git04, What::CheckoutProtected(b.to_string())))
            }
            "worktree" => {
                let verb = call.positionals().first().map(|s| s.to_string()).unwrap_or_default();
                matches!(verb.as_str(), "add" | "remove" | "move").then(|| hit(Rule::Git04, What::Worktree(verb)))
            }
            "clean" => {
                let force = call.has("force") || call.ambiguous_with("force");
                let wide = call.has("x") || call.has("X") || call.has("d");
                if !(force && wide) {
                    return None;
                }
                let pos = call.positionals();
                let scratch: Vec<String> = self.roots.iter().map(|r| format!("{r}/build")).collect();
                let all_scratch = !pos.is_empty()
                    && pos.iter().all(|p| {
                        let k = key(&self.abs(p, dir, at));
                        scratch.iter().any(|s| inside(&k, s) && k != *s)
                    });
                (!all_scratch).then(|| hit(Rule::Git04, What::CleanOutsideScratch))
            }
            "config" => {
                let reads = [
                    "get",
                    "get-all",
                    "get-regexp",
                    "get-urlmatch",
                    "list",
                    "get-color",
                    "get-colorbool",
                ];
                let read_flag = reads.iter().any(|n| call.has(n));
                let read_verb = matches!(call.positionals().first(), Some(&"get") | Some(&"list"));
                let writes = call.args.iter().any(|a| {
                    matches!(a, GitArg::Opt { name, .. }
                        if matches!(name.as_str(), "add" | "unset" | "unset-all" | "replace-all" | "rename-section"
                            | "remove-section" | "edit"))
                        || matches!(a, GitArg::Ambiguous { .. } | GitArg::Unknown { .. })
                });
                ((!read_flag && !read_verb) || writes).then(|| hit(Rule::Git04, What::ConfigWrite))
            }
            _ => None,
        }
    }

    // ---- paths ------------------------------------------------------------------------------------------------

    pub(crate) fn abs(&self, text: &str, cwd: &Path, at: &At) -> PathBuf {
        let expanded = expand_home_vars(text, self.home());
        paths::normalize(&expanded, cwd, self.home(), at.canon)
    }

    /// The literal text of a path word, home variables expanded; `None` when part of it is computed.
    fn literal(&self, w: &Word) -> Option<String> {
        let t = expand_home_vars(&w.text, self.home());
        if w.dynamic && (t == w.text || t.contains('$') || t.contains('`') || t.contains("(...)")) {
            return None;
        }
        Some(t)
    }

    /// The confinement of a writing actor: `None` when `k` is inside it.
    fn confinement(&self, k: &str, _reach: Reach) -> Option<Hit> {
        let (root, rule, label): (Option<&String>, Rule, &'static str) = match self.kind {
            Kind::Lane | Kind::Fixer => (
                self.worktree.as_ref().or(self.repo.as_ref()),
                Rule::Path02,
                "the lane worktree",
            ),

            Kind::BriefWriter => (
                self.briefs.as_ref().or(self.repo.as_ref()),
                Rule::Path02,
                "paths.briefs",
            ),

            Kind::Merger => (
                self.integ.as_ref().or(self.repo.as_ref()),
                Rule::Path03,
                "the integration worktree",
            ),
            _ => return None,
        };
        let root = root?;
        (!inside(k, root)).then(|| hit(rule, What::Outside(k.to_string(), label)))
    }

    /// Whether a write to `k` (a key) is refused. `bash` is true for a Bash write target, false for a tool. `exact`
    /// is false when the target's text can reach paths its key does not name ([`shell_exact`], git's pathspec
    /// magic): the exemption then does not apply.
    ///
    /// When the cwd is not known, `k` is placed from the likeliest one: a write the rules refuse there is refused
    /// for that, and any other is refused for a subagent role (DYNAMIC), since it may land elsewhere.
    fn write_verdict(&self, k: &str, reach: Reach, glob: bool, bash: bool, exact: bool, st: &St) -> Option<Hit> {
        self.write_rules(k, reach, glob, bash, exact, st).or_else(|| {
            (!st.cwd_known && self.kind.strict())
                .then(|| hit(Rule::Dynamic, What::CwdUnknown(k.to_string(), st.cwd_why)))
        })
    }

    fn write_rules(&self, k: &str, reach: Reach, glob: bool, bash: bool, exact: bool, st: &St) -> Option<Hit> {
        if self.secret.hits(k, reach, glob) || (paths::opaque_key(k) && !self.secret.is_empty()) {
            return Some(hit(Rule::Path01, What::Secret(k.to_string())));
        }
        let covers = |root: &String| inside(k, root) || (reach == Reach::Tree && inside(root, k));
        if [&self.ops, &self.git_caster].into_iter().flatten().any(covers) {
            return Some(hit(Rule::Path01, What::OpsWrite(k.to_string())));
        }

        if self.kind.reviewer() {
            if !bash {
                return Some(hit(Rule::Rev01, What::ReviewerWrite));
            }
            let in_scratch = self.roots.iter().any(|r| {
                let s = format!("{r}/build");
                inside(k, &s) && k != s
            });
            return (!in_scratch).then(|| hit(Rule::Rev01, What::ScratchOnly(k.to_string())));
        }
        // The write rules after R-LANE-04, in their order. Pure, so the deny below may ask it too.
        let rest = || {
            if matches!(self.kind, Kind::Lane | Kind::Fixer | Kind::Subagent) && self.decisions.iter().any(covers) {
                return Some(hit(Rule::Lane02, What::Decisions(k.to_string())));
            }
            self.confinement(k, reach)
        };
        if self.kind.guards_protected()
            && self.protected.hits(k, reach, glob)
            && !self.exempt_covers(k, reach, glob, exact, st)
        {
            // The same deny either way. A write the exemption names, which only its shape keeps from it and no
            // later rule refuses, is told the shapes that pass: no owner act lifts this refusal, and none is needed.
            let what = if self.exempt_names(k, reach, glob) && rest().is_none() {
                What::ProtectedShape(k.to_string(), !bash)
            } else {
                What::Protected(k.to_string())
            };
            return Some(hit(Rule::Lane04, what));
        }
        rest()
    }

    /// Whether `protected_exempt` lifts R-LANE-04 from a write to `k` (specialists §9.3): only for a lane or fixer,
    /// only for a target whose key names every path it reaches (`exact`, a known cwd, the command's first segment,
    /// and nothing in the command that makes keys inexact: [`St::inexact`]), and only with strict containment
    /// ([`ExemptSet::covers`]). The other write rules still apply.
    fn exempt_covers(&self, k: &str, reach: Reach, glob: bool, exact: bool, st: &St) -> bool {
        exact && st.cwd_known && !st.inexact && st.segments <= 1 && self.exempt_names(k, reach, glob)
    }

    /// Whether the exemption's globs name a write to `k` whatever its shape: a lane's or a fixer's, and with strict
    /// containment. Only [`Self::exempt_covers`] lifts R-LANE-04; this only picks the words of its deny.
    fn exempt_names(&self, k: &str, reach: Reach, glob: bool) -> bool {
        matches!(self.kind, Kind::Lane | Kind::Fixer)
            && !self.exempt.is_empty()
            && self.exempt.covers(&self.protected, k, reach, glob)
    }

    /// Whether a read of `k` is refused. `reach` is [`Reach::Tree`] for a recursive read (`grep -r`, `cp -r`,
    /// `tar`, a Grep or Glob over a directory): an ancestor of a secret path is then a hit too.
    fn read_verdict(&self, k: &str, reach: Reach, glob: bool, _path_like: bool) -> Option<Hit> {
        // A device path or a share of this machine can name a secret under another spelling.
        if self.secret.hits(k, reach, glob) || (paths::opaque_key(k) && !self.secret.is_empty()) {
            return Some(hit(Rule::Path01, What::Secret(k.to_string())));
        }
        if self.kind.reviewer() {
            let blind = self.reviews.iter().chain(self.decisions.iter()).chain(self.ops.iter());
            for b in blind {
                if inside(k, b) {
                    return Some(hit(Rule::Rev02, What::ReviewRead(k.to_string())));
                }
            }
        }
        None
    }

    /// A tool's read or write of one path (`check_path`).
    pub(crate) fn path(&self, raw: &str, cwd: &Path, access: Access, canon: &dyn Fn(&Path) -> Option<PathBuf>) -> Out {
        let raw = raw.trim();
        if raw.is_empty() || paths::is_device(raw) {
            return Out::Allow;
        }
        let at = At {
            cwd: cwd.to_path_buf(),
            branch: None,
            canon,
            read: None,
        };
        let (path, unsure) = self.abs_checked(raw, cwd, &at);
        let k = key(&path);
        let glob = paths::has_glob_meta(raw);
        let st = St::new(cwd.to_path_buf());
        let found = match access {
            Access::Write => self
                .write_verdict(&k, Reach::File, glob, false, unsure.is_none(), &st)
                .or_else(|| {
                    unsure
                        .filter(|_| self.writes_guarded())
                        .map(|why| self.not_placed(raw, why))
                }),
            Access::Search => self.read_verdict(&k, Reach::Tree, glob, true),
            _ => self.read_verdict(&k, Reach::File, glob, true),
        };
        found.map_or(Out::Allow, Out::Deny)
    }

    fn redirects(&self, seg: &Seg, cwd: &Path, st: &St, at: &At) -> Out {
        for r in &seg.redirects {
            if let Some(h) = self.target(&r.target, Reach::File, r.writes(), seg.depth == 0, cwd, st, at) {
                return Out::Deny(h);
            }
        }
        Out::Allow
    }

    /// Checks one target word, written (`write`) or read. `exemptable` is false for a target of a nested command
    /// (`sh -c`, `$(...)`: a shell it starts may change directory first) and for one whose writer writes what
    /// something else names below it (an archive's members, which may redirect later ones through a link).
    #[allow(clippy::too_many_arguments)]
    fn target(
        &self,
        w: &Word,
        reach: Reach,
        write: bool,
        exemptable: bool,
        cwd: &Path,
        st: &St,
        at: &At,
    ) -> Option<Hit> {
        if paths::is_device(&w.text) || w.text.is_empty() {
            return None;
        }
        let Some(text) = self.literal(w) else {
            if write && self.writes_confined() {
                return Some(self.not_literal(&w.text));
            }
            return None;
        };
        if paths::is_device(&text) {
            return None;
        }
        let (path, unsure) = self.abs_checked(&text, cwd, at);
        let k = key(&path);
        if write {
            let exact = exemptable
                && unsure.is_none()
                && !w.brace
                && shell_exact(&w.text, w.glob)
                && shell_exact(&text, w.glob);
            self.write_verdict(&k, reach, w.glob, true, exact, st).or_else(|| {
                let why = unsure.or_else(|| self.unprovable(w));
                why.filter(|_| self.writes_guarded())
                    .map(|why| self.not_placed(&w.text, why))
            })
        } else {
            self.read_verdict(&k, reach, w.glob, true)
        }
    }

    /// Why a write target's key may not be every path the shell writes through it, when it may not (fail closed:
    /// the rules then cannot clear it): an extended glob, a glob component that may match `.` or `..` (`.?`, `.*`,
    /// a bracket first: dash and bash before 5.2 match them) or a glob before a `..` (the key resolves the `..`
    /// before the shell expands the glob, which may also match a link), a tilde the shell expands to another
    /// directory (`~-` is `$OLDPWD`, `~+`, `~user`, `~1`), or a `~` with the home directory unknown.
    fn unprovable(&self, w: &Word) -> Option<&'static str> {
        if w.extglob {
            return Some("an extended glob");
        }
        if w.glob {
            let mut globbed = false;
            for c in w.text.split(['/', '\\']) {
                let meta = paths::has_glob_meta(c);
                if meta && (c.starts_with('.') || c.starts_with('[')) {
                    return Some("a glob that may match `.` or `..`");
                }
                if c == ".." && globbed {
                    return Some("a glob before `..`");
                }
                globbed |= meta;
            }
        }
        if w.text.starts_with('~') && !w.first_quoted {
            let bare = w.text == "~" || w.text.starts_with("~/") || w.text.starts_with("~\\");
            if !bare {
                return Some("a tilde the shell expands to another directory");
            }
            if self.home().is_none() {
                return Some("`~` with the home directory unknown");
            }
        }
        None
    }

    /// The actors whose writes the rules confine or keep off protected paths: a write they cannot place is refused.
    fn writes_guarded(&self) -> bool {
        self.writes_confined() || self.kind.guards_protected()
    }

    /// A write target the rules cannot place: the confinement's rule for the actor ([`Self::not_literal`]'s).
    fn not_placed(&self, text: &str, why: &'static str) -> Hit {
        let rule = self.not_literal(text).rule;
        hit(rule, What::Unprovable(text.to_string(), why))
    }

    /// The actor's writes are confined to a root, so a target the check cannot read is refused.
    fn writes_confined(&self) -> bool {
        matches!(
            self.kind,
            Kind::Lane | Kind::Fixer | Kind::BriefWriter | Kind::Merger | Kind::Reviewer | Kind::Digest
        )
    }

    fn not_literal(&self, text: &str) -> Hit {
        let rule = match self.kind {
            Kind::Lane | Kind::Fixer | Kind::BriefWriter => Rule::Path02,
            Kind::Merger => Rule::Path03,
            Kind::Reviewer | Kind::Digest => Rule::Rev01,
            _ => Rule::Dynamic,
        };
        hit(rule, What::NotLiteral(text.to_string()))
    }

    fn written_paths(&self, seg: &Seg, name: &str, cwd: &Path, st: &St, at: &At) -> Out {
        for r in &seg.redirects {
            if let Some(h) = self.target(&r.target, Reach::File, r.writes(), seg.depth == 0, cwd, st, at) {
                return Out::Deny(h);
            }
        }
        let unpacks = EXTRACTORS.contains(&name) || name == "expand-archive";
        let targets = write_targets(seg, name);
        // The archive tools and the other writing programs are read alike from any shell; the other options are
        // sh's.
        if (seg.dialect == Dialect::Sh || PROGRAM_WRITERS.contains(&name) || OTHER_UNPACKERS.contains(&name))
            && self.writes_guarded()
        {
            let why = if other_unpack(&seg.words, name) || (!targets.is_empty() && archive_anywhere(&seg.words, name)) {
                Some("an archive whose members may name any path")
            } else if !targets.is_empty() && option_unplaced(&seg.words, name) {
                Some("an option whose path this check cannot place")
            } else {
                writer_unplaced(&seg.words, name)
            };
            if let Some(why) = why {
                return Out::Deny(self.not_placed(name, why));
            }
        }
        for (w, reach) in targets {
            if let Some(h) = self.target(&w, reach, true, !unpacks && seg.depth == 0, cwd, st, at) {
                return Out::Deny(h);
            }
        }
        for (link, src, kind) in link_pairs(seg, name) {
            // The link itself (the write tables hold it too, but not for every tool), then what it points to.
            let made = (link.clone(), Reach::Tree);
            for (w, reach) in std::iter::once(made).chain(self.link_targets(&link, &src, kind, cwd, at)) {
                if let Some(h) = self.target(&w, reach, true, false, cwd, st, at) {
                    return Out::Deny(h);
                }
            }
        }
        Out::Allow
    }

    /// What a link points to, as write targets: a write through a hard link changes that file, and one through a
    /// symbolic link or junction made earlier in the same command is not seen where it lands. A relative symbolic
    /// target is read from the link's directory: the link's parent, and the link itself when it names a path that
    /// exists (a directory: the link is then made inside it).
    fn link_targets(&self, link: &Word, src: &Word, kind: LinkKind, cwd: &Path, at: &At) -> Vec<(Word, Reach)> {
        let absolute = src.text.starts_with(['/', '\\', '~']) || src.text.as_bytes().get(1) == Some(&b':');
        match kind {
            LinkKind::Hard => return vec![(src.clone(), Reach::File)],
            LinkKind::FromCwd => return vec![(src.clone(), Reach::Tree)],
            LinkKind::Symbolic if absolute => return vec![(src.clone(), Reach::Tree)],
            LinkKind::Symbolic => {}
        }
        let l = link.text.trim_end_matches(['/', '\\']);
        let below = |dir: &str| Word {
            text: format!("{dir}/{}", src.text),
            dynamic: link.dynamic || src.dynamic,
            glob: link.glob || src.glob,
            ..src.clone()
        };
        let from_parent = match l.rfind(['/', '\\']) {
            Some(i) => below(&l[..i]),
            None => src.clone(),
        };
        let mut out = vec![(from_parent, Reach::Tree)];
        let exists = self
            .literal(link)
            .is_some_and(|t| (at.canon)(&self.abs(&t, cwd, at)).is_some());
        if exists {
            out.push((below(l), Reach::Tree));
        }
        out
    }

    fn read_paths(&self, seg: &Seg, name: &str, cwd: &Path, at: &At) -> Out {
        let skip = message_value_indexes(seg, name);
        let reach = if recursive_read(seg, name) {
            Reach::Tree
        } else {
            Reach::File
        };
        for (idx, w) in seg.words.iter().enumerate().skip(1) {
            if skip.contains(&idx) {
                continue;
            }
            let Some(candidate) = read_candidate(w, seg.dialect) else {
                continue;
            };
            let Some(text) = self.literal(&candidate) else {
                // `cat $CLAUDE_CONFIG_DIR/.credentials.json`: the prefix is unknown, the credential name is not.
                let base = candidate.text.rsplit(['/', '\\']).next().unwrap_or("");
                if !base.is_empty() && !base.contains('$') && self.secret.basename_hits(base) {
                    return Out::Deny(hit(Rule::Path01, What::Secret(candidate.text.clone())));
                }
                continue;
            };
            if paths::is_device(&text) {
                continue;
            }
            let k = key(&self.abs(&text, cwd, at));
            if let Some(h) = self.read_verdict(&k, reach, candidate.glob, path_like(&text)) {
                return Out::Deny(h);
            }
        }
        Out::Allow
    }

    // ---- role-specific rules -----------------------------------------------------------------------------------

    fn background(&self, seg: &Seg, segs: &[Seg], i: usize, name: &str) -> Out {
        if !self.kind.subagent() {
            return Out::Allow;
        }
        if seg.detached {
            return Out::Deny(hit(Rule::Lane01, What::Detached(name.to_string())));
        }
        if matches!(name, "disown" | "start-job" | "sajb" | "start-threadjob") {
            return Out::Deny(hit(Rule::Lane01, What::Detached(name.to_string())));
        }
        if seg.sep == Sep::Background {
            let waited = segs[i + 1..].iter().any(|s| {
                s.depth <= seg.depth
                    && s.words
                        .first()
                        .is_some_and(|w| matches!(command_name(&w.text).as_str(), "wait" | "wait-job" | "receive-job"))
            });
            if !waited {
                return Out::Deny(hit(Rule::Lane01, What::BackgroundOp));
            }
        }
        Out::Allow
    }

    fn reviewer_command(&self, seg: &Seg, argv: &[String], name: &str) -> Out {
        let deny = |what: &str| Out::Deny(hit(Rule::Rev01, What::NotAllowed(what.to_string())));
        // The Read ops withheld from reviewers, first, on any reading of the options before the op's words: the
        // permissive match lets an option take the next word as its value or not, so `caster --config status
        // specialist show` is denied here whatever the global options are. The allowlist below reads the real op.
        if let Some(p) = self.withheld_commands.iter().find(|p| matches_prefix(argv, p)) {
            return deny(&p.join(" "));
        }
        // A configured test command, exactly as configured; where it runs is `reviewer_program`'s.
        if self.test_command(seg).is_some() {
            return Out::Allow;
        }
        if let Some(out) = self.reviewer_op(seg, name) {
            return out;
        }
        let flags = || argv.iter().skip(1).filter(|a| a.starts_with('-'));
        let ok = match seg.dialect {
            Dialect::Pwsh => PWSH_READ.contains(&name),
            _ => SH_READ.contains(&name),
        };
        if !ok {
            return deny(name);
        }
        let bad = match name {
            "find" => argv.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir" | "-fprint" | "-fprint0" | "-fprintf" | "-fls"
                )
            }),
            // GNU sort takes unique prefixes of its long options; Windows `sort.exe` writes with `/o`. In
            // PowerShell the bare word `sort` is the `Sort-Object` alias, which cannot write.
            "sort" if !(seg.dialect == Dialect::Pwsh && argv[0].eq_ignore_ascii_case("sort")) => {
                argv.iter().skip(1).any(|a| {
                    let lower = a.to_lowercase();
                    long_prefix(a, "output", 1)
                        || long_prefix(a, "compress-program", 2)
                        || (a.starts_with('-') && !a.starts_with("--") && a.contains('o'))
                        || lower == "/o"
                        || lower == "/output"
                        || lower.starts_with("/o:")
                })
            }
            "rg" => flags().any(|a| {
                a == "--pre" || a.starts_with("--pre=") || a == "--hostname-bin" || a.starts_with("--hostname-bin=")
            }),
            "file" => flags().any(|a| long_prefix(a, "compile", 2) || (!a.starts_with("--") && a.contains('C'))),
            "uniq" => argv.iter().skip(1).filter(|a| !a.starts_with('-')).count() > 1,
            // `printf -v 'a[$(cmd)]'`: bash evaluates an array subscript of the variable it assigns, running `cmd`.
            "printf" if seg.dialect == Dialect::Sh => flags().any(|a| a.starts_with("-v")),
            // Without a script block, `ForEach-Object Delete` calls the method on every input object.
            "foreach-object" | "foreach" | "%" if seg.dialect == Dialect::Pwsh => seg.words.iter().skip(1).any(|w| {
                let flag = w.text.to_lowercase();
                let known =
                    !w.quoted && flag.len() >= 2 && ["-begin", "-process", "-end"].iter().any(|f| f.starts_with(&flag));
                !w.block && !known
            }),
            _ => false,
        };
        if bad {
            return deny(&argv.join(" "));
        }
        Out::Allow
    }

    /// The reviewer's verdict on a command of the CLI whose ops `read_commands` lists, or `None` for any other
    /// command. The op is the one that CLI runs: the line is read past the global options (`global_flags`), each with
    /// its value, so `caster --config status lane commit` runs `lane commit`, not `status`. Allowed when a listed
    /// op's words come first; denied when the reading stops before they could (an option not listed, a value
    /// missing, `--`, a word that may split), because the op is then not known.
    fn reviewer_op(&self, seg: &Seg, name: &str) -> Option<Out> {
        let mut listed = self
            .read_commands
            .iter()
            .filter(|p| p.first().is_some_and(|n| command_name(n) == name))
            .map(|p| &p[1..])
            .peekable();
        listed.peek()?;
        let line = read_cli(seg, self.global_flags);
        let mut unread = None;
        for op in listed {
            if line.words.len() >= op.len() && line.words[..op.len()] == *op {
                return Some(Out::Allow);
            }
            if let Some((word, why)) = &line.stop
                && op.starts_with(&line.words)
            {
                unread = Some(hit(Rule::Rev01, What::CliUnread(word.clone(), why)));
            }
        }
        unread.map(Out::Deny)
    }

    /// An environment prefix can make a read-only command run another program (`GIT_EXTERNAL_DIFF`, `PAGER`,
    /// `RIPGREP_CONFIG_PATH`, `PATH`), so a reviewer sets only locale and display variables. A configured test
    /// command also takes the variables its configured text sets, with the same values, and no other: a prefix such
    /// as `RUSTC_WRAPPER`, `NODE_OPTIONS` or `PATH` would run a program the reviewer wrote.
    fn reviewer_env(&self, seg: &Seg) -> Out {
        let test = self.test_command(seg);
        let set_by_test =
            |k: &String, v: &String| test.is_some_and(|t| t.env.iter().any(|(tk, tv)| tk == k && tv == v));
        match seg.env.iter().find(|(k, v)| !reviewer_env_ok(k) && !set_by_test(k, v)) {
            Some((k, _)) => Out::Deny(hit(Rule::Rev01, What::ReviewerEnv(k.clone()))),
            None => Out::Allow,
        }
    }

    /// The configured test command a segment is, exactly as configured: the same words in the same order, none of
    /// them computed, under the same wrappers. Another argument (`--manifest-path`, `--config`, `-- --logfile`) or
    /// another spelling of the program (`cargo.exe`, a path) is not the configured command.
    fn test_command(&self, seg: &Seg) -> Option<&TestSeg> {
        self.tests.iter().find(|t| {
            seg.words.len() == t.words.len()
                && seg.words.iter().zip(&t.words).all(|(w, t)| !w.dynamic && w.text == *t)
                && seg.wrappers == t.wrappers
        })
    }

    /// Whether a key is inside a scratch dir (`build/` under a root), where a reviewer can write.
    fn in_scratch(&self, k: &str) -> bool {
        self.roots.iter().any(|r| inside(k, &format!("{r}/build")))
    }

    /// R-REV-01 (SEC.d): an allowlisted command runs only as the command it names. Every program of the segment, its
    /// wrappers' and its own, is named by its bare name (`cat`, `git.exe`; not `build/x/cat.cmd`, `./cat`, `cat.sh`
    /// or `C:cat`), and each is looked up on PATH: not by cmd, `start` or `Start-Process`, which search the current
    /// directory first (only cmd's internal commands run under cmd), and not by a package or build runner (`npx`,
    /// `npm exec`, `cargo run`), which runs a package's or the project's binary. A program, the wrappers' included,
    /// does not run from a scratch dir or from a directory the command no longer shows (a relative PATH entry, or a
    /// config the program reads from its directory, such as a repository's, could be the reviewer's own there), and
    /// git and the allowlisted CLI are not pointed at a scratch dir. A configured test command is exempt from the
    /// name rules (its text is the owner's) and runs from a known directory inside the lane worktree, outside the
    /// scratch dirs. Runs after the allowlist allowed the segment.
    fn reviewer_program(&self, seg: &Seg, name: &str, cwd: &Path, st: &St, at: &At) -> Out {
        let Some(first) = seg.words.first() else {
            return Out::Allow;
        };
        let deny = |word: &str, why: &'static str| Out::Deny(hit(Rule::Rev01, What::ByName(word.to_string(), why)));
        let here = key(cwd);
        if self.test_command(seg).is_some() {
            if self.in_scratch(&here) {
                return deny(&first.text, RUNS_IN_SCRATCH);
            }
            if let Some(w) = &self.worktree
                && (!st.cwd_known || !inside(&here, w))
            {
                return Out::Deny(hit(
                    Rule::Rev01,
                    What::NotAllowed(format!("{} outside the lane worktree", seg.argv().join(" "))),
                ));
            }
            return Out::Allow;
        }
        let programs: Vec<&str> = seg
            .wrappers
            .iter()
            .map(String::as_str)
            .chain([first.text.as_str()])
            .collect();
        if let Some(w) = programs.iter().find(|w| !bare_name(w)) {
            return deny(w, NAMED_BY_PATH);
        }
        // SEC.c2: `xargs` puts its input among the words (an option such as `rg --pre=<program>` too), `busybox` runs
        // its own applet and `wsl` a Linux program, neither the one on PATH.
        if let Some(w) = seg
            .wrappers
            .iter()
            .find(|w| HIDING_WRAPPERS.contains(&command_name(w).as_str()))
        {
            return Out::Deny(hit(Rule::Rev01, What::NotAllowed(w.clone())));
        }
        for (i, w) in seg.wrappers.iter().enumerate() {
            let child = programs[i + 1];
            match command_name(w).as_str() {
                "cmd" => {
                    let internal =
                        i + 1 == seg.wrappers.len() && seg.dialect == Dialect::Cmd && CMD_INTERNAL.contains(&name);
                    if !internal {
                        return deny(child, LOOKED_UP_HERE);
                    }
                }
                "start" | "start-process" | "saps" => return deny(child, LOOKED_UP_HERE),
                n if PATH_WRAPPERS.contains(&n) => {}
                _ => return deny(child, RUN_BY_RUNNER),
            }
        }
        let builtin = match seg.dialect {
            Dialect::Sh => SH_BUILTINS.contains(&name),
            Dialect::Pwsh => PWSH_READ.contains(&name) && !PWSH_NATIVE_ON_UNIX.contains(&name),
            Dialect::Cmd => CMD_INTERNAL.contains(&name),
        };
        let external = !builtin
            || seg
                .wrappers
                .iter()
                .any(|w| !SH_BUILTIN_WRAPPERS.contains(&command_name(w).as_str()));
        if !external {
            return Out::Allow;
        }
        if self.in_scratch(&here) {
            return deny(&first.text, RUNS_IN_SCRATCH);
        }
        if !st.cwd_known && st.cwd_lost_other {
            return Out::Deny(hit(Rule::Rev01, What::ReviewerCwd(first.text.clone(), st.cwd_why)));
        }
        // Git and the allowlisted CLI read their repository, project or config from where they are pointed.
        let bases = if name == "git" {
            git_bases(seg)
        } else if self
            .read_commands
            .iter()
            .any(|p| p.first().is_some_and(|n| command_name(n) == name))
        {
            cli_bases(seg, self.global_flags)
        } else {
            Vec::new()
        };
        let mut dir = cwd.to_path_buf();
        for (moves, w) in bases {
            let Some(text) = self.literal(&w).filter(|_| !splits(&w, seg.dialect)) else {
                return deny(&w.text, BASE_COMPUTED);
            };
            let path = self.abs(&text, &dir, at);
            if self.in_scratch(&key(&path)) {
                return deny(&w.text, BASE_IN_SCRATCH);
            }
            if moves {
                dir = path;
            }
        }
        Out::Allow
    }

    fn context_guard(&self, seg: &Seg, segs: &[Seg], i: usize, name: &str) -> Out {
        if self.kind != Kind::Orchestrator || self.ctx_guard == GuardMode::Off {
            return Out::Allow;
        }
        if !matches!(name, "cat" | "type" | "get-content" | "gc" | "less" | "more" | "bat") {
            return Out::Allow;
        }
        let log = seg
            .words
            .iter()
            .skip(1)
            .find(|w| !w.text.starts_with('-') && w.text.to_lowercase().ends_with(".log"));
        match log {
            Some(w) if !output_contained(segs, i) => self.ctx(What::LogRead(w.text.clone())),
            _ => Out::Allow,
        }
    }

    fn ctx(&self, what: What) -> Out {
        match self.ctx_guard {
            GuardMode::Warn => Out::Ask(hit(Rule::Ctx01, what)),
            GuardMode::Off => Out::Allow,
            _ => Out::Deny(hit(Rule::Ctx01, what)),
        }
    }

    fn context_git(&self, sub: &str, call: &GitCall, segs: &[Seg], i: usize) -> Out {
        if self.kind != Kind::Orchestrator || self.ctx_guard == GuardMode::Off || output_contained(segs, i) {
            return Out::Allow;
        }
        let written: Vec<String> = call
            .args
            .iter()
            .filter_map(|a| match a {
                GitArg::Unknown { written, .. } => Some(written.clone()),
                GitArg::Opt { name, letter, .. } => Some(match letter {
                    Some(c) => format!("-{c}"),
                    None => format!("--{name}"),
                }),
                _ => None,
            })
            .collect();
        let has = |opts: &[&str]| {
            written.iter().any(|w| {
                opts.iter()
                    .any(|o| w == o || (o.starts_with("--") && w.starts_with(&format!("{o}="))))
            })
        };
        const SUMMARY: &[&str] = &[
            "--stat",
            "--numstat",
            "--shortstat",
            "--dirstat",
            "--name-only",
            "--name-status",
            "--quiet",
            "--exit-code",
            "--compact-summary",
            "--summary",
            "--raw",
            "--check",
            "--no-patch",
            "-s",
        ];
        const PATCH: &[&str] = &[
            "-p",
            "-u",
            "--patch",
            "--patch-with-stat",
            "--patch-with-raw",
            "--cc",
            "--unified",
        ];
        let patch_flag = has(PATCH) || written.iter().any(|w| w.starts_with("-U") || w.starts_with("-L"));
        match sub {
            "diff" => {
                if has(SUMMARY) && !patch_flag {
                    return Out::Allow;
                }
                self.ctx(What::BulkDiff("git diff".into()))
            }
            "show" => {
                let blob = call.positionals().iter().any(|p| p.contains(':'));
                if (has(SUMMARY) && !patch_flag) || (blob && !patch_flag) {
                    return Out::Allow;
                }
                self.ctx(What::BulkDiff("git show".into()))
            }
            "log" | "whatchanged" => {
                if patch_flag || written.iter().any(|w| w == "-c") {
                    return self.ctx(What::BulkDiff(format!("git {sub} -p")));
                }
                Out::Allow
            }
            "stash" => {
                if call.positionals().first() == Some(&"show") && patch_flag {
                    return self.ctx(What::BulkDiff("git stash show -p".into()));
                }
                Out::Allow
            }
            _ => Out::Allow,
        }
    }

    fn project_rules(&self, seg: &Seg, name: &str) -> Out {
        if self.deny_bash.is_empty() {
            return Out::Allow;
        }
        let skip = message_value_indexes(seg, name);
        let text = seg
            .words
            .iter()
            .enumerate()
            .filter(|(i, _)| !skip.contains(i))
            .map(|(_, w)| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        for rule in self.deny_bash {
            let Ok(re) = regex::Regex::new(&rule.pattern) else {
                continue;
            };
            if !re.is_match(&text) {
                continue;
            }
            let spared = rule
                .unless
                .as_deref()
                .and_then(|u| regex::Regex::new(u).ok())
                .is_some_and(|u| u.is_match(&text));
            if !spared {
                return Out::Deny(hit(Rule::Proj, What::Project(rule.id.clone(), rule.reason.clone())));
            }
        }
        Out::Allow
    }
}

struct St {
    /// The directory the next segment runs in: exact while `cwd_known`, else the likeliest one.
    cwd: PathBuf,
    cwd_known: bool,
    /// Why the cwd is not known, for the deny.
    cwd_why: &'static str,
    /// The cwd was lost for a reason other than CDPATH (whose guess, the literal target, an allowlisted role may still
    /// run from): a later loss counts even when an earlier CDPATH one set `cwd_why`.
    cwd_lost_other: bool,
    nest: u8,
    /// A key of this command may name other paths than the shell reaches: the command (or one it runs) holds an
    /// extended glob (`+(.)`, `!(x)`, which the lexer ends at its parenthesis), a .NET change of the current
    /// directory, or a segment that runs in another directory (`env -C`, `-WorkingDirectory`). No later write
    /// target gets the exemption.
    inexact: bool,
    /// The segments met so far, nested ones included. Only the first one's write targets get the exemption: an
    /// earlier segment can change directory in ways no key shows (`cd` with `CDPATH`, `source`, a function,
    /// `builtin cd`, a computed command name), and a nested one runs after its wrapper.
    segments: u32,
}

impl St {
    fn new(cwd: PathBuf) -> St {
        St {
            cwd,
            cwd_known: true,
            cwd_why: "",
            cwd_lost_other: false,
            nest: 0,
            inexact: false,
            segments: 0,
        }
    }

    /// From here on the cwd is only a guess.
    fn lose_cwd(&mut self, why: &'static str) {
        if why != CWD_CDPATH && !self.cwd_lost_other {
            self.cwd_lost_other = true;
            if !self.cwd_known && self.cwd_why == CWD_CDPATH {
                self.cwd_why = why;
            }
        }
        if self.cwd_known {
            self.cwd_known = false;
            self.cwd_why = why;
        }
    }
}

/// Why the cwd stops being known (St::lose_cwd).
const CWD_POPD: &str = "`popd` or `cd -` goes back to a directory this command does not show";
const CWD_COMPUTED: &str = "the directory a `cd` names is computed when the command runs";
const CWD_CDPATH: &str =
    "`cd` or `pushd` with a name that does not start with `/`, `./` or `../` may go elsewhere through CDPATH";
const CWD_MISSING: &str =
    "the directory of a `cd` does not exist yet, so the `cd` may fail and leave the cwd as it was";
const CWD_SCOPED: &str =
    "a `cd` inside `( )`, a pipeline, a compound command or a nested shell may not outlast it, or may not run";
const CWD_LINK: &str = "a `cd` through a link and `..` lands elsewhere than its path reads";
const CWD_SOURCE: &str = "`source` or `.` runs a script in this shell, which may change directory";
const CWD_FUNCTION: &str = "a function defined in this command may change directory when it is called";
const CWD_GIT_RUNS: &str = "a command git runs (a `!` alias, `rebase --exec`, `submodule foreach`, `bisect run`) works \
                            from the top of the work tree or a submodule";

/// Whether a command's text may make its keys inexact for the exemption: an extended glob's opener, which a shell
/// with `extglob` set expands, or a .NET change of the current directory.
fn inexact_text(command: &str) -> bool {
    ["?(", "*(", "+(", "@(", "!("].iter().any(|o| command.contains(o))
        || command.to_ascii_lowercase().contains("currentdirectory")
}

/// Whether a shell write target reaches only what its key names, for the exemption (specialists §9.3). Not when the
/// text holds a brace expansion (`{a,../x}`, which the lexer leaves as text), an extended glob (`@(..)`, `+(.)`) or
/// a tilde the shell may expand (`~-` is `$OLDPWD`, `~+`, `~N`); nor, for a glob, when a component may match `.` or
/// `..` (`.?`, `.*`, a bracket first: dash and bash before 5.2 match them) or sits beside a `..`, since the key
/// resolves `..` before the shell expands the glob.
fn shell_exact(text: &str, glob: bool) -> bool {
    if text.contains(['{', '(']) || text.starts_with('~') || text.contains("=~") || text.contains(":~") {
        return false;
    }
    !glob
        || text
            .split(['/', '\\'])
            .all(|c| c != ".." && !(paths::has_glob_meta(c) && (c.starts_with('.') || c.starts_with('['))))
}

fn seg_word_dynamic(seg: &Seg, text: &str) -> bool {
    seg.words.iter().any(|w| w.text == text && w.dynamic)
}

/// Single-quotes a word for sh.
pub(crate) fn quote_sh(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The protected, secret and exempt pattern sets of a spec, compiled once per spec and process: building them
/// compiles a glob matcher per pattern and root, which would otherwise cost every `check_bash_with` and `check_path`
/// call far more than the check itself (the in-process budget of architecture §10.4). Each set is keyed by
/// everything it is built from, so an edited spec compiles its own.
fn compiled_sets(
    p: &PolicySpec,
    home: Option<&Path>,
    roots: &[String],
    status: &[String],
) -> (Arc<PatternSet>, Arc<PatternSet>, Arc<ExemptSet>) {
    static PROTECTED: OnceLock<Mutex<HashMap<String, Arc<PatternSet>>>> = OnceLock::new();
    static SECRET: OnceLock<Mutex<HashMap<String, Arc<PatternSet>>>> = OnceLock::new();
    static EXEMPT: OnceLock<Mutex<HashMap<String, Arc<ExemptSet>>>> = OnceLock::new();
    let protected = cached(&PROTECTED, format!("{:?}", (roots, &p.protected_paths, status)), || {
        let mut set = PatternSet::default();
        for root in roots {
            for pat in &p.protected_paths {
                set.add_under(root, pat);
            }
        }
        for path in status {
            set.add(&globset::escape(path));
        }
        set
    });
    let secret = cached(&SECRET, format!("{:?}", (roots, &p.secret_paths, home)), || {
        secret_set(&p.secret_paths, home, roots)
    });
    // Its own cache, keyed by the exempt list: a spec without one never meets another spec's exemption.
    let exempt = cached(&EXEMPT, format!("{:?}", (roots, &p.protected_exempt)), || {
        let mut set = ExemptSet::default();
        for root in roots {
            for pat in &p.protected_exempt {
                set.add_under(root, pat);
            }
        }
        set
    });
    (protected, secret, exempt)
}

/// The set under `key`, built by `build` on a miss. A process meets a handful of specs at most; past 64 the
/// cache starts over.
fn cached<T>(cache: &OnceLock<Mutex<HashMap<String, Arc<T>>>>, key: String, build: impl FnOnce() -> T) -> Arc<T> {
    const MAX_SPECS: usize = 64;
    let cache = cache.get_or_init(Default::default);
    let lock = || cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(set) = lock().get(&key) {
        return set.clone();
    }
    let set = Arc::new(build());
    let mut map = lock();
    if map.len() >= MAX_SPECS {
        map.clear();
    }
    map.insert(key, set.clone());
    set
}

fn secret_set(patterns: &[String], home: Option<&Path>, roots: &[String]) -> PatternSet {
    let mut set = PatternSet::default();
    for pat in patterns {
        let pat = pat.trim();
        if pat.is_empty() {
            continue;
        }
        let expanded = paths::expand_home(pat, home);
        let expanded = paths::msys_to_native(&expanded).replace('\\', "/");
        let absolute = Path::new(&expanded).is_absolute()
            || expanded.starts_with('/')
            || (expanded.len() > 1 && expanded.as_bytes()[1] == b':');
        if absolute || expanded.starts_with("**/") {
            set.add(&expanded);
        } else if !expanded.contains('/') {
            set.add(&format!("**/{expanded}"));
        } else {
            for root in roots {
                set.add_under(root, &expanded);
            }
        }
    }
    set
}

/// `$HOME`, `${HOME}`, `$USERPROFILE`, `$env:USERPROFILE`, `%USERPROFILE%` and `~` at the start of a path.
fn expand_home_vars(text: &str, home: Option<&Path>) -> String {
    let Some(home) = home else {
        return text.to_string();
    };
    const PREFIXES: &[&str] = &[
        "${HOME}",
        "$HOME",
        "${USERPROFILE}",
        "$USERPROFILE",
        "$env:HOME",
        "$env:USERPROFILE",
        "%USERPROFILE%",
        "~",
    ];
    for p in PREFIXES {
        if text.len() >= p.len() && text.is_char_boundary(p.len()) && text[..p.len()].eq_ignore_ascii_case(p) {
            let rest = &text[p.len()..];
            if rest.is_empty() || rest.starts_with(['/', '\\']) {
                return format!("{}{}", home.to_string_lossy(), rest);
            }
        }
    }
    text.to_string()
}

/// `dest/<name of src>`: where a copy of `src` lands when `dest` is a directory. `None` when the source has no
/// name of its own (`.`, `..`, `dir/.`).
fn below(dest: &Word, src: &Word) -> Option<Word> {
    let base = src
        .text
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    if base.is_empty() || base == "." || base == ".." || src.text.ends_with("/.") {
        return None;
    }
    Some(Word {
        text: format!("{}/{base}", dest.text.trim_end_matches(['/', '\\'])),
        dynamic: dest.dynamic || src.dynamic,
        glob: dest.glob || src.glob,
        ..dest.clone()
    })
}

fn path_like(t: &str) -> bool {
    let b = t.as_bytes();
    t.starts_with(['/', '\\', '~'])
        || t.contains('/')
        || t.contains('\\')
        || t == ".."
        || (b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic())
}

/// The word, or its `--opt=value` value, when it may name a path to read.
fn read_candidate(w: &Word, dialect: Dialect) -> Option<Word> {
    let t = w.text.as_str();
    if t.is_empty() || t.contains("://") || is_scp_like(t) {
        return None;
    }
    if t.starts_with('-') && !w.first_quoted {
        let value = if t.starts_with("--") {
            t.split_once('=').map(|(_, v)| v)
        } else if dialect == Dialect::Pwsh {
            t.split_once(':').map(|(_, v)| v)
        } else {
            None
        }?;
        if value.is_empty() {
            return None;
        }
        return Some(Word {
            text: value.to_string(),
            ..w.clone()
        });
    }
    if dialect == Dialect::Cmd && t.starts_with('/') && (t.len() <= 4 || t.contains(':')) {
        return None;
    }
    // A quoted `~` is not expanded by sh, so `"~/x is a path"` is text, not a home path.
    let home = t.starts_with('~') && !(w.first_quoted && dialect == Dialect::Sh);
    let absolute = path_like(t) && (home || t.starts_with(['/', '\\']) || t.as_bytes().get(1) == Some(&b':'));
    if t.chars().any(char::is_whitespace) && !absolute {
        return None;
    }
    Some(w.clone())
}

fn is_scp_like(t: &str) -> bool {
    match (t.find('@'), t.find(':')) {
        (Some(a), Some(c)) => a > 0 && c > a + 1 && !t[..c].contains('/'),
        _ => false,
    }
}

/// Word indexes that are git message values (`-m`, `--message`, `-F`, `--file`): data, never paths or flags.
fn message_value_indexes(seg: &Seg, name: &str) -> Vec<usize> {
    if name != "git" {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 1;
    while i < seg.words.len() {
        let t = seg.words[i].text.as_str();
        if t == "--" {
            break;
        }
        if matches!(t, "-m" | "--message" | "-F" | "--file") {
            out.push(i + 1);
            i += 2;
            continue;
        }
        if t.starts_with("--message=") || t.starts_with("--file=") {
            out.push(i);
        } else if t.starts_with('-') && !t.starts_with("--") && t.len() > 2 {
            // A bundle that ends with a value-taking letter takes the next word; with text after it, the rest.
            let body = &t[1..];
            if let Some(pos) = body.find(['m', 'F']) {
                if pos + 1 == body.len() {
                    out.push(i + 1);
                    i += 2;
                    continue;
                }
                out.push(i);
            }
        }
        i += 1;
    }
    out
}

/// The files a command writes, as the lexer identifies them (redirections are handled separately).
fn write_targets(seg: &Seg, name: &str) -> Vec<(Word, Reach)> {
    let words = &seg.words;
    let mut out = match seg.dialect {
        Dialect::Pwsh => pwsh_write_targets(words, name),
        Dialect::Cmd => cmd_write_targets(words, name),
        Dialect::Sh => sh_write_targets(words, name),
    };
    // SEC.c: tar's archive defaults to `$TAPE`, which an environment prefix may name.
    if matches!(name, "tar" | "bsdtar" | "gtar")
        && let Some((_, tape)) = seg.env.iter().rev().find(|(k, _)| k == "TAPE")
    {
        out.push((
            Word {
                dynamic: tape.contains(['$', '`']),
                ..Word::lit(tape.clone())
            },
            Reach::File,
        ));
    }
    out
}

/// Positional arguments, skipping options and the values of the options in `with_value`.
fn positionals<'w>(words: &'w [Word], with_value: &[&str]) -> Vec<&'w Word> {
    let mut out = Vec::new();
    let mut i = 1;
    let mut end = false;
    while i < words.len() {
        let w = &words[i];
        let t = w.text.as_str();
        if !end && t == "--" {
            end = true;
            i += 1;
            continue;
        }
        if !end && t.len() > 1 && t.starts_with('-') && !w.first_quoted {
            let takes = with_value
                .iter()
                .any(|o| t == *o || (!o.starts_with("--") && t.starts_with(o) && t.len() > o.len() && false));
            i += if takes { 2 } else { 1 };
            continue;
        }
        out.push(w);
        i += 1;
    }
    out
}

/// The first value of an option ([`opt_values`]).
fn opt_value(words: &[Word], short: &str, long: &str) -> Option<Word> {
    opt_values(words, short, long).into_iter().next()
}

/// A GNU long option as written, whole or abbreviated (getopt takes any prefix that names one option: `--direc` is
/// `--directory`, and an ambiguous one is an error that writes nothing): `Some` with the value after its `=`, if
/// any, when `t` is `long`.
fn long_opt<'t>(t: &'t str, long: &str) -> Option<Option<&'t str>> {
    let (name, value) = match t.split_once('=') {
        Some((n, v)) => (n, Some(v)),
        None => (t, None),
    };
    (name.len() > 2 && name.starts_with("--") && long.starts_with("--") && long.starts_with(name)).then_some(value)
}

/// Whether `letter` sits in a word of bundled short options after its first letter (`-rt dir`, `-xvC dir`), where
/// whether it or an earlier letter takes the value depends on the program's own option table. Not `-t.caster`,
/// which is `-t` with its value attached ([`opt_values`]).
fn tangled(words: &[Word], letter: char) -> bool {
    words.iter().skip(1).take_while(|w| w.text != "--").any(|w| {
        let t = w.text.as_str();
        t.len() > 2
            && t.starts_with('-')
            && !t.starts_with("--")
            && !t[1..].starts_with(letter)
            && t[2..].contains(letter)
    })
}

/// The values of a short option bundled after other letters (`-sLo file`, `-qO-`): the rest of the word after the
/// letter, else the next word. Read as if no earlier letter took the value, so it may be a word that names no
/// path: only for tools whose targets add checks and replace none.
fn cluster_values(words: &[Word], letter: char) -> Vec<Word> {
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate().skip(1) {
        let t = w.text.as_str();
        if t == "--" {
            break;
        }
        if !(t.len() > 2 && t.starts_with('-') && !t.starts_with("--") && !t[1..].starts_with(letter)) {
            continue;
        }
        if let Some(k) = t[2..].find(letter) {
            let rest = &t[2 + k + letter.len_utf8()..];
            if rest.is_empty() {
                out.extend(words.get(i + 1).cloned());
            } else {
                out.push(Word {
                    text: rest.to_string(),
                    ..w.clone()
                });
            }
        }
    }
    out
}

/// [`opt_values`], and the values of the short option bundled after other letters ([`cluster_values`]: `-fo file`,
/// `-sd dir`), for the tools whose targets only add checks (SEC.c).
fn opt_all(words: &[Word], short: &str, long: &str) -> Vec<Word> {
    let mut out = opt_values(words, short, long);
    if short.len() == 2
        && let Some(letter) = short.chars().nth(1)
    {
        out.extend(cluster_values(words, letter));
    }
    out
}

fn has_short(words: &[Word], letters: &str, longs: &[&str]) -> bool {
    words.iter().skip(1).any(|w| {
        let t = w.text.as_str();
        longs.iter().any(|l| long_opt(t, l).is_some())
            || (t.starts_with('-') && !t.starts_with("--") && t[1..].chars().any(|c| letters.contains(c)))
    })
}

fn sh_write_targets(words: &[Word], name: &str) -> Vec<(Word, Reach)> {
    let all = |pos: Vec<&Word>, reach: Reach| pos.into_iter().map(|w| (w.clone(), reach)).collect::<Vec<_>>();
    match name {
        "rm" => {
            let reach = if has_short(words, "rR", &["--recursive"]) {
                Reach::Tree
            } else {
                Reach::File
            };
            all(positionals(words, &[]), reach)
        }
        "rmdir" | "shred" | "unlink" => all(positionals(words, &[]), Reach::File),
        "mkdir" => all(positionals(words, &["-m", "--mode"]), Reach::File),
        "touch" => all(
            positionals(words, &["-d", "-t", "-r", "--date", "--reference"]),
            Reach::File,
        ),
        "tee" => all(positionals(words, &[]), Reach::File),
        "truncate" => all(positionals(words, &["-s", "-r", "--size", "--reference"]), Reach::File),
        "cp" | "mv" | "install" | "rsync" | "scp" => {
            let value_opts: &[&str] = &["-t", "--target-directory", "-S", "--suffix", "-m", "-o", "-g", "-e"];
            let pos = positionals(words, value_opts);
            let mut out = Vec::new();
            // What a copy can write: the destination itself, and below a destination directory each source's
            // name (a whole tree for `mv` and a recursive copy). rsync and scp copy a dir's contents: any of it.
            let exact = matches!(name, "cp" | "mv" | "install");
            let tree = name == "mv" || has_short(words, "rRa", &["--recursive", "--archive"]);
            let src_reach = if tree { Reach::Tree } else { Reach::File };
            let into = |out: &mut Vec<(Word, Reach)>, dest: &Word, sources: &[&Word], dir_only: bool| {
                if !exact {
                    out.push((dest.clone(), Reach::Tree));
                    return;
                }
                if !dir_only {
                    out.push((dest.clone(), src_reach));
                }
                for src in sources {
                    match below(dest, src) {
                        Some(w) => out.push((w, src_reach)),
                        None => out.push((dest.clone(), Reach::Tree)),
                    }
                }
            };
            // `cp -l` and `cp -s` link instead of copying: what they link to is written through the links.
            let linked = name == "cp" && has_short(words, "ls", &["--link", "--symbolic-link"]);
            let source_reach = if has_short(words, "s", &["--symbolic-link"]) {
                Reach::Tree
            } else {
                src_reach
            };
            if let Some(dest) = opt_value(words, "-t", "--target-directory") {
                if name == "mv" {
                    out.extend(pos.iter().map(|w| ((*w).clone(), Reach::Tree)));
                }
                if linked {
                    out.extend(pos.iter().map(|w| ((*w).clone(), source_reach)));
                }
                into(&mut out, &dest, &pos, true);
            } else if name == "install" && has_short(words, "d", &["--directory"]) {
                out.extend(pos.iter().map(|w| ((*w).clone(), Reach::File)));
            } else if pos.len() >= 2 {
                let (sources, dest) = pos.split_at(pos.len() - 1);
                if name == "mv" {
                    out.extend(sources.iter().map(|w| ((*w).clone(), Reach::Tree)));
                }
                if linked {
                    out.extend(sources.iter().map(|w| ((*w).clone(), source_reach)));
                }
                into(&mut out, dest[0], sources, false);
            }
            out
        }
        // The link, a tree since a link may stand for a directory; what it points to is `link_pairs`'.
        "ln" | "link" => {
            let mut out: Vec<(Word, Reach)> = Vec::new();
            for (link, _, _) in sh_links(words, name) {
                if !out.iter().any(|(w, _)| w.text == link.text) {
                    out.push((link, Reach::Tree));
                }
            }
            out
        }
        "sed" => sed_targets(words),
        "dd" => words
            .iter()
            .skip(1)
            .filter_map(|w| {
                w.text.strip_prefix("of=").map(|t| {
                    (
                        Word {
                            text: t.to_string(),
                            ..w.clone()
                        },
                        Reach::File,
                    )
                })
            })
            .collect(),
        "chmod" | "chown" | "chgrp" => {
            let reach = if has_short(words, "R", &["--recursive"]) {
                Reach::Tree
            } else {
                Reach::File
            };
            let reference = words.iter().any(|w| w.text.starts_with("--reference"));
            let pos = positionals(words, &[]);
            all(pos.into_iter().skip(usize::from(!reference)).collect(), reach)
        }
        "curl" => {
            let mut out = Vec::new();
            for (s, l) in [("-o", "--output"), ("-D", "--dump-header"), ("-c", "--cookie-jar")] {
                let bundled = cluster_values(words, s.chars().nth(1).unwrap_or('-'));
                for w in opt_values(words, s, l).into_iter().chain(bundled) {
                    out.push((w, Reach::File));
                }
            }
            out
        }
        "wget" => {
            let mut out = Vec::new();
            for (s, l, reach) in [
                ("-O", "--output-document", Reach::File),
                ("-o", "--output-file", Reach::File),
                ("-P", "--directory-prefix", Reach::Tree),
            ] {
                let bundled = cluster_values(words, s.chars().nth(1).unwrap_or('-'));
                for w in opt_values(words, s, l).into_iter().chain(bundled) {
                    out.push((w, reach));
                }
            }
            out
        }
        "tar" | "bsdtar" | "gtar" => {
            let letters = tar_letters(words);
            let long = |l: &str| words.iter().skip(1).any(|w| long_opt(&w.text, l).is_some());
            let mut out = Vec::new();
            if letters.contains('x') || long("--extract") || long("--get") {
                // The members land below the directory, the cwd without `-C` (anywhere with -P: archive_anywhere).
                out.extend(archive_dest(opt_values(words, "-C", "--directory")));
            }
            // SEC.c: creating, appending to, updating or deleting from an archive writes the archive file.
            if letters.contains(['c', 'r', 'u', 'A'])
                || [
                    "--create",
                    "--append",
                    "--update",
                    "--catenate",
                    "--concatenate",
                    "--delete",
                ]
                .iter()
                .any(|l| long(l))
            {
                out.extend(tar_archives(words).into_iter().map(|w| (w, Reach::File)));
            }
            // The snapshot file of an incremental archive and the index file are written in any mode.
            for (s, l) in [("-g", "--listed-incremental"), ("", "--index-file")] {
                out.extend(opt_values(words, s, l).into_iter().map(|w| (w, Reach::File)));
            }
            out.extend(cluster_values(words, 'g').into_iter().map(|w| (w, Reach::File)));
            // `--remove-files` removes what it archived: every word that names no option is a tree it may remove.
            if long("--remove-files") {
                out.extend(
                    words
                        .iter()
                        .skip(1)
                        .filter(|w| !w.text.starts_with('-') || w.first_quoted)
                        .map(|w| (w.clone(), Reach::Tree)),
                );
            }
            out
        }
        // Listing, testing, printing members or the comment writes no file: an option word of those letters alone
        // (not `-dl`, whose `l` is the directory `-d` names).
        "unzip"
            if words.iter().skip(1).any(|w| {
                let t = w.text.as_str();
                t.len() > 1
                    && t.starts_with('-')
                    && t[1..].chars().all(|c| "ltvZpczq".contains(c))
                    && t[1..].chars().any(|c| "ltvZpcz".contains(c))
            }) =>
        {
            Vec::new()
        }
        "unzip" => archive_dest(opt_values(words, "-d", "--directory")),
        "7z" | "7za" | "7zr" | "7zz" | "7zzs" => {
            // The command is the first word that is not a switch; commands and switches take any case.
            let pos: Vec<&Word> = words.iter().skip(1).filter(|w| !w.text.starts_with('-')).collect();
            let command = pos.first().map(|w| w.text.to_ascii_lowercase()).unwrap_or_default();
            let switch = |p: &str| -> Vec<Word> {
                words
                    .iter()
                    .skip(1)
                    .filter(|w| w.text.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)))
                    .map(|w| Word {
                        text: w.text.get(p.len()..).unwrap_or_default().to_string(),
                        ..w.clone()
                    })
                    .collect()
            };
            match command.as_str() {
                "x" | "e" => archive_dest(switch("-o")),
                // SEC.c: adding to, updating, deleting from or renaming in an archive writes it (with `.7z` when
                // its name has no extension), and its working copy goes to `-w`'s directory; `-sdel` removes what
                // it added.
                "a" | "u" | "d" | "rn" => {
                    let mut out = Vec::new();
                    if let Some(archive) = pos.get(1) {
                        out.push(((*archive).clone(), Reach::File));
                        out.extend(with_extension(archive, ".7z").map(|w| (w, Reach::File)));
                    }
                    out.extend(
                        switch("-w")
                            .into_iter()
                            .filter(|w| !w.text.is_empty())
                            .map(|w| (w, Reach::Tree)),
                    );
                    if words.iter().any(|w| w.text.eq_ignore_ascii_case("-sdel")) {
                        out.extend(pos.iter().skip(2).map(|w| ((*w).clone(), Reach::Tree)));
                    }
                    out
                }
                _ => Vec::new(),
            }
        }
        "jar" => {
            let letters = jar_letters(words);
            let long = |l: &str| words.iter().skip(1).any(|w| long_opt(&w.text, l).is_some());
            let mut out = Vec::new();
            if letters.contains('x') || long("--extract") {
                out.extend(archive_dest(opt_values(words, "-C", "--dir")));
            }
            // SEC.c: creating or updating writes the jar file; an index goes into the jar `-i` names.
            if letters.contains(['c', 'u']) || long("--create") || long("--update") {
                out.extend(jar_archives(words).into_iter().map(|w| (w, Reach::File)));
            }
            out.extend(
                opt_values(words, "", "--generate-index")
                    .into_iter()
                    .map(|w| (w, Reach::File)),
            );
            // `jar i x.jar`: the first word after an old-style bundle.
            let bundle = usize::from(words.get(1).is_some_and(|w| !w.text.starts_with('-')));
            if letters.contains('i')
                && let Some(w) = positionals(words, &["-C", "-f", "-m", "-e"]).get(bundle)
            {
                out.push(((*w).clone(), Reach::File));
            }
            out
        }
        // SEC.c: archive creators. `zip` writes its archive (the first word that names no option, with `.zip`
        // when its name has no extension), the copy `-O` names, the log `-lf` names and its temporary file in `-b`'s
        // directory; `-m` removes what it added.
        "zip" => {
            let pos = positionals(words, ZIP_VALUES);
            let mut out = Vec::new();
            if let Some(archive) = pos.first().filter(|w| w.text != "-") {
                out.push(((*archive).clone(), Reach::File));
                out.extend(with_extension(archive, ".zip").map(|w| (w, Reach::File)));
            }
            for (s, l) in [("-O", "--output-file"), ("-lf", "--logfile-path")] {
                out.extend(opt_all(words, s, l).into_iter().map(|w| (w, Reach::File)));
            }
            out.extend(
                opt_all(words, "-b", "--temp-path")
                    .into_iter()
                    .map(|w| (temp_files(w, "zi"), Reach::File)),
            );
            if has_short(words, "m", &["--move"]) {
                out.extend(pos.iter().skip(1).map(|w| ((*w).clone(), Reach::Tree)));
            }
            out
        }
        // `ar r|q|d|m|s archive`: the archive, after the member (`a`, `b`, `i`) and count (`N`) the letters take.
        "ar" => {
            let Some(op) = words.get(1) else {
                return Vec::new();
            };
            let letters = op.text.trim_start_matches('-');
            if op.text.starts_with("--") || !letters.contains(['r', 'q', 'd', 'm', 's']) {
                return Vec::new();
            }
            let skip = letters.chars().filter(|c| matches!(c, 'a' | 'b' | 'i' | 'N')).count();
            words
                .get(2 + skip)
                .map(|w| vec![(w.clone(), Reach::File)])
                .unwrap_or_default()
        }
        // `cpio -o -F archive` writes the archive; `cpio -p dir` copies into the directory.
        "cpio" | "bsdcpio" => {
            let mut out = Vec::new();
            if has_short(words, "o", &["--create"]) {
                for w in opt_all(words, "-F", "--file")
                    .into_iter()
                    .chain(opt_all(words, "-O", ""))
                {
                    out.push((w, Reach::File));
                }
            }
            if has_short(words, "p", &["--pass-through"])
                && let Some(dir) = positionals(words, &["-F", "-O", "-I", "-H", "-R", "-E", "-M", "-C"]).first()
            {
                out.push(((*dir).clone(), Reach::Tree));
            }
            out
        }
        "pax" if has_short(words, "w", &[]) => opt_all(words, "-f", "").into_iter().map(|w| (w, Reach::File)).collect(),
        // `rar a|u|f|m|d|c|k|rn|s archive`: the archive (with `.rar` when its name has no extension); `cw` writes
        // the comment to a file; `m` and `-df` remove what was added.
        "rar" => {
            let pos: Vec<&Word> = words.iter().skip(1).filter(|w| !w.text.starts_with('-')).collect();
            let command = pos.first().map(|w| w.text.to_ascii_lowercase()).unwrap_or_default();
            let mut out = Vec::new();
            if matches!(
                command.as_str(),
                "a" | "c" | "ch" | "cw" | "d" | "f" | "k" | "m" | "rn" | "rr" | "rv" | "s" | "u"
            ) && let Some(archive) = pos.get(1)
            {
                out.push(((*archive).clone(), Reach::File));
                out.extend(with_extension(archive, ".rar").map(|w| (w, Reach::File)));
            }
            if command == "cw"
                && let Some(file) = pos.get(2)
            {
                out.push(((*file).clone(), Reach::File));
            }
            if command == "m" || words.iter().any(|w| w.text.eq_ignore_ascii_case("-df")) {
                out.extend(pos.iter().skip(2).map(|w| ((*w).clone(), Reach::Tree)));
            }
            out
        }
        _ if squeezer(name).is_some() => squeeze_targets(words, name),
        // SEC.c: the text tools that write a file they are given.
        "sort" | "shuf" | "iconv" => {
            let mut out: Vec<(Word, Reach)> = opt_values(words, "-o", "--output")
                .into_iter()
                .chain(cluster_values(words, 'o'))
                .map(|w| (w, Reach::File))
                .collect();
            // sort's temporary files go to `-T`'s directory, named `sortXXXXXX`; Windows' sort.exe takes `/o file`
            // and `/t dir`.
            if name == "sort" {
                out.extend(
                    opt_all(words, "-T", "--temporary-directory")
                        .into_iter()
                        .map(|w| (temp_files(w, "sort"), Reach::File)),
                );
                out.extend(sort_spelled_out(words));
            }
            out
        }
        // `uniq [input [output]]`: every word after the first may be the output (a value bundled after other
        // letters, `-cf 1`, reads as a word here).
        "uniq" => all(
            positionals(
                words,
                &["-f", "-s", "-w", "--skip-fields", "--skip-chars", "--check-chars"],
            )
            .into_iter()
            .skip(1)
            .collect(),
            Reach::File,
        ),
        "sponge" => all(positionals(words, &[]).into_iter().take(1).collect(), Reach::File),
        // SEC.c: the binary tools that rewrite the files they are given in place: `gzexe` (keeping `file~`),
        // `strip` and `ranlib`; `objcopy in [out]`, whose input is its output without `out`, and the files
        // `--dump-section name=file` writes. An option value read as a file here only adds a check.
        "gzexe" => positionals(words, &[])
            .into_iter()
            .flat_map(|w| {
                let backup = Word {
                    text: format!("{}~", w.text),
                    ..w.clone()
                };
                [(w.clone(), Reach::File), (backup, Reach::File)]
            })
            .collect(),
        "strip" | "ranlib" | "objcopy" => {
            let mut out = all(positionals(words, &["-o"]), Reach::File);
            out.extend(opt_all(words, "-o", "").into_iter().map(|w| (w, Reach::File)));
            for dump in opt_values(words, "", "--dump-section") {
                let file = dump.text.split_once('=').map_or(dump.text.as_str(), |(_, f)| f);
                out.push((
                    Word {
                        text: file.to_string(),
                        ..dump.clone()
                    },
                    Reach::File,
                ));
            }
            out
        }
        // `split [file [prefix]]` and `csplit -f prefix`: files named by the prefix (`x` and `xx` by default), each
        // word after split's first a possible prefix.
        "split" | "csplit" => {
            let mut prefixes: Vec<Word> = if name == "split" {
                positionals(words, SPLIT_VALUES).into_iter().skip(1).cloned().collect()
            } else {
                opt_all(words, "-f", "--prefix")
            };
            prefixes.push(Word::lit(if name == "split" { "x" } else { "xx" }));
            prefixes
                .into_iter()
                .map(|p| {
                    (
                        Word {
                            text: format!("{}*", p.text),
                            glob: true,
                            ..p
                        },
                        Reach::File,
                    )
                })
                .collect()
        }
        "patch" => patch_targets(words),
        _ => Vec::new(),
    }
}

/// The archive extractors whose destination the write tables place ([`sh_write_targets`]).
const EXTRACTORS: &[&str] = &[
    "tar", "bsdtar", "gtar", "unzip", "7z", "7za", "7zr", "7zz", "7zzs", "jar",
];

/// Extractors whose members this check does not place at all ([`other_unpack`]).
const OTHER_UNPACKERS: &[&str] = &["cpio", "bsdcpio", "pax", "unrar", "rar", "unar", "ar"];

/// An extraction by a tool whose members may keep absolute or `../` names, or whose destination is not read here:
/// `cpio -i`, `pax -r`, `unrar x|e`, `unar`, `ar x`.
fn other_unpack(words: &[Word], name: &str) -> bool {
    let command = || {
        words
            .iter()
            .skip(1)
            .find(|w| !w.text.starts_with('-'))
            .map(|w| w.text.to_ascii_lowercase())
    };
    match name {
        "cpio" | "bsdcpio" => has_short(words, "i", &["--extract"]),
        "pax" => has_short(words, "r", &[]),
        "unrar" | "rar" => command().is_some_and(|c| matches!(c.as_str(), "x" | "e")),
        "unar" => true,
        "ar" => words
            .get(1)
            .is_some_and(|w| w.text.trim_start_matches('-').contains('x')),
        _ => false,
    }
}

/// An extraction whose members may land anywhere, not only below its directory: `tar -P` keeps absolute member
/// names (`--absolute-paths` for bsdtar), `unzip -:` keeps `../`, `7z -spf` full paths.
fn archive_anywhere(words: &[Word], name: &str) -> bool {
    match name {
        "tar" | "bsdtar" | "gtar" => {
            let bundle = words
                .get(1)
                .filter(|w| !w.text.starts_with('-'))
                .map(|w| w.text.as_str());
            has_short(words, "P", &["--absolute-names", "--absolute-paths"]) || bundle.is_some_and(|b| b.contains('P'))
        }
        "unzip" => words
            .iter()
            .skip(1)
            .any(|w| w.text.starts_with('-') && w.text.contains(':')),
        "7z" | "7za" | "7zr" | "7zz" | "7zzs" => words.iter().any(|w| w.text.to_ascii_lowercase().starts_with("-spf")),
        _ => false,
    }
}

/// Where an archive's members land: below each named directory, or below the cwd when none is named.
fn archive_dest(dirs: Vec<Word>) -> Vec<(Word, Reach)> {
    if dirs.is_empty() {
        return vec![(Word::lit("."), Reach::Tree)];
    }
    dirs.into_iter().map(|d| (d, Reach::Tree)).collect()
}

/// Every value of an option, in order: `-C dir`, `-Cdir`, `--directory dir`, `--directory=dir`, and the long
/// option abbreviated ([`long_opt`]). A bundle with the letter after its first (`-xC dir`) is [`tangled`]'s.
fn opt_values(words: &[Word], short: &str, long: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut i = 1;
    while i < words.len() {
        let w = &words[i];
        let t = w.text.as_str();
        if t == "--" {
            break;
        }
        let attached = |v: &str| Word {
            text: v.to_string(),
            ..w.clone()
        };
        let next = |out: &mut Vec<Word>| {
            if let Some(v) = words.get(i + 1) {
                out.push(v.clone());
            }
        };
        if !short.is_empty() && t == short {
            next(&mut out);
            i += 2;
            continue;
        }
        if short.len() == 2 && t.len() > 2 && t.starts_with(short) && !t.starts_with("--") {
            out.push(attached(&t[2..]));
        } else if let Some(value) = long_opt(t, long) {
            match value {
                Some(v) => out.push(attached(v)),
                None => {
                    next(&mut out);
                    i += 2;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// sh: an option of a command that writes, spelled so that this check cannot tell which path it names: a target
/// directory or an archive's destination in a bundle of short options, or a tar file list (which may hold `-C`).
fn option_unplaced(words: &[Word], name: &str) -> bool {
    match name {
        "cp" | "mv" | "install" | "ln" | "link" => tangled(words, 't'),
        "tar" | "bsdtar" | "gtar" => {
            let bundle = words.get(1).filter(|w| !w.text.starts_with('-'));
            // `--file` is an option of its own, not an abbreviation of `--files-from` (SEC.c).
            let file_list = words.iter().skip(1).take_while(|w| w.text != "--").any(|w| {
                let t = w.text.as_str();
                (t.starts_with("-T") && !t.starts_with("--"))
                    || (long_opt(t, "--files-from").is_some() && t.split('=').next() != Some("--file"))
            });
            tangled(words, 'C')
                || tangled(words, 'T')
                || bundle.is_some_and(|b| b.text.contains(['C', 'T']))
                || file_list
        }
        "unzip" => tangled(words, 'd'),
        _ => false,
    }
}

/// tar's short options that take a value, GNU's and bsdtar's.
const TAR_VALUE_LETTERS: &str = "bCfFgHIKLNsTVX";

/// The mode and option letters of a tar command line: the old-style bundle (a first word without `-`) and each
/// cluster of short options up to its first letter that takes a value (the rest of the cluster is that value). A
/// positional word is not read (SEC.c: `tar -czf a.tgz build/x` is no extraction).
fn tar_letters(words: &[Word]) -> String {
    let mut out = String::new();
    for (i, w) in words.iter().enumerate().skip(1) {
        let t = w.text.as_str();
        if t == "--" {
            break;
        }
        if i == 1 && !t.starts_with('-') {
            out.push_str(t);
            continue;
        }
        if t.len() > 1 && t.starts_with('-') && !t.starts_with("--") {
            for c in t[1..].chars() {
                out.push(c);
                if TAR_VALUE_LETTERS.contains(c) {
                    break;
                }
            }
        }
    }
    out
}

/// The archive files a tar command line names (`-f`, `--file`, `-cvf a.tar`, `cvf a.tar`), not standard output
/// (`-`). An old-style bundle's letters that take a value take the next words in their order (`cbf 20 a.tar`).
fn tar_archives(words: &[Word]) -> Vec<Word> {
    let mut out = opt_values(words, "-f", "--file");
    out.extend(cluster_values(words, 'f'));
    if let Some(bundle) = words.get(1).filter(|w| !w.text.starts_with('-')) {
        let mut next = 2;
        for c in bundle.text.chars() {
            if TAR_VALUE_LETTERS.contains(c) {
                if c == 'f'
                    && let Some(w) = words.get(next)
                {
                    out.push(w.clone());
                }
                next += 1;
            }
        }
    }
    out.retain(|w| w.text != "-");
    out
}

/// A name with `ext` added when its last component has no extension: the archive a tool writes for that name
/// (`zip x` writes `x.zip`).
fn with_extension(w: &Word, ext: &str) -> Option<Word> {
    let base = w.text.rsplit(['/', '\\']).next().unwrap_or("");
    (!base.is_empty() && !base.contains('.')).then(|| Word {
        text: format!("{}{ext}", w.text),
        ..w.clone()
    })
}

/// jar's mode and option letters, read as [`tar_letters`] reads tar's (`f`, `m`, `e` and `C` take a value).
fn jar_letters(words: &[Word]) -> String {
    let mut out = String::new();
    for (i, w) in words.iter().enumerate().skip(1) {
        let t = w.text.as_str();
        if t.starts_with("--") {
            continue;
        }
        let cluster = match t.strip_prefix('-') {
            Some(c) => c,
            None if i == 1 => t,
            None => continue,
        };
        for c in cluster.chars() {
            out.push(c);
            if "fmeC".contains(c) {
                break;
            }
        }
    }
    out
}

/// The jar file a jar command line writes: `-f`, `--file`, a cluster's `f`, or an old-style bundle's `f`, which
/// takes the next word in the order of the bundle's `f`, `m` and `e`.
fn jar_archives(words: &[Word]) -> Vec<Word> {
    let mut out = opt_values(words, "-f", "--file");
    out.extend(cluster_values(words, 'f'));
    if let Some(bundle) = words.get(1).filter(|w| !w.text.starts_with('-')) {
        let mut next = 2;
        for c in bundle.text.chars() {
            if "fme".contains(c) {
                if c == 'f'
                    && let Some(w) = words.get(next)
                {
                    out.push(w.clone());
                }
                next += 1;
            }
        }
    }
    out.retain(|w| w.text != "-");
    out
}

/// zip's options that take the next word as their value.
const ZIP_VALUES: &[&str] = &[
    "-b",
    "--temp-path",
    "-n",
    "--suffixes",
    "-t",
    "--from-date",
    "-tt",
    "--before-date",
    "-P",
    "--password",
    "-Z",
    "--compression-method",
    "-s",
    "--split-size",
    "-TT",
    "--unzip-command",
    "-O",
    "--output-file",
    "-lf",
    "--logfile-path",
    "-ds",
    "--dot-size",
];

/// split's options that take the next word as their value.
const SPLIT_VALUES: &[&str] = &[
    "-a",
    "--suffix-length",
    "-b",
    "--bytes",
    "-C",
    "--line-bytes",
    "-l",
    "--lines",
    "-n",
    "--number",
    "-t",
    "--separator",
    "--additional-suffix",
    "--filter",
];

/// A compressor or decompressor that writes a file named after each input (SEC.c): its default suffix, whether
/// the name decompresses, and whether it removes its input by default.
fn squeezer(name: &str) -> Option<(&'static str, bool, bool)> {
    Some(match name {
        "gzip" | "pigz" => (".gz", false, true),
        "gunzip" | "unpigz" => (".gz", true, true),
        "bzip2" | "pbzip2" | "lbzip2" => (".bz2", false, true),
        "bunzip2" => (".bz2", true, true),
        "xz" | "pxz" => (".xz", false, true),
        "unxz" => (".xz", true, true),
        "lzma" => (".lzma", false, true),
        "unlzma" => (".lzma", true, true),
        "lzip" | "plzip" => (".lz", false, true),
        "lunzip" => (".lz", true, true),
        "compress" => (".Z", false, true),
        "uncompress" => (".Z", true, true),
        "zstd" | "zstdmt" | "pzstd" => (".zst", false, false),
        "unzstd" => (".zst", true, false),
        "lz4" => (".lz4", false, false),
        "unlz4" => (".lz4", true, false),
        "brotli" => (".br", false, false),
        "lzop" => (".lzo", false, false),
        "pack" => (".z", false, true),
        "unpack" => (".z", true, true),
        _ => return None,
    })
}

/// A compressor's options that take the next word as their value (only those that surely do: an option missing here
/// makes its value read as a file, which only adds a check).
fn squeeze_values(name: &str) -> &'static [&'static str] {
    match name {
        "gzip" | "gunzip" => &["-S", "--suffix"],
        "pigz" | "unpigz" => &[
            "-S",
            "--suffix",
            "-b",
            "--blocksize",
            "-p",
            "--processes",
            "-I",
            "--iterations",
            "-J",
            "--maxsplits",
        ],
        "lbzip2" => &["-n"],
        "xz" | "pxz" | "unxz" | "lzma" | "unlzma" => &[
            "-S",
            "--suffix",
            "-F",
            "--format",
            "-C",
            "--check",
            "-T",
            "--threads",
            "-M",
            "--memlimit",
            "--memory",
        ],
        "lzip" | "plzip" => &[
            "-o",
            "--output",
            "-b",
            "--member-size",
            "-S",
            "--volume-size",
            "-m",
            "--match-length",
            "-s",
            "--dictionary-size",
            "-n",
            "--threads",
        ],
        "compress" | "uncompress" => &["-b"],
        "zstd" | "zstdmt" | "pzstd" | "unzstd" => &["-o", "-D", "--output-dir-flat", "--output-dir-mirror"],
        "brotli" => &[
            "-o",
            "--output",
            "-q",
            "--quality",
            "-w",
            "--lgwin",
            "-S",
            "--suffix",
            "-D",
            "--dictionary",
        ],
        "lzop" => &["-o", "--output", "-S", "--suffix"],
        _ => &[],
    }
}

/// What a compressor or decompressor writes (SEC.c): for each input, the output named after it (the suffix added,
/// or removed with `.tar` for `.tgz`-style names), unless `-c` sends it to standard output or `-t` and `-l` only test
/// and list; the input itself when the tool removes it (gzip's family unless `-k`, the others with `--rm`); a whole
/// tree with `-r`; and the file or directory an output option names (`-o`, `--output-dir-flat`, lzop's `-p`, lz4's
/// second word).
fn squeeze_targets(words: &[Word], name: &str) -> Vec<(Word, Reach)> {
    let Some((default_suffix, un, removes)) = squeezer(name) else {
        return Vec::new();
    };
    let short = |letters: &str, longs: &[&str]| has_short(words, letters, longs);
    let decompress =
        un || short("d", &["--decompress", "--uncompress"]) || (name == "lzop" && short("x", &["--extract"]));
    let test_or_list = if matches!(name, "lz4" | "unlz4") {
        short("t", &["--test", "--list"])
    } else {
        short("tl", &["--test", "--list"])
    };
    let outputs: Vec<Word> = if matches!(
        name,
        "zstd" | "zstdmt" | "pzstd" | "unzstd" | "brotli" | "lzop" | "lzip" | "plzip"
    ) {
        opt_all(words, "-o", "--output")
    } else {
        Vec::new()
    };
    let mut dirs: Vec<Word> = ["--output-dir-flat", "--output-dir-mirror"]
        .iter()
        .flat_map(|l| opt_values(words, "", l))
        .collect();
    if name == "lzop" {
        dirs.extend(opt_values(words, "-p", "--path"));
    }
    let stdout = short("c", &["--stdout", "--to-stdout"]);
    if test_or_list || (stdout && outputs.is_empty() && dirs.is_empty()) {
        return Vec::new();
    }
    let removes = (removes && !short("k", &["--keep"]))
        || short("", &["--rm"])
        || (name == "brotli" && short("j", &[]))
        || (name == "lzop" && short("U", &["--unlink", "--delete"]));
    let recursive = short("r", &["--recursive"]);
    // Every suffix `-S` may name (a value bundled after other letters included) and the default one.
    let mut suffixes: Vec<String> = opt_all(words, "-S", "--suffix")
        .into_iter()
        .map(|w| w.text)
        .filter(|s| !s.is_empty())
        .collect();
    suffixes.push(default_suffix.to_string());
    let mut inputs = positionals(words, squeeze_values(name));
    let mut out: Vec<(Word, Reach)> = Vec::new();
    let mut explicit = !outputs.is_empty() || !dirs.is_empty();
    if matches!(name, "lz4" | "unlz4") && !short("m", &["--multiple"]) && inputs.len() == 2 {
        out.push((inputs[1].clone(), Reach::File));
        inputs.truncate(1);
        explicit = true;
    }
    let named = |w: &Word, text: String| Word { text, ..w.clone() };
    for p in inputs.into_iter().filter(|w| w.text != "-") {
        if recursive {
            out.push((p.clone(), Reach::Tree));
            continue;
        }
        if removes {
            out.push((p.clone(), Reach::File));
        }
        if explicit {
            continue;
        }
        if decompress {
            // The name without its last extension, or without a suffix it ends with; `.tgz`-style names give `.tar`.
            let base_at = p.text.rfind(['/', '\\']).map_or(0, |i| i + 1);
            let mut stems: Vec<&str> = p
                .text
                .rfind('.')
                .filter(|i| *i > base_at)
                .map(|i| &p.text[..i])
                .into_iter()
                .collect();
            stems.extend(
                suffixes
                    .iter()
                    .filter(|s| p.text.len() > s.len() && p.text.ends_with(s.as_str()))
                    .map(|s| &p.text[..p.text.len() - s.len()]),
            );
            for stem in stems {
                out.push((named(p, stem.to_string()), Reach::File));
                out.push((named(p, format!("{stem}.tar")), Reach::File));
            }
        } else {
            for s in &suffixes {
                out.push((named(p, format!("{}{s}", p.text)), Reach::File));
            }
        }
    }
    out.extend(outputs.into_iter().filter(|w| w.text != "-").map(|w| (w, Reach::File)));
    out.extend(dirs.into_iter().map(|w| (w, Reach::Tree)));
    out
}

/// A sed command line, read as GNU sed's getopt reads it: the scripts (`-e`, `--expression`, else the first word
/// that names no option), whether one comes from a file (`-f`), in-place editing and its backup suffix (`-i[SUF]`,
/// `--in-place[=SUF]`, the rest of a cluster after `i`), `--sandbox` (which refuses `w`, `r` and `e`), and the files.
struct SedLine {
    scripts: Vec<Word>,
    script_file: bool,
    in_place: bool,
    suffix: Option<Word>,
    sandbox: bool,
    files: Vec<Word>,
}

fn sed_line(words: &[Word]) -> SedLine {
    let mut line = SedLine {
        scripts: Vec::new(),
        script_file: false,
        in_place: false,
        suffix: None,
        sandbox: false,
        files: Vec::new(),
    };
    let attached = |w: &Word, v: &str| Word {
        text: v.to_string(),
        ..w.clone()
    };
    let mut positional = Vec::new();
    let mut end = false;
    let mut i = 1;
    while i < words.len() {
        let w = &words[i];
        let t = w.text.as_str();
        i += 1;
        // A quoted `"-i"` is an option too: the shell removes the quotes, and getopt reads options anywhere.
        if end || !t.starts_with('-') || t == "-" {
            positional.push(w.clone());
            continue;
        }
        if t == "--" {
            end = true;
            continue;
        }
        if t.starts_with("--") {
            let mut value = |line: &mut SedLine, script: bool, v: Option<&str>| {
                let got = match v {
                    Some(v) => Some(attached(w, v)),
                    None => {
                        i += 1;
                        words.get(i - 1).cloned()
                    }
                };
                if script {
                    line.scripts.extend(got);
                }
            };
            if let Some(v) = long_opt(t, "--expression") {
                value(&mut line, true, v);
            } else if let Some(v) = long_opt(t, "--file") {
                line.script_file = true;
                value(&mut line, false, v);
            } else if let Some(v) = long_opt(t, "--line-length") {
                value(&mut line, false, v);
            } else if let Some(v) = long_opt(t, "--in-place") {
                line.in_place = true;
                line.suffix = v.map(|v| attached(w, v));
            } else if long_opt(t, "--sandbox").is_some() {
                line.sandbox = true;
            }
            continue;
        }
        let chars: Vec<char> = t[1..].chars().collect();
        for (k, c) in chars.iter().enumerate() {
            let rest: String = chars[k + 1..].iter().collect();
            match c {
                'e' | 'f' | 'l' => {
                    let v = if rest.is_empty() {
                        i += 1;
                        words.get(i - 1).cloned()
                    } else {
                        Some(attached(w, &rest))
                    };
                    match c {
                        'e' => line.scripts.extend(v),
                        'f' => line.script_file = true,
                        _ => {}
                    }
                    break;
                }
                'i' => {
                    line.in_place = true;
                    if !rest.is_empty() {
                        line.suffix = Some(attached(w, &rest));
                    }
                    break;
                }
                _ => {}
            }
        }
    }
    if line.scripts.is_empty() && !line.script_file && !positional.is_empty() {
        line.scripts.push(positional.remove(0));
    }
    line.files = positional;
    line
}

/// Why a sed script cannot be read for the files it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SedUnread {
    /// `e` or `s///e` runs text the script builds as a command.
    Exec,
    /// A command this reading does not know.
    Unknown,
}

/// The files a sed script writes: `w file`, `W file` and the `w file` flag of `s`, each to the end of its line
/// (SEC.c). A script it cannot read, or one that runs a command, is an error.
fn sed_script(script: &str) -> Result<Vec<String>, SedUnread> {
    let c: Vec<char> = script.chars().collect();
    let n = c.len();
    let mut i = 0;
    let mut out = Vec::new();
    let blanks = |i: &mut usize| {
        while *i < n && (c[*i] == ' ' || c[*i] == '\t') {
            *i += 1;
        }
    };
    let line_rest = |i: &mut usize| -> String {
        let from = *i;
        while *i < n && c[*i] != '\n' {
            *i += 1;
        }
        c[from..*i].iter().collect::<String>().trim_start().to_string()
    };
    // Through the closing delimiter of a regex or a replacement, escapes included.
    let delimited = |i: &mut usize, d: char| -> Result<(), SedUnread> {
        while *i < n {
            let x = c[*i];
            *i += 1;
            if x == '\\' {
                *i += 1;
            } else if x == d {
                return Ok(());
            }
        }
        Err(SedUnread::Unknown)
    };
    let address = |i: &mut usize| -> Result<(), SedUnread> {
        match c.get(*i) {
            Some(d) if d.is_ascii_digit() => {
                while *i < n && (c[*i].is_ascii_digit() || c[*i] == '~') {
                    *i += 1;
                }
            }
            Some('$') => *i += 1,
            Some('/') => {
                *i += 1;
                delimited(i, '/')?;
                while *i < n && matches!(c[*i], 'I' | 'M') {
                    *i += 1;
                }
            }
            Some('\\') => {
                let d = *c.get(*i + 1).ok_or(SedUnread::Unknown)?;
                *i += 2;
                delimited(i, d)?;
                while *i < n && matches!(c[*i], 'I' | 'M') {
                    *i += 1;
                }
            }
            Some('+' | '~') => {
                *i += 1;
                while *i < n && c[*i].is_ascii_digit() {
                    *i += 1;
                }
            }
            _ => {}
        }
        Ok(())
    };
    loop {
        while i < n && (c[i].is_whitespace() || c[i] == ';' || c[i] == '}') {
            i += 1;
        }
        if i >= n {
            return Ok(out);
        }
        address(&mut i)?;
        blanks(&mut i);
        if c.get(i) == Some(&',') {
            i += 1;
            blanks(&mut i);
            address(&mut i)?;
        }
        blanks(&mut i);
        while c.get(i) == Some(&'!') {
            i += 1;
            blanks(&mut i);
        }
        let Some(&cmd) = c.get(i) else {
            return Err(SedUnread::Unknown);
        };
        i += 1;
        match cmd {
            '{' => {}
            '#' | ':' | 'r' | 'R' | 'v' => {
                line_rest(&mut i);
            }
            'b' | 't' | 'T' => {
                while i < n && c[i] != ';' && c[i] != '\n' {
                    i += 1;
                }
            }
            // Text to the end of the line, and the next lines after a trailing backslash.
            'a' | 'i' | 'c' => loop {
                let text = line_rest(&mut i);
                if !text.ends_with('\\') || i >= n {
                    break;
                }
                i += 1;
            },
            'w' | 'W' => out.push(line_rest(&mut i)),
            'e' => return Err(SedUnread::Exec),
            's' | 'y' => {
                let d = *c.get(i).ok_or(SedUnread::Unknown)?;
                if d == '\n' || d == '\\' {
                    return Err(SedUnread::Unknown);
                }
                i += 1;
                delimited(&mut i, d)?;
                delimited(&mut i, d)?;
                if cmd == 's' {
                    while i < n {
                        match c[i] {
                            'g' | 'p' | 'i' | 'I' | 'm' | 'M' | '0'..='9' => i += 1,
                            'e' => return Err(SedUnread::Exec),
                            'w' => {
                                i += 1;
                                out.push(line_rest(&mut i));
                                break;
                            }
                            _ => break,
                        }
                    }
                }
            }
            'q' | 'Q' | 'l' | 'L' => {
                blanks(&mut i);
                while i < n && c[i].is_ascii_digit() {
                    i += 1;
                }
            }
            '=' | 'd' | 'D' | 'g' | 'G' | 'h' | 'H' | 'n' | 'N' | 'p' | 'P' | 'x' | 'z' | 'F' => {}
            _ => return Err(SedUnread::Unknown),
        }
    }
}

/// What sed writes: each file it edits in place, with its backup (the suffix added, or `*` in it replaced by the
/// file's name, read from the cwd and from the file's directory), and the files its scripts' `w` commands name.
fn sed_targets(words: &[Word]) -> Vec<(Word, Reach)> {
    let line = sed_line(words);
    let mut out = Vec::new();
    if line.in_place {
        for f in &line.files {
            out.push((f.clone(), Reach::File));
            let Some(s) = line.suffix.as_ref().filter(|s| !s.text.is_empty()) else {
                continue;
            };
            let named = |text: String| Word {
                text,
                dynamic: f.dynamic || s.dynamic,
                glob: f.glob || s.glob,
                ..f.clone()
            };
            if s.text.contains('*') {
                let (dir, base) = match f.text.rfind(['/', '\\']) {
                    Some(i) => (&f.text[..=i], &f.text[i + 1..]),
                    None => ("", f.text.as_str()),
                };
                let backup = s.text.replace('*', base);
                out.push((named(format!("{dir}{backup}")), Reach::File));
                out.push((named(backup), Reach::File));
            } else {
                out.push((named(format!("{}{}", f.text, s.text)), Reach::File));
            }
        }
    }
    if !line.sandbox {
        for s in &line.scripts {
            for name in sed_script(&s.text).unwrap_or_default() {
                out.push((
                    Word {
                        text: name,
                        ..s.clone()
                    },
                    Reach::File,
                ));
            }
        }
    }
    out
}

/// sort's output and temporary directory spelled out as words: `-o file`, `--output[=]file`, `-T dir`, and
/// Windows' sort.exe `/o file` and `/t dir` (case-insensitive). From PowerShell and cmd only these are read, since a
/// PowerShell parameter (`Sort-Object -Bottom`) is no cluster of letters.
fn sort_spelled_out(words: &[Word]) -> Vec<(Word, Reach)> {
    let mut out = Vec::new();
    for (k, w) in words.iter().enumerate().skip(1) {
        let lower = w.text.to_ascii_lowercase();
        let reach = match lower.as_str() {
            "-o" | "/o" | "/output" => Reach::File,
            "-t" if w.text == "-T" => {
                out.extend(words.get(k + 1).map(|v| (temp_files(v.clone(), "sort"), Reach::File)));
                continue;
            }
            "/t" | "/temporary" => Reach::Tree,
            _ => {
                if let Some(Some(v)) = long_opt(&w.text, "--output") {
                    out.push((
                        Word {
                            text: v.to_string(),
                            ..w.clone()
                        },
                        Reach::File,
                    ));
                } else if long_opt(&w.text, "--output").is_some() {
                    out.extend(words.get(k + 1).map(|v| (v.clone(), Reach::File)));
                }
                continue;
            }
        };
        out.extend(words.get(k + 1).map(|v| (v.clone(), reach)));
    }
    out
}

/// The temporary files a tool makes in the directory it is given, named `<prefix>XXXXXX` (GNU sort's `-T`, zip's
/// `-b`): so `sort -T .` reaches no protected path whose name does not start with `sort`.
fn temp_files(dir: Word, prefix: &str) -> Word {
    let sep = if dir.text.ends_with(['/', '\\']) { "" } else { "/" };
    Word {
        text: format!("{}{sep}{prefix}*", dir.text),
        glob: true,
        ..dir
    }
}

/// patch's options that take the next word as their value.
const PATCH_VALUES: &[&str] = &[
    "-i",
    "--input",
    "-o",
    "--output",
    "-d",
    "--directory",
    "-p",
    "--strip",
    "-F",
    "--fuzz",
    "-r",
    "--reject-file",
    "-z",
    "--suffix",
    "-B",
    "--prefix",
    "-Y",
    "--basename-prefix",
    "-V",
    "--version-control",
    "-D",
    "--ifdef",
    "-g",
    "--get",
    "--quoting-style",
    "--reject-format",
    "--read-only",
];

/// What `patch FILE` writes (SEC.c): the file, its `.orig` backup and `.rej` rejects (or the names `-z`, `-B` and
/// `-Y` make), the files `-o` and `-r` name, each read from the cwd and from below every directory `-d` may name. Every
/// word that names no option may be the file (a value bundled after other letters, `-sd dir`, reads as a word here).
/// Without a file, the patch names the files ([`writer_unplaced`]).
fn patch_targets(words: &[Word]) -> Vec<(Word, Reach)> {
    if words.iter().any(|w| long_opt(&w.text, "--dry-run").is_some()) {
        return Vec::new();
    }
    let mut dirs: Vec<Option<Word>> = vec![None];
    dirs.extend(opt_all(words, "-d", "--directory").into_iter().map(Some));
    let at = |dir: &Option<Word>, w: &Word, text: &str| match dir {
        Some(d) if !text.starts_with(['/', '\\']) => Word {
            text: format!("{}/{text}", d.text),
            dynamic: w.dynamic || d.dynamic,
            glob: w.glob || d.glob,
            ..w.clone()
        },
        _ => Word {
            text: text.to_string(),
            ..w.clone()
        },
    };
    let suffixes = opt_all(words, "-z", "--suffix");
    let prefixes = opt_all(words, "-B", "--prefix");
    let base_prefixes = opt_all(words, "-Y", "--basename-prefix");
    let mut files: Vec<(Word, String)> = Vec::new();
    for file in positionals(words, PATCH_VALUES) {
        let t = &file.text;
        let (fdir, base) = match t.rfind(['/', '\\']) {
            Some(i) => (&t[..=i], &t[i + 1..]),
            None => ("", t.as_str()),
        };
        let mut names = vec![t.clone(), format!("{t}.orig"), format!("{t}.rej")];
        names.extend(suffixes.iter().map(|s| format!("{t}{}", s.text)));
        names.extend(prefixes.iter().map(|p| format!("{}{t}", p.text)));
        names.extend(base_prefixes.iter().map(|p| format!("{fdir}{}{base}", p.text)));
        files.extend(names.into_iter().map(|n| (file.clone(), n)));
    }
    for w in opt_all(words, "-o", "--output")
        .into_iter()
        .chain(opt_all(words, "-r", "--reject-file"))
        .filter(|w| w.text != "-")
    {
        let text = w.text.clone();
        files.push((w, text));
    }
    let mut out = Vec::new();
    for dir in &dirs {
        out.extend(files.iter().map(|(w, n)| (at(dir, w, n), Reach::File)));
    }
    out
}

/// Editors, which write whatever file their commands name.
const EDITORS: &[&str] = &[
    "ed", "red", "ex", "vi", "vim", "nvim", "view", "vimdiff", "nano", "emacs",
];

/// sh, and the programs of [`PROGRAM_WRITERS`] from any shell: a writing tool's shape whose files this check cannot
/// place (SEC.c), and why.
fn writer_unplaced(words: &[Word], name: &str) -> Option<&'static str> {
    let short = |letters: &str, longs: &[&str]| has_short(words, letters, longs);
    match name {
        _ if EDITORS.contains(&name) => Some("an editor writes the files its commands name"),
        "sed" => {
            let line = sed_line(words);
            if line.sandbox {
                return None;
            }
            if line.script_file {
                return Some("a sed script read from a file may write any file");
            }
            if line.scripts.iter().any(|s| s.dynamic) {
                return Some("a computed sed script may write any file");
            }
            line.scripts
                .iter()
                .any(|s| sed_script(&s.text) == Err(SedUnread::Unknown))
                .then_some("a sed script this check cannot read may write any file")
        }
        "patch" => (positionals(words, PATCH_VALUES).is_empty()
            && !words.iter().any(|w| long_opt(&w.text, "--dry-run").is_some()))
        .then_some("a patch names the files it changes"),
        "gzip" | "gunzip" | "pigz" | "unpigz" => {
            ((name.starts_with("un") || short("d", &["--decompress", "--uncompress"])) && short("N", &["--name"]))
                .then_some("`-N` restores the name stored in the compressed file")
        }
        "xz" | "pxz" | "unxz" | "lzma" | "unlzma" => words
            .iter()
            .any(|w| long_opt(&w.text, "--files").is_some() || long_opt(&w.text, "--files0").is_some())
            .then_some("a list of files read from a file"),
        "zip" => {
            // `-x` and `-i` take a list of words: before the archive, which word is the archive is not known.
            let archive = positionals(words, ZIP_VALUES).first().copied();
            let first = archive.and_then(|a| words.iter().position(|w| std::ptr::eq(w, a)));
            let list = words
                .iter()
                .position(|w| matches!(w.text.as_str(), "-x" | "-i" | "--exclude" | "--include"));
            matches!((list, first), (Some(l), Some(f)) if l < f)
                .then_some("an option whose path this check cannot place")
        }
        "tar" | "bsdtar" | "gtar" => (words.iter().any(|w| long_opt(&w.text, "--remove-files").is_some())
            && (!opt_values(words, "-C", "--directory").is_empty()
                || tangled(words, 'C')
                || tar_letters(words).contains('C')))
        .then_some("`--remove-files` with `-C` removes files below a directory this check does not follow"),
        "ar" => words
            .get(1)
            .is_some_and(|w| w.text.starts_with("--"))
            .then_some("an option whose path this check cannot place"),
        _ => None,
    }
}

/// A command a writing tool runs for itself (SEC.c): its text, checked as a command of its own, or `None` when it is
/// only known when it runs.
enum ToolRun {
    Text(String),
    Computed(&'static str),
}

/// The commands a tool runs: tar's compressor, member command, checkpoint action and remote shell, and the volume
/// script it runs (each through `sh -c`); sort's compressor; zip's test command; split's filter; sed's `e`.
fn tool_runs(words: &[Word], name: &str) -> Vec<ToolRun> {
    let values = |short: &str, long: &str| -> Vec<ToolRun> {
        opt_all(words, short, long)
            .into_iter()
            .map(|w| {
                if w.dynamic {
                    ToolRun::Computed("its command is computed when it runs")
                } else {
                    ToolRun::Text(w.text)
                }
            })
            .collect()
    };
    let mut out = Vec::new();
    match name {
        "tar" | "bsdtar" | "gtar" => {
            out.extend(values("-I", "--use-compress-program"));
            out.extend(values("", "--to-command"));
            out.extend(values("", "--rsh-command"));
            for script in
                opt_all(words, "-F", "--info-script")
                    .into_iter()
                    .chain(opt_values(words, "", "--new-volume-script"))
            {
                out.push(if script.dynamic {
                    ToolRun::Computed("its script is computed when it runs")
                } else {
                    ToolRun::Text(script.text)
                });
            }
            for action in opt_values(words, "", "--checkpoint-action") {
                if let Some(cmd) = action.text.strip_prefix("exec=") {
                    out.push(if action.dynamic {
                        ToolRun::Computed("its command is computed when it runs")
                    } else {
                        ToolRun::Text(cmd.to_string())
                    });
                }
            }
        }
        "sort" => out.extend(values("", "--compress-program")),
        "zip" => out.extend(values("-TT", "--unzip-command")),
        "split" => out.extend(values("", "--filter")),
        // bash evaluates the callback with the index and the line it read appended: a command built from data.
        "mapfile" | "readarray" if !opt_all(words, "-C", "").is_empty() => {
            out.push(ToolRun::Computed("its callback runs with each line it reads appended"));
        }
        "sed" => {
            let line = sed_line(words);
            if !line.sandbox && line.scripts.iter().any(|s| sed_script(&s.text) == Err(SedUnread::Exec)) {
                out.push(ToolRun::Computed("sed's `e` runs the text it builds as a command"));
            }
        }
        _ => {}
    }
    out
}

/// The programs whose write tables read their arguments alike from sh, PowerShell and cmd (SEC.c widened SEC.a's
/// extractors): archive tools, compressors and the text tools that write a file.
const PROGRAM_WRITERS: &[&str] = &[
    "tar",
    "bsdtar",
    "gtar",
    "unzip",
    "7z",
    "7za",
    "7zr",
    "7zz",
    "7zzs",
    "jar",
    "zip",
    "ar",
    "cpio",
    "bsdcpio",
    "pax",
    "rar",
    "gzip",
    "pigz",
    "gunzip",
    "unpigz",
    "bzip2",
    "pbzip2",
    "lbzip2",
    "bunzip2",
    "xz",
    "pxz",
    "unxz",
    "lzma",
    "unlzma",
    "lzip",
    "plzip",
    "compress",
    "uncompress",
    "zstd",
    "zstdmt",
    "pzstd",
    "unzstd",
    "lz4",
    "unlz4",
    "brotli",
    "lzop",
    "lunzip",
    "pack",
    "unpack",
    "gzexe",
    "strip",
    "ranlib",
    "objcopy",
    "sed",
    "sort",
    "shuf",
    "iconv",
    "uniq",
    "sponge",
    "split",
    "csplit",
    "patch",
    "ed",
    "red",
    "ex",
    "vi",
    "vim",
    "nvim",
    "view",
    "vimdiff",
    "nano",
    "emacs",
];

/// A path a git command writes (SEC.c): the word, its reach, and whether git reads it as a pathspec (its own globs
/// and magic, relative to the work tree) rather than a plain file name.
struct GitWrite {
    word: Word,
    reach: Reach,
    pathspec: bool,
}

/// Whether a git command line has a long option, abbreviated as git's parse-options takes it.
fn git_long(words: &[Word], long: &str) -> bool {
    words
        .iter()
        .skip(1)
        .take_while(|w| w.text != "--")
        .any(|w| long_opt(&w.text, long).is_some())
}

/// The words after an unquoted `--`, and whether there is one.
fn after_dashdash(words: &[Word]) -> Option<&[Word]> {
    words
        .iter()
        .position(|w| w.text == "--" && !w.quoted)
        .map(|i| &words[i + 1..])
}

/// The directory a clone or a submodule lands in when none is named: the repository's last component, without
/// `.git` or `.bundle` (`../x.git` is `x`, `host:a/b` is `b`).
fn git_humanish(repo: &Word) -> Option<Word> {
    let t = repo.text.trim_end_matches(['/', '\\']);
    let t = t.strip_suffix("/.git").unwrap_or(t);
    let base = t.rsplit(['/', '\\', ':']).next().unwrap_or(t);
    let base = base
        .strip_suffix(".git")
        .or_else(|| base.strip_suffix(".bundle"))
        .unwrap_or(base);
    (!base.is_empty()).then(|| Word {
        text: base.to_string(),
        ..repo.clone()
    })
}

/// git clone's options that take the next word as their value.
const GIT_CLONE_VALUES: &[&str] = &[
    "-o",
    "--origin",
    "-b",
    "--branch",
    "-u",
    "--upload-pack",
    "--reference",
    "--reference-if-able",
    "--depth",
    "--shallow-since",
    "--shallow-exclude",
    "-c",
    "--config",
    "--separate-git-dir",
    "--template",
    "-j",
    "--jobs",
    "--filter",
    "--server-option",
    "--bundle-uri",
    "--revision",
    "--ref-format",
];

/// git init's options that take the next word as their value.
const GIT_INIT_VALUES: &[&str] = &[
    "--template",
    "--separate-git-dir",
    "--object-format",
    "--ref-format",
    "-b",
    "--initial-branch",
];

/// The paths a git command writes in the work tree or beside it, given its words from the subcommand on, and why
/// it cannot be placed when it cannot (SEC.c): `--output` of the diff family, `archive -o`, `bundle create`,
/// `format-patch` (its directory, or the patch files it names in the cwd), the `clone`, `init` and `submodule add`
/// directories, `checkout` and `restore` of paths, `checkout-index`, `merge-file`, `read-tree -u`, the marks of
/// `fast-export` and `fast-import`, and the files of `bugreport`, `diagnose`, `mailsplit`, `mailinfo`,
/// `pack-objects` and `index-pack`. `apply` and `am` write the paths their patches name.
fn git_written(sub: &str, words: &[Word]) -> (Vec<GitWrite>, Option<&'static str>) {
    let file = |w: Word| GitWrite {
        word: w,
        reach: Reach::File,
        pathspec: false,
    };
    let tree = |w: Word| GitWrite {
        word: w,
        reach: Reach::Tree,
        pathspec: false,
    };
    let spec = |w: Word| GitWrite {
        word: w,
        reach: Reach::Tree,
        pathspec: true,
    };
    let glob = |text: String| Word {
        glob: true,
        ..Word::lit(text)
    };
    let has = |long: &str| git_long(words, long);
    let mut out: Vec<GitWrite> = opt_values(words, "", "--output")
        .into_iter()
        .filter(|w| w.text != "-")
        .map(file)
        .collect();
    let mut unplaced = None;
    let pathspec_file = "`--pathspec-from-file` names the paths in a file";
    match sub {
        "archive" => out.extend(opt_all(words, "-o", "").into_iter().map(file)),
        "format-patch" => {
            let dirs = opt_all(words, "-o", "--output-directory");
            if dirs.is_empty() && !has("--stdout") {
                let suffix = opt_values(words, "", "--suffix")
                    .into_iter()
                    .last()
                    .map_or(".patch".to_string(), |w| w.text);
                let name = if has("--numbered-files") {
                    "*".to_string()
                } else {
                    format!("*-*{suffix}")
                };
                out.push(file(glob(name)));
            }
            out.extend(dirs.into_iter().map(tree));
        }
        "bundle" => {
            let pos = positionals(words, &[]);
            if pos.first().is_some_and(|w| w.text == "create")
                && let Some(f) = pos.get(1).filter(|w| w.text != "-")
            {
                out.push(file((*f).clone()));
            }
        }
        "clone" => {
            let pos = positionals(words, GIT_CLONE_VALUES);
            let bare = has("--bare") || has("--mirror");
            match pos.as_slice() {
                [repo] => match git_humanish(repo) {
                    Some(dir) => {
                        let dotgit = bare.then(|| Word {
                            text: format!("{}.git", dir.text),
                            ..dir.clone()
                        });
                        out.push(tree(dir));
                        out.extend(dotgit.map(tree));
                    }
                    None => unplaced = Some("the directory a clone makes is not named"),
                },
                [_, dir] => out.push(tree((*dir).clone())),
                [] => {}
                _ => unplaced = Some("an option this check does not know may take a word"),
            }
            out.extend(opt_values(words, "", "--separate-git-dir").into_iter().map(tree));
        }
        "init" => {
            let pos = positionals(words, GIT_INIT_VALUES);
            if pos.len() > 1 {
                unplaced = Some("an option this check does not know may take a word");
            }
            let dir = pos.first().map_or_else(|| Word::lit("."), |w| (*w).clone());
            if has("--bare") {
                out.push(tree(dir));
            } else {
                out.push(tree(Word {
                    text: format!("{}/.git", dir.text.trim_end_matches(['/', '\\'])),
                    ..dir
                }));
            }
            out.extend(opt_values(words, "", "--separate-git-dir").into_iter().map(tree));
        }
        "submodule" => {
            let pos = positionals(words, &["-b", "--branch", "--name", "--reference", "--depth"]);
            if pos.first().is_some_and(|w| w.text == "add") {
                match pos.as_slice() {
                    [_, repo] => match git_humanish(repo) {
                        Some(dir) => out.push(spec(dir)),
                        None => unplaced = Some("the directory a submodule makes is not named"),
                    },
                    [_, _, dir] => out.push(spec((*dir).clone())),
                    [_] => {}
                    _ => unplaced = Some("an option this check does not know may take a word"),
                }
            }
        }
        "apply" => {
            let reads = ["--check", "--stat", "--numstat", "--summary"].iter().any(|l| has(l)) && !has("--apply");
            if !reads && !has("--cached") {
                unplaced = Some("a patch names the paths it changes");
            }
            out.extend(opt_values(words, "", "--build-fake-ancestor").into_iter().map(file));
        }
        "am" => {
            if !["--show-current-patch", "--quit", "--abort"].iter().any(|l| has(l)) {
                unplaced = Some("a patch names the paths it changes");
            }
        }
        "checkout" => {
            let branch = ["--orphan", "--detach"].iter().any(|l| has(l))
                || words.iter().skip(1).take_while(|w| w.text != "--").any(|w| {
                    let t = w.text.as_str();
                    t.len() > 1 && t.starts_with('-') && !t.starts_with("--") && t[1..].contains(['b', 'B'])
                });
            if has("--pathspec-from-file") {
                unplaced = Some(pathspec_file);
            } else if !branch {
                // Without `--`, the first word may be a commit or a path: every word may be a path.
                let paths: Vec<Word> = match after_dashdash(words) {
                    Some(after) => after.to_vec(),
                    None => positionals(words, &["--conflict"]).into_iter().cloned().collect(),
                };
                out.extend(paths.into_iter().map(spec));
            }
        }
        "restore" => {
            let staged_only = has_short(words, "S", &["--staged"]) && !has_short(words, "W", &["--worktree"]);
            if has("--pathspec-from-file") {
                unplaced = Some(pathspec_file);
            } else if !staged_only {
                out.extend(
                    positionals(words, &["-s", "--source", "--conflict"])
                        .into_iter()
                        .cloned()
                        .map(spec),
                );
            }
        }
        "checkout-index" => {
            let prefix = opt_values(words, "", "--prefix").into_iter().last();
            let pre = prefix.as_ref().map_or("", |p| p.text.as_str());
            if has("--stdin") {
                unplaced = Some("`--stdin` reads the paths from the input");
            } else if has("--temp") {
                out.push(file(glob(".merge_file_*".to_string())));
            } else if has_short(words, "a", &["--all"]) {
                let dir = match pre.rfind(['/', '\\']) {
                    Some(i) => pre[..i].to_string(),
                    None => ".".to_string(),
                };
                out.push(tree(Word {
                    text: dir,
                    ..prefix.clone().unwrap_or_default()
                }));
            } else {
                let paths: Vec<Word> = positionals(words, &[]).into_iter().cloned().collect();
                for p in paths {
                    let w = Word {
                        text: format!("{pre}{}", p.text),
                        dynamic: p.dynamic || prefix.as_ref().is_some_and(|x| x.dynamic),
                        ..p
                    };
                    out.push(if pre.is_empty() { spec(w) } else { tree(w) });
                }
            }
        }
        // `<current> <base> <other>`: every word before the last two may be the current file it writes.
        "merge-file" => {
            if !has_short(words, "p", &["--stdout"]) {
                let pos = positionals(words, &["-L", "--marker-size", "--diff-algorithm"]);
                let keep = pos.len().saturating_sub(2).max(1);
                out.extend(pos.into_iter().take(keep).cloned().map(file));
            }
        }
        "read-tree" => {
            if has_short(words, "u", &[]) {
                let prefix = opt_values(words, "", "--prefix")
                    .into_iter()
                    .last()
                    .unwrap_or_else(|| Word::lit("."));
                out.push(tree(prefix));
            }
        }
        "fast-export" | "fast-import" => {
            for l in ["--export-marks", "--export-pack-edges"] {
                out.extend(opt_values(words, "", l).into_iter().map(file));
            }
        }
        "bugreport" | "diagnose" => {
            let dirs = opt_all(words, "-o", "--output-directory");
            if dirs.is_empty() {
                out.push(file(glob(format!(
                    "git-{}-*",
                    if sub == "bugreport" { "bugreport" } else { "diagnostics" }
                ))));
            }
            out.extend(dirs.into_iter().map(tree));
        }
        "mailsplit" => out.extend(opt_values(words, "-o", "").into_iter().map(tree)),
        "mailinfo" => out.extend(positionals(words, &[]).into_iter().take(2).cloned().map(file)),
        "pack-objects" => {
            if !has("--stdout")
                && let Some(base) = positionals(words, &[]).first()
            {
                out.push(file(Word {
                    text: format!("{}-*", base.text),
                    glob: true,
                    ..(*base).clone()
                }));
            }
        }
        "index-pack" => out.extend(opt_all(words, "-o", "").into_iter().map(file)),
        _ => {}
    }
    (out, unplaced)
}

/// A pathspec as a write target: git matches its globs across `/` (`*.toml` is any `.toml` below the cwd), so one
/// with a glob is the tree of its literal directory part.
fn pathspec_target(w: &Word) -> Word {
    let text = w.text.as_str();
    if !paths::has_glob_meta(text) {
        return Word {
            glob: false,
            ..w.clone()
        };
    }
    let meta = text.find(['*', '?', '[']).unwrap_or(text.len());
    let dir = match text[..meta].rfind(['/', '\\']) {
        Some(i) => &text[..i],
        None => ".",
    };
    Word {
        text: if dir.is_empty() {
            "/".to_string()
        } else {
            dir.to_string()
        },
        glob: false,
        ..w.clone()
    }
}

/// How a link's target text is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkKind {
    /// A hard link: the file, from the cwd.
    Hard,
    /// A symbolic link: from the link's own directory, when it is relative.
    Symbolic,
    /// A symbolic link or a junction whose target the tool places from the cwd (`ln -r`, `mklink /J`).
    FromCwd,
}

/// The links a command makes, each with what it points to and how that text is read: `ln` and `link`, PowerShell's
/// `New-Item -ItemType SymbolicLink|HardLink|Junction`, cmd's `mklink`.
fn link_pairs(seg: &Seg, name: &str) -> Vec<(Word, Word, LinkKind)> {
    let words = &seg.words;
    if name == "fsutil" {
        return fsutil_links(words);
    }
    match seg.dialect {
        Dialect::Sh => sh_links(words, name),
        Dialect::Pwsh => pwsh_links(words, name),
        Dialect::Cmd => cmd_links(words, name),
    }
}

fn sh_links(words: &[Word], name: &str) -> Vec<(Word, Word, LinkKind)> {
    if !matches!(name, "ln" | "link") {
        return Vec::new();
    }
    let kind = if name == "link" || !has_short(words, "s", &["--symbolic"]) {
        LinkKind::Hard
    } else if has_short(words, "r", &["--relative"]) {
        LinkKind::FromCwd
    } else {
        LinkKind::Symbolic
    };
    let pos = positionals(words, &["-t", "--target-directory", "-S", "--suffix"]);
    let (link, sources): (Word, Vec<&Word>) = if let Some(dir) = opt_value(words, "-t", "--target-directory") {
        (dir, pos)
    } else {
        match pos.len() {
            0 => return Vec::new(),
            // `ln x`: the link is `x`'s name, in the cwd.
            1 => {
                let base = pos[0]
                    .text
                    .trim_end_matches(['/', '\\'])
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(&pos[0].text)
                    .to_string();
                let link = Word {
                    text: base,
                    ..pos[0].clone()
                };
                (link, pos)
            }
            n => (pos[n - 1].clone(), pos[..n - 1].to_vec()),
        }
    };
    sources.into_iter().map(|s| (link.clone(), s.clone(), kind)).collect()
}

/// The switches of the PowerShell file cmdlets: they take no value.
const PS_SWITCHES: &[&str] = &["recurse", "force", "whatif", "confirm", "passthru", "container"];

fn pwsh_links(words: &[Word], name: &str) -> Vec<(Word, Word, LinkKind)> {
    if !matches!(name, "new-item" | "ni") {
        return Vec::new();
    }
    let Some(item) = lex::ps_param(words, &["itemtype", "type"], None, PS_SWITCHES) else {
        return Vec::new();
    };
    // The file system provider reads the type as the pattern `<value>*` against directory, container, file,
    // symboliclink, junction and hardlink, in that order (`-ItemType s` is a symbolic link); a computed or wildcard
    // value may be any of them.
    let t = item.text.to_ascii_lowercase();
    let is = |full: &str| !t.is_empty() && full.starts_with(t.as_str());
    let kinds = if item.dynamic || item.glob || t.contains(['*', '?', '[']) {
        vec![LinkKind::FromCwd, LinkKind::Symbolic]
    } else if is("directory") || is("container") || is("file") {
        return Vec::new();
    } else if is("symboliclink") {
        vec![LinkKind::Symbolic]
    } else if is("junction") {
        vec![LinkKind::FromCwd]
    } else if is("hardlink") {
        vec![LinkKind::Hard]
    } else {
        return Vec::new();
    };
    let Some(target) = lex::ps_param(words, &["target", "value"], None, PS_SWITCHES) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for link in pwsh_item_paths(words) {
        out.extend(kinds.iter().map(|k| (link.clone(), target.clone(), *k)));
    }
    out
}

/// `fsutil hardlink create <new> <existing>`, from any shell.
fn fsutil_links(words: &[Word]) -> Vec<(Word, Word, LinkKind)> {
    let arg = |i: usize| words.get(i).map(|w| w.text.to_ascii_lowercase());
    if arg(1).as_deref() != Some("hardlink") || arg(2).as_deref() != Some("create") {
        return Vec::new();
    }
    match (words.get(3), words.get(4)) {
        (Some(link), Some(target)) => vec![(link.clone(), target.clone(), LinkKind::Hard)],
        _ => Vec::new(),
    }
}

/// The item a PowerShell `New-Item` makes: `-Path` (joined with `-Name`), or `-Name` alone.
fn pwsh_item_paths(words: &[Word]) -> Vec<Word> {
    let name = lex::ps_param(words, &["name"], None, PS_SWITCHES);
    match lex::ps_param(words, &["path", "literalpath", "pspath", "lp"], Some(0), PS_SWITCHES) {
        Some(mut p) => {
            if let Some(n) = name {
                p.text = format!("{}/{}", p.text, n.text);
            }
            vec![p]
        }
        None => name.into_iter().collect(),
    }
}

/// `mklink [/D | /H | /J] Link Target`.
fn cmd_links(words: &[Word], name: &str) -> Vec<(Word, Word, LinkKind)> {
    if name != "mklink" {
        return Vec::new();
    }
    let pos: Vec<&Word> = words.iter().skip(1).filter(|w| !w.text.starts_with('/')).collect();
    let [link, target, ..] = pos.as_slice() else {
        return Vec::new();
    };
    let flag = |f: &str| words.iter().any(|w| w.text.eq_ignore_ascii_case(f));
    let kind = if flag("/h") {
        LinkKind::Hard
    } else if flag("/j") {
        LinkKind::FromCwd
    } else {
        LinkKind::Symbolic
    };
    vec![((*link).clone(), (*target).clone(), kind)]
}

fn pwsh_write_targets(words: &[Word], name: &str) -> Vec<(Word, Reach)> {
    let path = || lex::ps_param(words, &["path", "literalpath", "pspath", "lp"], Some(0), PS_SWITCHES);
    match name {
        "remove-item" | "ri" | "rm" | "del" | "erase" | "rd" | "rmdir" => {
            path().map(|w| vec![(w, Reach::Tree)]).unwrap_or_default()
        }
        "clear-content" | "clc" => path().map(|w| vec![(w, Reach::File)]).unwrap_or_default(),
        "new-item" | "ni" | "mkdir" | "md" => {
            // A link (`-ItemType SymbolicLink`, `HardLink`, `Junction`) is a tree, as for `ln`.
            let reach = if pwsh_links(words, name).is_empty() {
                Reach::File
            } else {
                Reach::Tree
            };
            pwsh_item_paths(words).into_iter().map(|p| (p, reach)).collect()
        }
        "copy-item" | "cpi" | "cp" | "copy" => lex::ps_param(words, &["destination"], Some(1), PS_SWITCHES)
            .map(|w| vec![(w, Reach::Tree)])
            .unwrap_or_default(),
        "move-item" | "mi" | "mv" | "move" => {
            let mut out = Vec::new();
            if let Some(p) = path() {
                out.push((p, Reach::Tree));
            }
            if let Some(d) = lex::ps_param(words, &["destination"], Some(1), PS_SWITCHES) {
                out.push((d, Reach::Tree));
            }
            out
        }
        "rename-item" | "rni" | "ren" => {
            let mut out = Vec::new();
            if let Some(p) = path() {
                if let Some(n) = lex::ps_param(words, &["newname"], Some(1), PS_SWITCHES) {
                    let parent = match p.text.rfind(['/', '\\']) {
                        Some(i) => p.text[..i].to_string(),
                        None => ".".to_string(),
                    };
                    out.push((
                        Word {
                            text: format!("{parent}/{}", n.text),
                            ..n
                        },
                        Reach::File,
                    ));
                }
                out.push((p, Reach::Tree));
            }
            out
        }
        "invoke-webrequest" | "iwr" | "invoke-restmethod" | "irm" => {
            lex::ps_param(words, &["outfile"], None, PS_SWITCHES)
                .map(|w| vec![(w, Reach::File)])
                .unwrap_or_default()
        }
        "expand-archive" => archive_dest(
            lex::ps_param(words, &["destinationpath"], Some(1), PS_SWITCHES)
                .into_iter()
                .collect(),
        ),
        // SEC.c: the archive `Compress-Archive` writes, with `.zip` when its name has no extension.
        "compress-archive" => {
            let switches = [PS_SWITCHES, &["update"]].concat();
            lex::ps_param(words, &["destinationpath"], Some(1), &switches)
                .into_iter()
                .flat_map(|d| {
                    let zip = with_extension(&d, ".zip");
                    std::iter::once(d).chain(zip)
                })
                .map(|w| (w, Reach::File))
                .collect()
        }
        // PowerShell reads `-Bottom` as one parameter, not a cluster of letters: sort.exe and a native sort take their
        // output only spelled out here (`sort` itself may be `Sort-Object`).
        "sort" => sort_spelled_out(words),
        // The archive programs and other writing programs read their arguments alike from any shell.
        _ if PROGRAM_WRITERS.contains(&name) => sh_write_targets(words, name),
        _ => Vec::new(),
    }
}

fn cmd_write_targets(words: &[Word], name: &str) -> Vec<(Word, Reach)> {
    let pos: Vec<&Word> = words.iter().skip(1).filter(|w| !w.text.starts_with('/')).collect();
    let recursive = words.iter().any(|w| w.text.eq_ignore_ascii_case("/s"));
    match name {
        "del" | "erase" => pos
            .into_iter()
            .map(|w| (w.clone(), if recursive { Reach::Tree } else { Reach::File }))
            .collect(),
        "rd" | "rmdir" => pos.into_iter().map(|w| (w.clone(), Reach::Tree)).collect(),
        "md" | "mkdir" => pos.into_iter().map(|w| (w.clone(), Reach::File)).collect(),
        "copy" | "xcopy" | "robocopy" => pos
            .last()
            .map(|w| vec![((*w).clone(), Reach::Tree)])
            .unwrap_or_default(),
        "move" | "ren" | "rename" => pos.into_iter().map(|w| (w.clone(), Reach::Tree)).collect(),
        // `mklink [/D | /H | /J] Link Target`: the link, and what it points to as `ln` does.
        "mklink" => cmd_links(words, name)
            .into_iter()
            .map(|(link, _, _)| (link, Reach::Tree))
            .collect(),
        "sort" => sort_spelled_out(words),
        _ if PROGRAM_WRITERS.contains(&name) => sh_write_targets(words, name),
        _ => Vec::new(),
    }
}

/// The `caster` commands that record a review or decide a finding (R-LANE-02, E3).
const REVIEW_WRITES: [[&str; 3]; 2] = [["caster", "review", "record"], ["caster", "review", "decide"]];

/// The `caster` commands that stage, finish or abort a merge, which no engine step role runs (R-LANE-02, E3).
const MERGE_WRITES: [[&str; 3]; 3] = [
    ["caster", "merge", "stage"],
    ["caster", "merge", "finish"],
    ["caster", "merge", "abort"],
];

/// Whether a git command writes or swaps a replace ref (R-GIT-03, E3): `git replace` in any form; a ref writer
/// (`update-ref`, `fetch`, `pull`, `symbolic-ref`, `config`, `remote`) any of whose words, its global options
/// included, names `refs/replace` (a refspec, a configured fetch); and the ref writers whose refs come from standard
/// input, where no check reads them (`update-ref --stdin`, `fast-import`). Any other command, a commit message that
/// names `refs/replace` say, writes none.
fn writes_replace_ref(sub: &str, argv: &[String]) -> bool {
    const REF_WRITERS: &[&str] = &["update-ref", "fetch", "pull", "symbolic-ref", "config", "remote"];
    sub == "replace"
        || sub == "fast-import"
        || (sub == "update-ref" && argv.iter().any(|a| a == "--stdin"))
        || (REF_WRITERS.contains(&sub) && argv.iter().any(|a| a.to_ascii_lowercase().contains("refs/replace")))
}

/// The git subcommands that only read (a `-C` into another checkout is then harmless).
fn git_reads_only(sub: &str, call: &GitCall) -> bool {
    match sub {
        "log" | "show" | "diff" | "status" | "rev-parse" | "ls-files" | "ls-tree" | "cat-file" | "grep" | "blame"
        | "merge-base" | "describe" | "for-each-ref" | "shortlog" | "name-rev" | "rev-list" | "show-ref"
        | "version" | "help" | "count-objects" | "var" | "check-ignore" | "check-attr" | "diff-tree" | "diff-index"
        | "diff-files" | "reflog" | "whatchanged" => true,
        "branch" | "tag" => {
            call.args
                .iter()
                .all(|a| matches!(a, GitArg::Opt { name, .. } if LIST_FLAGS.contains(&name.as_str())))
                || call.has("list")
        }
        "worktree" | "remote" | "stash" => matches!(call.positionals().first(), None | Some(&"list") | Some(&"show")),
        "config" => {
            ["get", "get-all", "get-regexp", "list"].iter().any(|n| call.has(n))
                || matches!(call.positionals().first(), Some(&"get") | Some(&"list"))
        }
        _ => false,
    }
}

const LIST_FLAGS: &[&str] = &[
    "list",
    "all",
    "remotes",
    "verbose",
    "quiet",
    "contains",
    "no-contains",
    "merged",
    "no-merged",
    "points-at",
    "sort",
    "format",
    "show-current",
    "column",
    "color",
    "ignore-case",
    "abbrev",
    "omit-empty",
    "n",
];

fn config_writes_hooks_path(call: &GitCall) -> bool {
    let reads = [
        "get",
        "get-all",
        "get-regexp",
        "get-urlmatch",
        "list",
        "get-color",
        "get-colorbool",
    ];
    let pos = call.positionals();
    let (verb, keys): (Option<&str>, &[&str]) = match pos.first() {
        Some(&v)
            if matches!(
                v,
                "get" | "set" | "unset" | "list" | "rename-section" | "remove-section" | "edit"
            ) =>
        {
            (Some(v), &pos[1..])
        }
        _ => (None, &pos[..]),
    };
    let names_key = keys.first().is_some_and(|k| k.eq_ignore_ascii_case("core.hookspath"))
        || call.args.iter().any(|a| match a {
            GitArg::Opt {
                name, value: Some(v), ..
            } => name == "value" && v.to_lowercase().contains("hookspath"),
            _ => false,
        });
    if !names_key {
        return false;
    }
    match verb {
        Some("get") | Some("list") => false,
        Some(_) => true,
        None => {
            let read = reads.iter().any(|n| call.has(n));
            let writes = ["add", "unset", "unset-all", "replace-all"].iter().any(|n| call.has(n));
            writes || (!read && keys.len() >= 2)
        }
    }
}

/// A wrapper the lexer does not unwrap ([`UNREAD_WRAPPERS`]) that may run a command clearing the agent's marker
/// (SEC.c2): the first later word (or blank-separated part of one, for a script such as `script -c 'env -i x'`) that
/// is `env`, `sudo`, `doas`, `su`, `exec` or a shell, as the deny names it.
fn hidden_drop(seg: &Seg) -> Option<String> {
    let (first, rest) = seg.words.split_first()?;
    if !UNREAD_WRAPPERS.contains(&command_name(&first.text).as_str()) {
        return None;
    }
    rest.iter()
        .flat_map(|w| w.text.split_whitespace())
        .find(|t| {
            matches!(
                command_name(t).as_str(),
                "env"
                    | "sudo"
                    | "doas"
                    | "su"
                    | "exec"
                    | "sh"
                    | "bash"
                    | "dash"
                    | "zsh"
                    | "ksh"
                    | "busybox"
                    | "pwsh"
                    | "powershell"
                    | "cmd"
            )
        })
        .map(|t| format!("{} {t}", first.text))
}

/// PowerShell code that drops the agent's marker with no command this check reads (SEC.c2): a process started through
/// WMI's class or with a .NET `ProcessStartInfo` (whose environment is set apart), or the `env:` drive in a command
/// line with a command that removes, sets, moves or copies items (`gci env: | ri`), as the deny names it.
fn pwsh_marker_code(command: &str, segs: &[Seg]) -> Option<What> {
    let lower = command.to_ascii_lowercase();
    if let Some(form) = ["[wmiclass]", "[wmi]", "processstartinfo"]
        .iter()
        .find(|f| lower.contains(**f))
    {
        return Some(What::MarkerDrop((*form).to_string()));
    }
    if lower.contains("win32_process") && lower.contains(".create(") {
        return Some(What::MarkerDrop("Win32_Process Create".into()));
    }
    // The drive as a path (`env:`, `Env:\X`), not a variable (`$env:X`, `${env:X}`).
    let drive = lower
        .match_indices("env:")
        .any(|(at, _)| !lower[..at].ends_with(['$', '{', ':']));
    if !drive {
        return None;
    }
    segs.iter()
        .filter(|s| s.dialect == Dialect::Pwsh)
        .filter_map(|s| s.words.first())
        .find(|w| PWSH_ITEM_WRITERS.contains(&command_name(&w.text).as_str()))
        .map(|w| What::MarkerEdit(format!("env: | {}", w.text)))
}

/// The PowerShell commands that remove, set, create, move or copy provider items (SEC.c2).
const PWSH_ITEM_WRITERS: &[&str] = &[
    "remove-item",
    "ri",
    "rm",
    "del",
    "erase",
    "rd",
    "rmdir",
    "clear-item",
    "cli",
    "set-item",
    "si",
    "new-item",
    "ni",
    "rename-item",
    "rni",
    "ren",
    "move-item",
    "mi",
    "move",
    "mv",
    "copy-item",
    "cpi",
    "copy",
    "cp",
];

/// The words of `texts`, each split at blanks and shell punctuation (SEC.c2).
fn owner_tokens<'t>(texts: impl Iterator<Item = &'t str>) -> Vec<&'t str> {
    texts
        .flat_map(|t| t.split(|c: char| c.is_whitespace() || ";&|()<>{}'\"`=,".contains(c)))
        .filter(|t| !t.is_empty())
        .collect()
}

/// Every `[Environment]::SetEnvironmentVariable('NAME', ...)` call in a PowerShell command: the name it sets when
/// written as a string, `None` when it is computed (SEC.c2: every call, not the first only; matched without
/// lowercasing anything but ASCII, so no offset moves).
fn dotnet_env_assignments(command: &str) -> Vec<Option<String>> {
    const CALL: &str = "setenvironmentvariable";
    let lower = command.to_ascii_lowercase();
    lower
        .match_indices(CALL)
        .map(|(at, _)| {
            // `('NAME',` and nothing else: a name joined (`'A'+'B'`), a variable, or the method called by a string
            // (`::('SetEnvironmentVariable')(..)`) is computed.
            let rest = command[at + CALL.len()..].trim_start().strip_prefix('(')?.trim_start();
            let q = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
            let (name, after) = rest[1..].split_once(q)?;
            (after.trim_start().starts_with([',', ')']) && !name.contains(['$', '`'])).then(|| name.to_string())
        })
        .collect()
}

/// The variable names a bash builtin assigns, from the words after its name (SEC.c2): `read`'s names and its `-a`
/// array, `mapfile`'s (`readarray`'s) array, `getopts`'s second word, `printf`'s `-v`. An option's value, bundled or
/// not, is skipped unless it is a name; a word that may be an option or a name counts as a name.
fn builtin_assigns<'w>(builtin: &str, args: &'w [Word]) -> Vec<&'w str> {
    // The options that take a value, and the one whose value is a name.
    let (valued, named): (&str, Option<char>) = match builtin {
        "read" => ("adinNptu", Some('a')),
        "readarray" | "mapfile" => ("dnOsuCc", None),
        "printf" => ("v", Some('v')),
        _ => ("", None),
    };
    let mut names = Vec::new();
    let mut positional: Vec<&str> = Vec::new();
    let mut options = true;
    let mut i = 0;
    while let Some(w) = args.get(i) {
        let t = w.text.as_str();
        i += 1;
        if options && t == "--" {
            options = false;
        } else if options && t.len() > 1 && t.starts_with('-') && !w.dynamic {
            if let Some((k, c)) = t.char_indices().skip(1).find(|(_, c)| valued.contains(*c)) {
                let rest = &t[k + c.len_utf8()..];
                let value = if rest.is_empty() {
                    i += 1;
                    args.get(i - 1).map(|w| w.text.as_str())
                } else {
                    Some(rest)
                };
                if Some(c) == named {
                    names.extend(value);
                }
            }
        } else {
            positional.push(t);
            // printf's options end at its format.
            options &= builtin != "printf";
        }
    }
    match builtin {
        // `let X=1 Y+=2`: the name each expression starts with.
        "let" => names.extend(positional.iter().filter_map(|e| {
            e.split(['=', '+', '-', '*', '/', '%', '&', '|', '^', '<', '>'])
                .next()
                .map(str::trim)
                .filter(|n| !n.is_empty())
        })),
        "read" => names.extend(positional),
        "readarray" | "mapfile" => names.extend(positional.first()),
        "getopts" => names.extend(positional.get(1)),
        _ => {}
    }
    names
}

/// The environment variables that skip or redirect the git hooks (R-GIT-02).
fn git_env_denied(name: &str, value: &str) -> bool {
    let n = name.to_ascii_uppercase();
    match n.as_str() {
        "GIT_CONFIG_COUNT"
        | "GIT_CONFIG_PARAMETERS"
        | "GIT_CONFIG_GLOBAL"
        | "GIT_CONFIG_SYSTEM"
        | "GIT_DIR"
        | "GIT_WORK_TREE"
        | "SKIP" => true,
        "HUSKY" | "LEFTHOOK" => value.trim() == "0",
        _ => n.starts_with("GIT_CONFIG_KEY_") || n.starts_with("GIT_CONFIG_VALUE_"),
    }
}

/// The one owner command with a non-owner form: `caster decision add --from-question N` records an answer the
/// owner already gave (`ask answer`), while `decision add <text>` is the owner's own act (R-OWN-01).
fn owner_exception(argv: &[String], pattern: &[String]) -> bool {
    let is_decision_add = pattern.len() == 3 && pattern[1] == "decision" && pattern[2] == "add";
    if !is_decision_add {
        return false;
    }
    let end = argv.iter().position(|t| t == "--").unwrap_or(argv.len());
    argv[..end]
        .iter()
        .any(|t| t == "--from-question" || t.starts_with("--from-question="))
}

/// Programs that start a command in another environment than the agent's and not as the agent's descendant, which
/// the lexer does not unwrap (SEC.c2): a terminal or desktop shell already running (a Windows Terminal tab, a tmux or
/// screen session, Explorer, the desktop's opener, a terminal server), another user's, an elevated or a remote one
/// (`runas`, `su`, `runuser`, `pkexec`, `psexec`, `winrs`, PowerShell remoting), a sandbox that sets its own
/// (`bwrap`, `firejail`, `setpriv`), and the schedulers and process services (`schtasks`, `at`, `crontab`,
/// `systemd-run`, `launchctl`, WMI's and CIM's `Win32_Process` Create). No agent runs one, whatever it starts.
const OTHER_ENVIRONMENTS: &[&str] = &[
    "wt",
    "tmux",
    "screen",
    "explorer",
    "open",
    "xdg-open",
    "osascript",
    "gnome-terminal",
    "psexec",
    "psexec64",
    "winrs",
    "invoke-command",
    "icm",
    "new-pssession",
    "nsn",
    "enter-pssession",
    "etsn",
    "start-scheduledtask",
    "register-scheduledjob",
    "bwrap",
    "firejail",
    "setpriv",
    "runas",
    "su",
    "runuser",
    "pkexec",
    "schtasks",
    "at",
    "crontab",
    "systemd-run",
    "launchctl",
    "wmic",
    "invoke-wmimethod",
    "iwmi",
    "invoke-cimmethod",
    "register-scheduledtask",
];

/// Programs that run the command their words give, which the lexer does not unwrap (SEC.c2): what they run is not
/// checked as a command, so [`hidden_drop`] reads their words for one that would clear the agent's marker.
const UNREAD_WRAPPERS: &[&str] = &[
    "ionice",
    "taskset",
    "flock",
    "chrt",
    "setarch",
    "linux32",
    "linux64",
    "strace",
    "ltrace",
    "watch",
    "chroot",
    "unshare",
    "nsenter",
    "script",
    "valgrind",
    "numactl",
    "cgexec",
    "fakeroot",
    "faketime",
    "proot",
    "unbuffer",
    "runcon",
    "sg",
    "chpst",
    "daemonize",
    "start-stop-daemon",
    "systemd-inhibit",
    "caffeinate",
    "xvfb-run",
    "dbus-launch",
    "dbus-run-session",
];

/// Wrappers the lexer unwraps whose effect on the command it runs this check does not see (SEC.c2): `xargs` adds
/// words from its input, `busybox` runs its own applet of the name, `wsl` a Linux program. An allowlisted role runs
/// none; any agent is refused one that runs a word naming caster or an owner command.
const HIDING_WRAPPERS: &[&str] = &["xargs", "busybox", "wsl"];

/// The PowerShell commands that only read an item on the `env:` drive.
const PWSH_ENV_READS: &[&str] = &[
    "get-item",
    "gi",
    "get-childitem",
    "gci",
    "dir",
    "ls",
    "test-path",
    "get-content",
    "gc",
    "cat",
    "type",
    "get-itemproperty",
    "gp",
    "resolve-path",
    "rvpa",
    "write-output",
    "echo",
    "write",
    "write-host",
];

/// The variable a PowerShell path names on the `env:` drive (`env:X`, `Env:\X`, `-Path:env:X`,
/// `Microsoft.PowerShell.Core\Environment::X`), as written; empty for the drive itself.
fn env_drive_name(text: &str) -> Option<String> {
    let t = attached_value(text);
    let rest = ["env:", "microsoft.powershell.core\\environment::", "environment::"]
        .iter()
        .find_map(|p| lex::strip_prefix_ci(t, p))?;
    Some(rest.trim_start_matches(['\\', '/']).to_string())
}

/// A PowerShell parameter's value attached to it (`-Path:env:X` gives `env:X`), else the word.
fn attached_value(text: &str) -> &str {
    match text.strip_prefix('-').and_then(|rest| rest.split_once(':')) {
        Some((_, v)) => v,
        None => text,
    }
}

/// Why [`View::definition`] refuses an alias or a function (R-OWN-01).
const DEF_NAMED_LIKE_OWNER: &str =
    "is the name of an owner command's program, which the alias or function would run in its place";
const DEF_RUNS_OWNER: &str =
    "names caster or an owner command, which the alias or function would run under another name";
const DEF_COMPUTED: &str = "is only known when it runs, so the alias or function may run caster or an owner command";

/// The switches of PowerShell's alias and item cmdlets, which take no value.
const DEF_SWITCHES: &[&str] = &["force", "passthru", "whatif", "confirm", "recurse"];

/// The PowerShell cmdlets that write an item, here an alias or a function on its drive; the second set gives it a new
/// name (`Rename-Item alias:x y`, `Copy-Item function:f function:g`).
const ITEM_WRITES: &[&str] = &[
    "set-item",
    "si",
    "new-item",
    "ni",
    "set-content",
    "sc",
    "add-content",
    "ac",
];
const ITEM_NAMES: &[&str] = &[
    "rename-item",
    "rni",
    "ren",
    "copy-item",
    "cpi",
    "copy",
    "cp",
    "move-item",
    "mi",
    "move",
    "mv",
];

/// The aliases and functions a segment defines (SEC.c2): the lexer's ([`Seg::defs`]) and the command forms, sh's
/// `alias n=v ...`, cmd's `doskey n=v`, PowerShell's `Set-Alias`, `New-Alias`, `Import-Alias` (from a file, so
/// unknown) and the item cmdlets on the `alias:` and `function:` drives. A name or value the words do not give is
/// marked as only known when it runs.
fn definitions(seg: &Seg) -> Vec<Def> {
    let mut out = seg.defs.clone();
    let Some(first) = seg.words.first() else {
        return out;
    };
    let name = command_name(&first.text);
    let words = &seg.words;
    let unknown = || Word {
        text: first.text.clone(),
        dynamic: true,
        ..Word::default()
    };
    let pwsh = seg.dialect == Dialect::Pwsh;
    match name.as_str() {
        // `alias n=v ...`, each word one alias; the name is computed only where it shows an expansion.
        "alias" if seg.dialect == Dialect::Sh => out.extend(words.iter().skip(1).filter_map(|w| {
            let (n, v) = w.text.split_once('=')?;
            Some(Def {
                alias: true,
                name: Word {
                    dynamic: w.dynamic && n.contains(['$', '`']),
                    ..Word::lit(n)
                },
                value: Some(Word {
                    text: v.to_string(),
                    ..w.clone()
                }),
            })
        })),
        // `doskey NAME=the rest of the line`; `/macrofile=` defines from a file.
        "doskey" => {
            if words.iter().any(|w| w.text.to_lowercase().starts_with("/macrofile")) {
                out.push(Def {
                    alias: true,
                    name: unknown(),
                    value: None,
                });
            }
            if let Some(at) = words
                .iter()
                .skip(1)
                .position(|w| !w.text.starts_with('/') && w.text.contains('='))
                .map(|k| k + 1)
            {
                let (n, v) = words[at].text.split_once('=').unwrap_or_default();
                let rest: Vec<&str> = std::iter::once(v)
                    .chain(words[at + 1..].iter().map(|w| w.text.as_str()))
                    .collect();
                out.push(Def {
                    alias: true,
                    name: Word::lit(n),
                    value: Some(Word {
                        dynamic: words[at..].iter().any(|w| w.dynamic),
                        ..Word::lit(rest.join(" "))
                    }),
                });
            }
        }
        "set-alias" | "sal" | "new-alias" | "nal" if pwsh => out.push(Def {
            alias: true,
            name: lex::ps_param(words, &["name"], Some(0), DEF_SWITCHES).unwrap_or_else(unknown),
            value: Some(lex::ps_param(words, &["value"], Some(1), DEF_SWITCHES).unwrap_or_else(unknown)),
        }),
        "import-alias" | "ipal" if pwsh => out.push(Def {
            alias: true,
            name: unknown(),
            value: None,
        }),
        n if pwsh && (ITEM_WRITES.contains(&n) || ITEM_NAMES.contains(&n)) => {
            let renames = ITEM_NAMES.contains(&n);
            for w in words.iter().skip(1) {
                let Some((alias, rest)) = definition_path(&w.text) else {
                    continue;
                };
                let named = (!rest.is_empty()).then(|| Word {
                    text: rest,
                    ..w.clone()
                });
                let name = named
                    .or_else(|| lex::ps_param(words, &["name"], None, DEF_SWITCHES))
                    .unwrap_or_else(unknown);
                let value = if renames {
                    Some(unknown())
                } else {
                    lex::ps_param(words, &["value"], Some(1), DEF_SWITCHES)
                        .filter(|v| alias || !v.block)
                        .or_else(|| alias.then(unknown))
                };
                out.push(Def { alias, name, value });
                if renames {
                    let to = lex::ps_param(words, &["newname", "destination"], Some(1), DEF_SWITCHES)
                        .unwrap_or_else(unknown);
                    out.push(Def {
                        alias,
                        name: to,
                        value: Some(unknown()),
                    });
                }
            }
        }
        _ => {}
    }
    out
}

/// Whether a PowerShell path is on the `alias:` drive (`true`) or the `function:` drive (`false`), and the name after
/// the drive; `None` for any other path.
fn definition_path(text: &str) -> Option<(bool, String)> {
    let t = attached_value(text);
    let t = lex::strip_prefix_ci(t, "microsoft.powershell.core\\").unwrap_or(t);
    [
        ("alias::", true),
        ("alias:", true),
        ("function::", false),
        ("function:", false),
    ]
    .iter()
    .find_map(|(drive, alias)| {
        lex::strip_prefix_ci(t, drive).map(|rest| (*alias, rest.trim_start_matches(['\\', '/']).to_string()))
    })
}

/// An alias's or function's name without a PowerShell scope or drive (`global:x`, `alias:x`).
fn def_name(text: &str) -> &str {
    let mut t = text;
    while let Some(rest) = ["global:", "script:", "local:", "private:", "alias:", "function:"]
        .iter()
        .find_map(|p| lex::strip_prefix_ci(t, p))
    {
        t = rest;
    }
    t
}

/// Why [`read_cli`] stopped at a word.
const CLI_UNKNOWN: &str = "is not one of the command's global options";
const CLI_NO_VALUE: &str = "is a global option that takes a value, and no value follows it";
const CLI_JOINED: &str = "joins other text to a global option that takes no value";
const CLI_ESCAPE: &str = "ends the options";
const CLI_SPLIT: &str = "may become other or several words when the command runs";

/// A command line as its CLI reads it up to the op ([`read_cli`]).
#[derive(Debug, PartialEq, Eq)]
struct CliLine {
    /// The positional words, in order: the op's words, then any positional arguments of the op.
    words: Vec<String>,
    /// The word the reading stopped at, and why; `None` when every word was read. Past the op's words it is the
    /// op's own option or argument; before them, the op is not known.
    stop: Option<(String, &'static str)>,
    /// The index in the segment's words of the word the reading stopped at; the number of words when it read them all.
    at: usize,
}

/// Reads a command line as a CLI whose global options are `flags` does (clap's way): each global option is
/// skipped wherever it sits, with its value (`--config FILE`, `--config=FILE`, `-C DIR`, `-CDIR`, `-C=DIR`), and
/// every other word that does not start with `-` (or is `-`) is a positional word. It stops at the first word it
/// cannot place: another option (an op's own, or one no CLI level takes), a global option that lacks its value or
/// is given one it does not take, `--`, or a word the shell may turn into other or several words ([`splits`]). A
/// separate value that starts with `-` counts as lacking: clap reads it as the next option.
fn read_cli(seg: &Seg, flags: &[GlobalFlag]) -> CliLine {
    let words = seg.words.get(1..).unwrap_or_default();
    let mut line = CliLine {
        words: Vec::new(),
        stop: None,
        at: seg.words.len(),
    };
    let mut i = 0;
    while let Some(w) = words.get(i) {
        let t = w.text.as_str();
        let why = if splits(w, seg.dialect) {
            CLI_SPLIT
        } else if t == "--" {
            CLI_ESCAPE
        } else if !t.starts_with('-') || t == "-" {
            line.words.push(t.to_string());
            i += 1;
            continue;
        } else {
            match global_flag(t, flags) {
                None => CLI_UNKNOWN,
                Some((f, joined)) if !f.value => {
                    if joined {
                        CLI_JOINED
                    } else {
                        i += 1;
                        continue;
                    }
                }
                Some((_, true)) => {
                    i += 1;
                    continue;
                }
                Some((_, false)) => match words.get(i + 1) {
                    Some(v) if !v.text.starts_with('-') || v.text == "-" => {
                        if splits(v, seg.dialect) {
                            line.stop = Some((v.text.clone(), CLI_SPLIT));
                            line.at = i + 2;
                            break;
                        }
                        i += 2;
                        continue;
                    }
                    _ => CLI_NO_VALUE,
                },
            }
        };
        line.stop = Some((t.to_string(), why));
        line.at = i + 1;
        break;
    }
    line
}

/// The global option of `flags` a word starting with `-` names, and whether the word joins more text to it: a
/// value after `=` (`--config=FILE`, `--json=x`), or after a short option's letter (`-CDIR`, `-C=DIR`, `-hV`).
fn global_flag<'f>(word: &str, flags: &'f [GlobalFlag]) -> Option<(&'f GlobalFlag, bool)> {
    flags.iter().find_map(|f| {
        let flag = f.flag.as_str();
        if flag.len() < 2 || !flag.starts_with('-') {
            return None;
        }
        if word == flag {
            return Some((f, false));
        }
        let rest = word.strip_prefix(flag)?;
        let short = flag.len() == 2 && flag != "--";
        (short || rest.starts_with('=')).then_some((f, true))
    })
}

/// A word the shell may turn into other or several words as it runs the command: one with a part known only then
/// (a variable, a substitution), an unquoted glob, or in PowerShell a comma (an array, which a native command gets
/// as several arguments), a script block, or a `%` (after `--%`, PowerShell expands cmd-style `%VAR%`, which the
/// lexer keeps as text).
fn splits(w: &Word, dialect: Dialect) -> bool {
    w.dynamic || w.glob || w.extglob || (dialect == Dialect::Pwsh && (w.block || w.text.contains([',', '%'])))
}

/// Whether `argv` matches `pattern`: the command name, then the pattern's words as the first positional
/// arguments (options may sit between them, with or without a value), and its options anywhere before `--`.
pub(crate) fn matches_prefix(argv: &[String], pattern: &[String]) -> bool {
    let (Some(first), Some(name)) = (argv.first(), pattern.first()) else {
        return false;
    };
    if command_name(first) != command_name(name) {
        return false;
    }
    let tokens: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    let end = tokens.iter().position(|t| *t == "--").unwrap_or(tokens.len());
    let (opts, words): (Vec<&str>, Vec<&str>) = pattern[1..]
        .iter()
        .map(String::as_str)
        .partition(|p| p.starts_with('-') && p.len() > 1);
    if !opts.iter().all(|o| has_option(&tokens[..end], o)) {
        return false;
    }
    if words.is_empty() {
        return true;
    }
    // Positional words in order; an option before a word may or may not take the next token as its value.
    let n = tokens.len();
    let m = words.len();
    let mut reach = vec![vec![false; m + 1]; n + 2];
    reach[0][0] = true;
    for i in 0..=n {
        for j in 0..m {
            if !reach[i][j] || i >= n {
                continue;
            }
            let t = tokens[i];
            if t == words[j] {
                reach[i + 1][j + 1] = true;
            }
            if t.starts_with('-') && t.len() > 1 && t != "--" {
                reach[i + 1][j] = true;
                if i + 2 <= n {
                    reach[i + 2][j] = true;
                }
            }
        }
    }
    (0..=n).any(|i| reach[i][m])
}

fn has_option(tokens: &[&str], opt: &str) -> bool {
    if let Some(long) = opt.strip_prefix("--") {
        return tokens
            .iter()
            .any(|t| *t == opt || t.strip_prefix("--").is_some_and(|b| b.starts_with(&format!("{long}="))));
    }
    let letters: Vec<char> = opt[1..].chars().collect();
    tokens.iter().any(|t| {
        *t == opt
            || (letters.len() == 1
                && t.starts_with('-')
                && !t.starts_with("--")
                && t.len() > 2
                && t[1..].chars().all(|c| c.is_ascii_alphabetic())
                && t[1..].contains(letters[0]))
    })
}

/// Whether a command matches a [`CommandMatch`].
pub(crate) fn matches_command(cm: &CommandMatch, argv: &[String]) -> bool {
    let Some(first) = argv.first() else { return false };
    match cm {
        CommandMatch::Name { name, args } => {
            if args.is_empty() {
                return command_name(first) == command_name(name);
            }
            let mut pattern = vec![name.clone()];
            pattern.extend(args.iter().cloned());
            matches_prefix(argv, &pattern)
        }
        CommandMatch::Sha256 { basename_sha256 } => {
            crate::sha256::hex(command_name(first).as_bytes()).eq_ignore_ascii_case(basename_sha256.trim())
        }
    }
}

/// A segment of a configured test command, as a reviewer may run it (R-REV-01): its words, the wrappers it runs
/// under and the variables it sets, each exactly as configured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TestSeg {
    words: Vec<String>,
    wrappers: Vec<String>,
    env: Vec<(String, String)>,
}

/// The test commands, each segment of each command on its own.
fn test_segments(commands: &[String]) -> Vec<TestSeg> {
    let mut out = Vec::new();
    for c in commands {
        if let Ok(segs) = lex::lex(c, Shell::Sh) {
            for s in segs {
                if !s.words.is_empty() && !s.dynamic {
                    out.push(TestSeg {
                        words: s.argv(),
                        wrappers: s.wrappers.clone(),
                        env: s.env.clone(),
                    });
                }
            }
        }
    }
    out
}

/// The segment's standard output goes to a file or into a filter that bounds it (`head`, `tail`, `grep` ...).
fn output_contained(segs: &[Seg], i: usize) -> bool {
    let seg = &segs[i];
    if seg.redirects.iter().any(|r| r.writes() && r.stdout) {
        return true;
    }
    if seg.sep != Sep::Pipe {
        return false;
    }
    let Some(next) = segs[i + 1..].iter().find(|s| s.depth <= seg.depth) else {
        return false;
    };
    next.words.first().is_some_and(|w| {
        matches!(
            command_name(&w.text).as_str(),
            "head"
                | "tail"
                | "grep"
                | "egrep"
                | "fgrep"
                | "rg"
                | "wc"
                | "select-object"
                | "select"
                | "select-string"
                | "sls"
                | "measure-object"
                | "measure"
                | "findstr"
        )
    })
}

fn reviewer_git(sub: &str, call: &GitCall) -> Option<Hit> {
    let deny = |what: String| Some(hit(Rule::Rev01, What::NotAllowed(what)));
    for g in &call.globals {
        match g {
            GitGlobal::Config { key, .. } => {
                let k = key.to_lowercase();
                if !(k.starts_with("color.") || k == "core.quotepath") {
                    return deny(format!("git -c {key}"));
                }
            }
            GitGlobal::Unknown(u) => return deny(format!("git {u}")),
            _ => {}
        }
    }
    const READ: &[&str] = &[
        "log",
        "show",
        "diff",
        "status",
        "rev-parse",
        "ls-files",
        "ls-tree",
        "cat-file",
        "grep",
        "blame",
        "merge-base",
        "describe",
        "for-each-ref",
        "shortlog",
        "name-rev",
        "version",
        "help",
    ];
    let written_bad = call.args.iter().any(|a| match a {
        GitArg::Unknown { written, .. } => {
            written.starts_with("--output")
                || written.starts_with("--open-files-in-pager")
                || (sub == "grep" && grep_opens_pager(written))
        }
        _ => false,
    });
    // SEC.c2: the options that name a program to run for a remote (`--upload-pack`, `--receive-pack`, `--exec`),
    // whatever the subcommand. A remote's `ext::` URL is only read by the transport subcommands, none of them a read.
    let runs_remote = call.args.iter().any(|a| match a {
        GitArg::Unknown { written, .. } => ["upload-pack", "receive-pack", "exec"]
            .iter()
            .any(|o| long_prefix(written, o, 4)),
        GitArg::Opt { name, .. } => matches!(name.as_str(), "upload-pack" | "receive-pack" | "exec"),
        _ => false,
    });
    if runs_remote {
        return deny(format!("git {sub} with a program run for a remote"));
    }
    // `--ext-diff`, `--textconv` and `cat-file --filters` run programs named in the repository config.
    let runs_program = call.args.iter().any(|a| match a {
        GitArg::Unknown { written, .. } => {
            long_prefix(written, "ext-diff", 3) || long_prefix(written, "textconv", 5) || written == "--filters"
        }
        GitArg::Opt { name, .. } => matches!(name.as_str(), "ext-diff" | "textconv" | "filters"),
        _ => false,
    });
    if READ.contains(&sub) {
        if runs_program {
            return deny(format!("git {sub} with an external diff or text conversion"));
        }
        return written_bad.then(|| {
            hit(
                Rule::Rev01,
                What::NotAllowed(format!("git {sub} with an output file or pager")),
            )
        });
    }
    match sub {
        "branch" | "tag" => {
            let listing = call.has("list") || (sub == "tag" && call.has("verify"));
            let options_ok = call.args.iter().all(|a| match a {
                GitArg::Opt { name, .. } => LIST_FLAGS.contains(&name.as_str()) || (sub == "tag" && name == "verify"),
                GitArg::Positional(_) | GitArg::EndOfOptions => true,
                _ => false,
            });
            let positionals_ok = call.positionals().is_empty() || listing;
            (!(options_ok && positionals_ok))
                .then(|| hit(Rule::Rev01, What::NotAllowed(format!("git {sub} (only listing)"))))
        }
        "worktree" => (call.positionals().first() != Some(&"list"))
            .then(|| hit(Rule::Rev01, What::NotAllowed("git worktree (only list)".into()))),
        _ => deny(format!("git {sub}")),
    }
}

/// `git grep`'s `-O[<pager>]` or `--open-files-in-pager[=<pager>]` (`--op` is already unique), which runs the pager
/// on the files it found: alone, or in a bundle of short options before one that takes the rest as its value
/// (`-nO`, `-iOvim`; not `-eO`, a pattern).
fn grep_opens_pager(written: &str) -> bool {
    if long_prefix(written, "open-files-in-pager", 2) {
        return true;
    }
    let Some(letters) = written.strip_prefix('-').filter(|l| !l.starts_with('-')) else {
        return false;
    };
    for c in letters.chars() {
        match c {
            'O' => return true,
            'e' | 'f' | 'A' | 'B' | 'C' | 'm' => return false,
            _ => {}
        }
    }
    false
}

/// `--<full>` or a unique prefix of it at least `min` letters long, with or without `=value`.
fn long_prefix(arg: &str, full: &str, min: usize) -> bool {
    arg.strip_prefix("--")
        .map(|n| n.split_once('=').map_or(n, |(name, _)| name))
        .is_some_and(|n| n.len() >= min && full.starts_with(n))
}

/// The environment variables a reviewer may set before a read-only command: locale and display only.
fn reviewer_env_ok(name: &str) -> bool {
    let upper = name.to_uppercase();
    upper.starts_with("LC_")
        || matches!(
            upper.as_str(),
            "LANG" | "LANGUAGE" | "TZ" | "NO_COLOR" | "CLICOLOR" | "CLICOLOR_FORCE" | "TERM" | "COLUMNS" | "LINES"
        )
}

/// Why [`View::reviewer_program`] refuses a segment (R-REV-01).
const NAMED_BY_PATH: &str = "names its program by a path or a file name, not by the command's bare name";
const LOOKED_UP_HERE: &str =
    "is looked up by cmd, `start` or `Start-Process`, which search the current directory before PATH";
const RUN_BY_RUNNER: &str =
    "runs through a package or build runner, which runs a package's or the project's binary, not one on PATH";
const RUNS_IN_SCRATCH: &str =
    "runs from a scratch dir, where a program it looks up or a config it reads may be one written there";
const BASE_IN_SCRATCH: &str = "points the command at a scratch dir, where a config it reads may be one written there";
const BASE_COMPUTED: &str = "points the command at a directory or file that is only known when it runs";

/// Whether a command word names its program by its bare name, which the shell looks up on PATH: no directory, drive
/// or `.` first, and no extension but `.exe` (`git.exe` is git; `cat.cmd` or `cat.sh` is a file named like it).
fn bare_name(word: &str) -> bool {
    let lower = word.to_lowercase();
    let name = command_name(word);
    !word.is_empty()
        && !word.contains(['/', '\\', ':'])
        && !word.starts_with(['.', '~'])
        && (lower == name || lower == format!("{name}.exe"))
}

/// The wrappers that start the command they wrap through a PATH lookup of its name (`execvp`, a shell's own), or run
/// it in the same shell: the ones an allowlisted command may run under.
const PATH_WRAPPERS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "ash",
    "mksh",
    "pwsh",
    "powershell",
    "eval",
    "trap",
    "env",
    "command",
    "builtin",
    "exec",
    "nohup",
    "setsid",
    "time",
    "nice",
    "timeout",
    "stdbuf",
    "sudo",
    "doas",
    "find",
];

/// The wrappers that are a POSIX shell's own builtins or keywords, so no program is looked up for them.
const SH_BUILTIN_WRAPPERS: &[&str] = &["eval", "trap", "command", "builtin", "exec", "time"];

/// The allowlisted sh commands that are bash builtins: no program is looked up.
const SH_BUILTINS: &[&str] = &["cd", "pushd", "popd", "echo", "printf", "pwd", "true", "false"];

/// cmd's internal commands of the reviewer's allowlist: cmd runs them itself and looks up no program.
const CMD_INTERNAL: &[&str] = &["echo", "cd", "chdir", "pushd", "popd"];

/// The PowerShell aliases of [`PWSH_READ`] that PowerShell on Linux and macOS leaves to the native program of the
/// same name, which it then looks up on PATH.
const PWSH_NATIVE_ON_UNIX: &[&str] = &["cat", "ls", "sort", "diff", "compare", "write"];

/// The directories and files a `git` segment is pointed at by its global options, in order, each with whether it
/// moves where the next ones resolve from (`-C`): `-C`, `--git-dir` and `--work-tree`.
fn git_bases(seg: &Seg) -> Vec<(bool, Word)> {
    let call = git::parse(&seg.argv());
    call.globals
        .iter()
        .filter_map(|g| {
            let (moves, v) = match g {
                GitGlobal::Dir(d) => (true, d),
                GitGlobal::GitDir(d) | GitGlobal::WorkTree(d) => (false, d),
                _ => return None,
            };
            let from = seg
                .words
                .iter()
                .find(|w| w.text == *v || w.text.ends_with(&format!("={v}")))
                .cloned()
                .unwrap_or_default();
            Some((
                moves,
                Word {
                    text: v.clone(),
                    ..from
                },
            ))
        })
        .collect()
}

/// The values of the value-taking global options of a CLI command (`-C DIR`, `--project=DIR`, `--config FILE`
/// ...), anywhere before `--`, taken as paths: a project, a directory or a config the CLI reads. `-C` moves where
/// the next ones resolve from. A value an option lacks is left to the CLI, which refuses the command.
fn cli_bases(seg: &Seg, flags: &[GlobalFlag]) -> Vec<(bool, Word)> {
    let mut out = Vec::new();
    let words = seg.words.get(1..).unwrap_or_default();
    let mut i = 0;
    while let Some(w) = words.get(i) {
        i += 1;
        if w.text == "--" {
            break;
        }
        let Some((f, joined)) = global_flag(&w.text, flags) else {
            continue;
        };
        if !f.value {
            continue;
        }
        let moves = f.flag == "-C";
        if joined {
            let rest = &w.text[f.flag.len()..];
            let text = rest.strip_prefix('=').unwrap_or(rest).to_string();
            out.push((moves, Word { text, ..w.clone() }));
        } else if let Some(v) = words.get(i) {
            out.push((moves, v.clone()));
            i += 1;
        }
    }
    out
}

const SH_READ: &[&str] = &[
    "ls", "cat", "head", "tail", "wc", "grep", "egrep", "fgrep", "rg", "sort", "uniq", "cut", "diff", "cmp", "stat",
    "file", "pwd", "echo", "printf", "find", "cd", "pushd", "popd", "true", "false",
];

const PWSH_READ: &[&str] = &[
    "get-content",
    "gc",
    "cat",
    "type",
    "get-childitem",
    "gci",
    "dir",
    "ls",
    "select-string",
    "sls",
    "measure-object",
    "measure",
    "sort-object",
    "sort",
    "select-object",
    "select",
    "get-location",
    "gl",
    "pwd",
    "write-output",
    "echo",
    "write",
    "get-item",
    "gi",
    "compare-object",
    "compare",
    "diff",
    "test-path",
    "resolve-path",
    "rvpa",
    "where-object",
    "where",
    "?",
    "foreach-object",
    "foreach",
    "%",
    "format-table",
    "ft",
    "format-list",
    "fl",
    "out-string",
    "get-unique",
    "gu",
    "group-object",
    "group",
    "set-location",
    "sl",
    "cd",
    "chdir",
    "push-location",
    "pushd",
    "pop-location",
    "popd",
];

/// Whether `gh api` writes to an endpoint that moves a branch: refs, contents, merges or branch settings. A
/// write is an explicit non-GET method or a field (`-f`, `-F`, `--input`), which makes gh send a POST.
///
/// The GraphQL endpoint takes every request as a POST, so its method says nothing: a GraphQL call is refused when
/// its query text holds a `mutation` (`mergePullRequest`, `createRef`, `updateRef` ...) or when the query is not
/// on the command line at all (`query=@file`, `--input`), where the policy cannot read it.
fn gh_api_writes_refs(argv: &[String]) -> bool {
    if argv.get(1).is_none_or(|w| w != "api") {
        return false;
    }
    let a: Vec<String> = argv.iter().skip(2).map(|w| w.to_ascii_lowercase()).collect();
    let mut method: Option<String> = None;
    let mut fields = false;
    let mut values: Vec<&str> = Vec::new();
    let mut input = false;
    let mut endpoint: Option<&str> = None;
    let mut i = 0;
    while i < a.len() {
        let w = a[i].as_str();
        if w == "-x" || w == "--method" {
            method = a.get(i + 1).cloned();
            i += 2;
            continue;
        }
        if let Some(m) = w
            .strip_prefix("--method=")
            .or_else(|| w.strip_prefix("-x").filter(|m| !m.is_empty()))
        {
            method = Some(m.to_string());
        } else if matches!(w, "-f" | "-F" | "--field" | "--raw-field" | "--input")
            || w.starts_with("--field=")
            || w.starts_with("--raw-field=")
            || w.starts_with("--input=")
        {
            fields = true;
            input |= w == "--input" || w.starts_with("--input=");
            if let Some((_, v)) = w.split_once('=') {
                values.push(v);
            } else {
                if let Some(v) = a.get(i + 1) {
                    values.push(v);
                }
                i += 1;
            }
        } else if !w.starts_with('-') && endpoint.is_none() {
            endpoint = Some(w);
        }
        i += 1;
    }
    if endpoint.is_some_and(|e| e.trim_end_matches('/').rsplit('/').next() == Some("graphql")) {
        // A field's value is `name=value`; `name=@path` (or `@-`) reads the value from a file or standard input.
        let hidden = input
            || values
                .iter()
                .any(|v| v.split_once('=').is_some_and(|(_, x)| x.starts_with('@')));
        return hidden || values.iter().any(|v| v.contains("mutation"));
    }
    let writes = match method.as_deref() {
        Some(m) => m != "get" && m != "head",
        None => fields,
    };
    writes
        && endpoint.is_some_and(|e| {
            ["/git/", "/contents/", "/merges", "/merge", "/branches/"]
                .iter()
                .any(|p| e.contains(p))
        })
}

/// Whether a command prints a stored credential: `gh auth token`, `gh auth status -t`, `git credential fill`,
/// `cmdkey /list`, and `env` or `printenv` with no operand (the whole environment).
fn credential_command(argv: &[String], name: &str) -> bool {
    let a: Vec<String> = argv.iter().skip(1).map(|w| w.to_ascii_lowercase()).collect();
    let has = |w: &str| a.iter().any(|x| x == w);
    match name {
        "gh" => {
            a.first().is_some_and(|w| w == "auth")
                && (a.get(1).is_some_and(|w| w == "token") || has("-t") || has("--show-token"))
        }
        "git" => {
            // The subcommand: the first word that is neither a global option nor the value of `-c` or `-C`.
            let mut it = a.iter();
            let mut sub = None;
            while let Some(w) = it.next() {
                if w == "-c" || w == "-C" {
                    it.next();
                } else if !w.starts_with('-') {
                    sub = Some(w);
                    break;
                }
            }
            sub.is_some_and(|w| w == "credential" || w.starts_with("credential-"))
        }
        "git-credential-manager" | "git-credential-manager-core" | "git-credential-store" => true,
        "cmdkey" => has("/list") || a.iter().any(|w| w.starts_with("/list:")),
        "printenv" => a.iter().all(|w| w.starts_with('-')) || a.iter().any(|w| secret_name(w)),
        "env" => a.is_empty(),
        _ => false,
    }
}

/// Whether a variable name reads like a credential's: `GH_TOKEN`, `API_KEY`, `DB_PASSWORD`.
fn secret_name(name: &str) -> bool {
    const PARTS: &[&str] = &[
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "API_KEY",
        "APIKEY",
        "ACCESS_KEY",
        "PRIVATE_KEY",
        "CREDENTIAL",
    ];
    let up = name.to_ascii_uppercase();
    PARTS.iter().any(|p| up.contains(p))
}

/// Whether a word expands a variable named like a credential: `$GH_TOKEN`, `${API_KEY}`, `$env:NPM_TOKEN`.
fn secret_variable(w: &Word) -> bool {
    let t = &w.text;
    let mut rest = t.as_str();
    while let Some(i) = rest.find('$') {
        rest = &rest[i + 1..];
        let r = rest.strip_prefix('{').unwrap_or(rest);
        let r = if r.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("env:")) {
            &r[4..]
        } else {
            r
        };
        let name: String = r
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if secret_name(&name) {
            return true;
        }
    }
    false
}

/// The desktop app's binary name (app.md §3.12).
const APP_BINARY: &str = "caster-app";
/// The CLI command that starts the desktop app.
const APP_COMMAND: [&str; 2] = ["caster", "app"];
/// Programs that start whatever their arguments name: a file, a shortcut, a DLL entry point or a command line.
const APP_LAUNCHERS: &[&str] = &[
    "explorer",
    "rundll32",
    "invoke-item",
    "ii",
    "start",
    "start-process",
    "saps",
    "cmd",
    "pwsh",
    "powershell",
    "iex",
    "invoke-expression",
    "runas",
    "schtasks",
    "wmic",
    "conhost",
    "mshta",
    "cscript",
    "wscript",
    "xdg-open",
    "open",
    "wt",
    "forfiles",
    "msiexec",
    "invoke-wmimethod",
    "iwmi",
    "invoke-cimmethod",
];

/// Whether a text names the desktop app: its binary (`caster-app`, `caster-app.exe`), `caster app` written as
/// words or as a list (`"caster", "app"`), or the app's identifier.
pub(crate) fn names_app(text: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"(?i)\bcaster(?:\.exe)?[\s"'`,\-\[\]]{1,6}app\b|\blocal\.caster\.desktop\b"#)
            .expect("the app pattern compiles")
    })
    .is_match(text)
}

/// `cargo run` or `cargo r` (after an optional `+toolchain` and global options) with a `--manifest-path` that
/// names the app's crate. `-p`, `--package` and `--bin` need no check here: the lexer has already turned
/// `cargo run -p caster-app` into `caster-app`.
fn cargo_runs_app(argv: &[String]) -> bool {
    let Some(at) = lex::cargo_run_at(argv) else {
        return false;
    };
    let args = &argv[at + 1..];
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let args = &args[..end];
    args.iter().enumerate().any(|(i, a)| {
        let value = match a.strip_prefix("--manifest-path") {
            Some("") => args.get(i + 1).map(String::as_str),
            Some(v) => v.strip_prefix('='),
            None => None,
        };
        value.is_some_and(names_app)
    })
}

/// Whether a directory is the desktop app's crate or inside it (`crates/caster-app`): the name is the only
/// thing a `cargo run` or `tauri dev` started there shows of the app.
fn in_app_crate(cwd: &Path) -> bool {
    cwd.components()
        .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(APP_BINARY))
}

/// A command that builds and starts the project of its directory: `cargo run` or `cargo r` with no
/// `--manifest-path` (with `-p` or `--bin` the lexer has already named the binary), and Tauri's development run
/// (`cargo tauri dev`, `npx tauri dev`, `npm run tauri dev`).
fn dev_run(argv: &[String], name: &str) -> bool {
    if name == "cargo" && lex::cargo_run_at(argv).is_some() && !argv.iter().any(|a| a.starts_with("--manifest-path")) {
        return true;
    }
    (matches!(name, "tauri" | "cargo-tauri") && argv.get(1).is_some_and(|a| a == "dev"))
        || argv.windows(2).any(|w| w[0] == "tauri" && w[1] == "dev")
}

/// The script file a segment runs, and whether it is run by its path with no script extension (`true`: any path
/// that is not a Windows executable, where a native executable is no script). `false` for a path with a script
/// extension, a shell or an interpreter's first operand, `source` and `.`, and PowerShell's `-File`.
fn script_word<'s>(seg: &'s Seg, name: &str) -> Option<(&'s Word, bool)> {
    const SCRIPT_EXTS: &[&str] = &[
        "sh", "bash", "ps1", "psm1", "bat", "cmd", "py", "js", "mjs", "cjs", "ts", "vbs", "rb", "pl",
    ];
    const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "ash", "mksh"];
    const INTERPRETERS: &[&str] = &[
        "py", "pypy", "pypy3", "node", "nodejs", "bun", "deno", "perl", "ruby", "php", "cscript", "wscript", "tsx",
        "ts-node",
    ];
    let words = &seg.words;
    let first = words.first()?;
    let lower = first.text.to_lowercase();
    let base = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    let ext = base.rsplit_once('.').map(|(_, e)| e);
    if ext.is_some_and(|e| SCRIPT_EXTS.contains(&e)) {
        return Some((first, false));
    }
    if lower.contains(['/', '\\']) && !matches!(ext, Some("exe" | "com" | "dll" | "msi")) {
        return Some((first, true));
    }
    if matches!(name, "source" | ".") {
        return words.get(1).map(|w| (w, false));
    }
    if matches!(name, "pwsh" | "powershell") {
        let flag = words.iter().position(|w| {
            let l = w.text.to_lowercase();
            let f = l.trim_start_matches(['-', '/']);
            l.len() > f.len() && (f == "f" || (f.len() >= 2 && "file".starts_with(f)))
        })?;
        return words.get(flag + 1).map(|w| (w, false));
    }
    let interpreter = SHELLS.contains(&name) || name.starts_with("python") || INTERPRETERS.contains(&name);
    if !interpreter {
        return None;
    }
    let mut i = 1;
    if name == "deno" && words.get(1).is_some_and(|w| w.text == "run") {
        i = 2;
    }
    while let Some(w) = words.get(i) {
        let t = w.text.as_str();
        if t == "--" {
            return words.get(i + 1).map(|w| (w, false));
        }
        if t == "-m" {
            // A module, not a file.
            return None;
        }
        if !t.starts_with(['-', '+']) {
            return Some((w, false));
        }
        // `sh -o pipefail script`: the option's value is no operand.
        i += if SHELLS.contains(&name) && matches!(t, "-o" | "+o") {
            2
        } else {
            1
        };
    }
    None
}

/// Whether a command runs code given inline on its command line: `python -c`, `node -e`, `perl -e`, `ruby -e`,
/// `php -r`, `deno eval`.
fn inline_code(argv: &[String], name: &str) -> bool {
    // The interpreter's own options: the words before the script, the module or the first operand.
    let opts = || {
        argv.iter()
            .skip(1)
            .map(String::as_str)
            .take_while(|w| w.starts_with('-') && *w != "-m" && *w != "--")
    };
    let python = name.starts_with("python") || matches!(name, "py" | "pypy" | "pypy3");
    if python {
        // `-c` alone or at the end of a cluster (`-Ic`, `-uc`).
        return opts().any(|w| w.len() > 1 && !w.starts_with("--") && w.ends_with('c'));
    }
    match name {
        "node" | "nodejs" | "bun" => opts().any(|w| matches!(w, "-e" | "-p" | "--eval" | "--print" | "-pe")),
        "deno" => argv.get(1).is_some_and(|w| w == "eval"),
        "perl" | "ruby" => opts().any(|w| w.starts_with("-e") || w.starts_with("-E")),
        "php" => opts().any(|w| w == "-r"),
        _ => false,
    }
}

/// Whether a command reads every file below its path arguments: a recursive search, copy or archive. Its read
/// targets then reach a whole tree, so a directory that holds a secret path is refused like the secret itself.
fn recursive_read(seg: &Seg, name: &str) -> bool {
    let flags = || seg.words.iter().skip(1).map(|w| w.text.as_str());
    // A short-option cluster (`-rn`, `-Ra`) that holds one of `letters`.
    let cluster = |w: &str, letters: &[char]| {
        w.len() > 1 && w.starts_with('-') && !w.starts_with("--") && w[1..].chars().any(|c| letters.contains(&c))
    };
    // A PowerShell `-Recurse`, abbreviated or not.
    let recurse = |w: &str| {
        let l = w.to_ascii_lowercase();
        l.len() >= 2 && l.starts_with('-') && "-recurse".starts_with(l.as_str())
    };
    match name {
        "rg" | "ag" | "ack" | "find" | "fd" | "tar" | "bsdtar" | "zip" | "7z" | "7za" | "jar" | "rsync"
        | "robocopy" | "xcopy" | "compress-archive" => true,
        "grep" | "egrep" | "fgrep" | "zgrep" => flags().any(|w| {
            cluster(w, &['r', 'R'])
                || matches!(w, "--recursive" | "--dereference-recursive" | "--directories=recurse")
                || w.starts_with("--directories=r")
        }),
        "cp" | "scp" => flags().any(|w| cluster(w, &['r', 'R', 'a']) || matches!(w, "--recursive" | "--archive")),
        "ls" => flags().any(|w| cluster(w, &['R']) || w == "--recursive" || (w.len() >= 4 && recurse(w))),
        "get-childitem" | "gci" | "dir" | "copy-item" | "copy" | "cpi" | "select-string" | "sls" => {
            flags().any(recurse)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(words: &[&str]) -> Vec<String> {
        words.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn prefix_matching_skips_options() {
        let pat = v(&["tool", "go"]);
        assert!(matches_prefix(&v(&["tool", "go"]), &pat));
        assert!(matches_prefix(&v(&["/opt/bin/TOOL.exe", "--json", "go"]), &pat));
        assert!(matches_prefix(&v(&["tool", "-C", "dir", "go", "x"]), &pat));
        assert!(!matches_prefix(&v(&["tool", "lane", "commit", "-m", "go"]), &pat));
        assert!(!matches_prefix(&v(&["tool", "gone"]), &pat));
        let pat = v(&["tool", "ask", "answer"]);
        assert!(matches_prefix(&v(&["tool", "ask", "--json", "answer", "1", "x"]), &pat));
        assert!(!matches_prefix(&v(&["tool", "ask", "add"]), &pat));
        let pat = v(&["agent", "-p"]);
        assert!(matches_prefix(&v(&["agent", "--model", "m", "-p", "hi"]), &pat));
        assert!(matches_prefix(&v(&["agent", "-cp"]), &pat));
        assert!(!matches_prefix(&v(&["agent", "--", "-p"]), &pat));
        let pat = v(&["agent", "--print"]);
        assert!(matches_prefix(&v(&["agent", "--print=json"]), &pat));
    }

    #[test]
    fn sha256_command_match() {
        let cm = CommandMatch::Sha256 {
            basename_sha256: crate::sha256::hex(b"tool"),
        };
        assert!(matches_command(&cm, &v(&["C:\\bin\\Tool.EXE", "x"])));
        assert!(!matches_command(&cm, &v(&["tools"])));
    }

    /// SEC.c2: the names `read`, `mapfile`, `getopts` and `printf -v` assign, and the option values they skip.
    #[test]
    fn builtin_assigns_names_the_variables_set() {
        let names = |cmd: &str| -> Vec<String> {
            let segs = lex::lex(cmd, Shell::Sh).expect("lexes");
            let w = &segs.iter().find(|s| !s.words.is_empty()).expect("a command").words;
            builtin_assigns(&command_name(&w[0].text), &w[1..])
                .into_iter()
                .map(str::to_string)
                .collect()
        };
        assert_eq!(names("read -r -p 'Go? ' a b"), ["a", "b"]);
        assert_eq!(names("read -raX -t 5 y"), ["X", "y"]);
        assert_eq!(names("read -a X"), ["X"]);
        assert_eq!(names("mapfile -t -n 3 X"), ["X"]);
        assert_eq!(names("readarray -tC cb -c 1 X"), ["X"]);
        assert_eq!(names("getopts ab: X"), ["X"]);
        assert_eq!(names("printf -v X '%s' -v Y"), ["X"]);
        assert_eq!(names("printf -vX y"), ["X"]);
        assert_eq!(names("printf '%s' X"), Vec::<String>::new());
        assert_eq!(names(r#"read "$v""#), ["$v"]);
    }

    #[test]
    fn git_env_names() {
        assert!(git_env_denied("git_dir", "x"));
        assert!(git_env_denied("GIT_CONFIG_KEY_0", "core.hooksPath"));
        assert!(git_env_denied("HUSKY", "0"));
        assert!(!git_env_denied("HUSKY", "1"));
        assert!(git_env_denied("SKIP", ""));
        assert!(!git_env_denied("GIT_AUTHOR_NAME", "x"));
        assert_eq!(
            dotnet_env_assignments("[Environment]::SetEnvironmentVariable('GIT_DIR', 'x')"),
            [Some("GIT_DIR".to_string())]
        );
        // SEC.c2: every call, a computed name, a word that is not a call (fail closed), and no offset moved by a
        // character that lowercases longer.
        assert_eq!(
            dotnet_env_assignments(
                "echo 'İ'; [Environment]::SetEnvironmentVariable('A', '1'); \
                 [System.Environment]::SetEnvironmentVariable($n, $null); echo SetEnvironmentVariable"
            ),
            [Some("A".to_string()), None, None]
        );
    }

    /// The R-REV-01 path for `caster` ops with effect Read, through `PolicySpec::read_commands`: a listed
    /// prefix passes for the reviewer, anything else still meets the allowlist.

    #[test]
    fn reviewer_read_ops_follow_read_commands() {
        let p = PolicySpec {
            actor: crate::Actor::Reviewer,
            roots: crate::Roots {
                repo: PathBuf::from(if cfg!(windows) { "C:/w/repo" } else { "/w/repo" }),
                ..Default::default()
            },
            ..Default::default()
        };
        let listed = vec![v(&["caster", "status"])];
        let mut view = View::from_policy(&p);
        view.read_commands = &listed;
        let canon = |_: &Path| None;
        let at = At {
            cwd: view.default_cwd(),
            branch: None,
            canon: &canon,
            read: None,
        };
        assert_eq!(view.command("caster status --json", Shell::Sh, false, &at), Out::Allow);
        assert!(matches!(
            view.command("caster lane commit G1 -m x", Shell::Sh, false, &at),
            Out::Deny(Hit { rule: Rule::Rev01, .. })
        ));
        view.read_commands = &[];
        assert!(matches!(
            view.command("caster status --json", Shell::Sh, false, &at),
            Out::Deny(Hit { rule: Rule::Rev01, .. })
        ));
    }

    /// A Read op withheld from reviewers (specialists §9.3) is denied before the allowlist: also when a global
    /// option's value spells a listed op, which the permissive prefix match would otherwise take for that op.
    #[test]
    fn reviewer_withheld_reads_are_denied_before_the_allowlist() {
        let p = PolicySpec {
            actor: crate::Actor::Reviewer,
            roots: crate::Roots {
                repo: PathBuf::from(if cfg!(windows) { "C:/w/repo" } else { "/w/repo" }),
                ..Default::default()
            },
            read_commands: vec![v(&["caster", "status"]), v(&["caster", "slice", "show"])],
            withheld_commands: vec![v(&["caster", "specialist", "show"])],
            ..Default::default()
        };
        let canon = |_: &Path| None;
        let check = |kind: Actor, cmd: &str| {
            let mut spec = p.clone();
            spec.actor = kind;
            let view = View::from_policy(&spec);
            let at = At {
                cwd: view.default_cwd(),
                branch: None,
                canon: &canon,
                read: None,
            };
            view.command(cmd, Shell::Sh, false, &at)
        };
        let denied = |cmd: &str| match check(Actor::Reviewer, cmd) {
            Out::Deny(h) => {
                assert_eq!(h.rule, Rule::Rev01, "{cmd}");
                assert_eq!(h.what, What::NotAllowed("caster specialist show".into()), "{cmd}");
            }
            other => panic!("{cmd}: {other:?}"),
        };
        denied("caster specialist show x");
        denied("caster --json specialist show x");
        denied("caster --config status specialist show x");
        denied("caster -C status specialist show x");
        denied("caster.exe --format json specialist show x");
        assert_eq!(check(Actor::Reviewer, "caster status --json"), Out::Allow);
        assert_eq!(check(Actor::Reviewer, "caster slice show G1-S1"), Out::Allow);
        // The digest reads as a reviewer does; no other actor meets the reviewer's allowlist.
        assert!(matches!(check(Actor::Digest, "caster specialist show x"), Out::Deny(_)));
        assert_eq!(check(Actor::Orchestrator, "caster specialist show x"), Out::Allow);
    }

    /// caster's global options as `caster_op::GLOBAL_FLAGS` lists them (a caster-cli test keeps that table equal to
    /// the clap tree).
    fn caster_flags() -> Vec<GlobalFlag> {
        let value = ["--format", "-C", "--project", "--config", "--contract"];
        let switch = [
            "--json",
            "--yes",
            "--quiet",
            "--no-color",
            "--timings",
            "-h",
            "--help",
            "-V",
            "--version",
        ];
        let value = value.iter().map(|f| GlobalFlag::new(*f, true));
        value.chain(switch.iter().map(|f| GlobalFlag::new(*f, false))).collect()
    }

    /// A reviewer's spec with a few listed reads, as caster-hooks fills it.
    fn reviewer_spec() -> PolicySpec {
        PolicySpec {
            actor: crate::Actor::Reviewer,
            roots: crate::Roots {
                repo: PathBuf::from(if cfg!(windows) { "C:/w/repo" } else { "/w/repo" }),
                ..Default::default()
            },
            read_commands: vec![
                v(&["caster", "status"]),
                v(&["caster", "slice", "show"]),
                v(&["caster", "ask", "list"]),
            ],
            withheld_commands: vec![v(&["caster", "specialist", "show"])],
            global_flags: caster_flags(),
            ..Default::default()
        }
    }

    fn check_as(spec: &PolicySpec, actor: Actor, cmd: &str, shell: Shell) -> Out {
        let mut spec = spec.clone();
        spec.actor = actor;
        let view = View::from_policy(&spec);
        let canon = |_: &Path| None;
        let at = At {
            cwd: view.default_cwd(),
            branch: None,
            canon: &canon,
            read: None,
        };
        view.command(cmd, shell, false, &at)
    }

    /// R-REV-01 (SEC.b): every global option that takes a value takes it, in each spelling and wherever it sits, so
    /// the value never passes for an allowlisted op's word: `caster --config status lane commit` runs `lane commit`
    /// and is denied, for the reviewer and the digest (the planner and the decider act as the reviewer), while the
    /// same option before a listed op still passes.
    #[test]
    fn reviewer_global_option_values_cannot_hide_the_op() {
        let spec = reviewer_spec();
        let roles = [Actor::Reviewer, Actor::Digest];
        for (flag, good) in [
            ("--config", "status"),
            ("--project", "status"),
            ("-C", "status"),
            ("--format", "json"),
            ("--contract", "1"),
        ] {
            let mut spellings = vec![format!("{flag} status"), format!("{flag}=status")];
            let mut allowed = vec![format!("{flag} {good}"), format!("{flag}={good}")];
            if flag == "-C" {
                spellings.push("-Cstatus".into());
                allowed.push("-Cstatus".into());
            }
            for actor in roles {
                for opt in &spellings {
                    for refused in [
                        "lane commit G1-S1 -m x",
                        "queue note looked",
                        "ask add --title t",
                        "slice list",
                    ] {
                        for cmd in [
                            format!("caster {opt} {refused}"),
                            format!("caster.exe --json {opt} {refused}"),
                        ] {
                            match check_as(&spec, actor, &cmd, Shell::Sh) {
                                Out::Deny(h) => assert_eq!(h.rule, Rule::Rev01, "{actor:?}: {cmd}"),
                                other => panic!("{actor:?}: {cmd}: {other:?}"),
                            }
                        }
                    }
                    // Between a group's words too: `ask --config list add` runs `ask add`.
                    let cmd = format!("caster ask {} add --title t", opt.replace("status", "list"));
                    assert!(matches!(check_as(&spec, actor, &cmd, Shell::Sh), Out::Deny(_)), "{cmd}");
                    // The same spelling in PowerShell.
                    let cmd = format!("caster {opt} lane commit G1-S1");
                    assert!(
                        matches!(check_as(&spec, actor, &cmd, Shell::PowerShell), Out::Deny(_)),
                        "{cmd}"
                    );
                }
                for opt in &allowed {
                    for read in ["status", "slice show G1-S1 --json", "ask list"] {
                        for cmd in [
                            format!("caster {opt} {read}"),
                            format!("caster --json {opt} {read} --quiet"),
                        ] {
                            assert_eq!(check_as(&spec, actor, &cmd, Shell::Sh), Out::Allow, "{actor:?}: {cmd}");
                            let pwsh = check_as(&spec, actor, &cmd, Shell::PowerShell);
                            assert_eq!(pwsh, Out::Allow, "{actor:?}: {cmd}");
                        }
                    }
                    let cmd = format!("caster slice {opt} show G1-S1");
                    assert_eq!(check_as(&spec, actor, &cmd, Shell::Sh), Out::Allow, "{actor:?}: {cmd}");
                    let cmd = format!("caster status {opt}");
                    assert_eq!(check_as(&spec, actor, &cmd, Shell::Sh), Out::Allow, "{actor:?}: {cmd}");
                }
            }
        }
        // Brace expansion makes the words first (SEC.a): `{status,lane}` is `status lane`.
        for cmd in [
            "caster --config {status,lane} commit G1-S1",
            "caster {--config,status} lane commit G1-S1",
        ] {
            assert!(
                matches!(check_as(&spec, Actor::Reviewer, cmd, Shell::Sh), Out::Deny(_)),
                "{cmd}"
            );
        }
        // Other actors meet no allowlist, and the owner's ops stay R-OWN-01's whatever comes before them.
        let mut owner = spec.clone();
        owner.owner_commands = vec![v(&["caster", "hold"])];
        for actor in roles {
            let out = check_as(&owner, actor, "caster --config status hold", Shell::Sh);
            assert!(matches!(out, Out::Deny(Hit { rule: Rule::Own01, .. })), "{out:?}");
        }
        let cmd = "caster --config status lane commit G1-S1 -m x";
        assert_eq!(check_as(&spec, Actor::Orchestrator, cmd, Shell::Sh), Out::Allow);
        assert_eq!(check_as(&spec, Actor::Lane, cmd, Shell::Sh), Out::Allow);
    }

    /// R-REV-01 (SEC.b): before an allowlisted op's words are all read, a word the global options do not explain
    /// keeps the command off the allowlist, because the op it runs is not known (fail closed): an unknown option, an
    /// option missing its value (or whose value is the next option), a value given to a switch, `--`, and a word
    /// the shell may turn into several. After the op's words, they are the op's own and change nothing.
    #[test]
    fn reviewer_unreadable_global_options_are_denied() {
        let spec = reviewer_spec();
        let unread = |cmd: &str, shell: Shell, word: &str| {
            for actor in [Actor::Reviewer, Actor::Digest] {
                match check_as(&spec, actor, cmd, shell) {
                    Out::Deny(Hit {
                        rule: Rule::Rev01,
                        what: What::CliUnread(w, _),
                    }) => assert_eq!(w, word, "{cmd}"),
                    other => panic!("{actor:?}: {cmd}: {other:?}"),
                }
            }
        };
        unread("caster --bogus status", Shell::Sh, "--bogus");
        unread("caster --conf status", Shell::Sh, "--conf");
        unread("caster --plan status", Shell::Sh, "--plan");
        unread("caster --config", Shell::Sh, "--config");
        unread("caster -C", Shell::Sh, "-C");
        unread("caster --config --json status", Shell::Sh, "--config");
        unread("caster -C -V status", Shell::Sh, "-C");
        unread("caster --json=status ask add", Shell::Sh, "--json=status");
        unread("caster -hC status lane commit", Shell::Sh, "-hC");
        unread("caster -- status", Shell::Sh, "--");
        unread("caster slice --bogus show G1-S1", Shell::Sh, "--bogus");
        unread("caster slice -- show G1-S1", Shell::Sh, "--");
        unread("caster $OPT status", Shell::Sh, "$OPT");
        unread("caster --config $DIR status", Shell::Sh, "$DIR");
        unread("caster --config=$DIR status", Shell::Sh, "--config=$DIR");
        unread("caster --config s* status", Shell::Sh, "s*");
        unread("caster \"$OPT\" status", Shell::Sh, "$OPT");
        unread("caster --config $(echo x) status", Shell::Sh, "$(echo x)");
        unread("caster --config a,hold status", Shell::PowerShell, "a,hold");
        unread("caster --config=a,hold status", Shell::PowerShell, "--config=a,hold");
        unread("caster $opt status", Shell::PowerShell, "$opt");
        // After `--%`, PowerShell passes the rest as it is, but for cmd-style `%VAR%`, which may hold spaces.
        unread("caster --% --config %X% status", Shell::PowerShell, "%X%");
        // A word that is no option and no listed op's word is simply not on the allowlist.
        for (cmd, shell) in [
            ("caster lane commit G1-S1 --bogus", Shell::Sh),
            ("caster", Shell::Sh),
            ("caster slice", Shell::Sh),
            ("caster help status", Shell::Sh),
            ("caster --% --config status lane commit", Shell::PowerShell),
        ] {
            match check_as(&spec, Actor::Reviewer, cmd, shell) {
                Out::Deny(Hit {
                    rule: Rule::Rev01,
                    what: What::NotAllowed(_),
                }) => {}
                other => panic!("{cmd}: {other:?}"),
            }
        }
        // Past the op's words, every word is the op's.
        for cmd in [
            "caster status --card",
            "caster status --bogus=1 -- x",
            "caster slice show $ID --json",
            "caster slice show G1-S1 --config",
            "caster --config - status",
            "caster --help status",
            "caster -C=status status",
        ] {
            assert_eq!(check_as(&spec, Actor::Reviewer, cmd, Shell::Sh), Out::Allow, "{cmd}");
        }
        // With no global options in the spec, none may come before the op.
        let mut bare = spec.clone();
        bare.global_flags.clear();
        assert!(matches!(
            check_as(&bare, Actor::Reviewer, "caster --json status", Shell::Sh),
            Out::Deny(Hit { rule: Rule::Rev01, .. })
        ));
        assert_eq!(
            check_as(&bare, Actor::Reviewer, "caster status --json", Shell::Sh),
            Out::Allow
        );
    }

    #[test]
    fn cli_reading_skips_global_options_with_their_values() {
        let flags = caster_flags();
        let read = |cmd: &str| {
            let segs = lex::lex(cmd, Shell::Sh).unwrap();
            read_cli(&segs[0], &flags)
        };
        let words = |ws: &[&str]| ws.iter().map(|w| (*w).to_string()).collect::<Vec<_>>();
        assert_eq!(
            read("caster --json -C d --config=f lane -Cx --format json commit G1 --plan x"),
            CliLine {
                words: words(&["lane", "commit", "G1"]),
                stop: Some(("--plan".into(), CLI_UNKNOWN)),
                at: 11,
            }
        );
        assert_eq!(
            read("caster --contract 2 status - x"),
            CliLine {
                words: words(&["status", "-", "x"]),
                stop: None,
                at: 6,
            }
        );
        assert_eq!(read("caster --project").stop, Some(("--project".into(), CLI_NO_VALUE)));
        assert_eq!(
            read("caster --version=1").stop,
            Some(("--version=1".into(), CLI_JOINED))
        );
        assert_eq!(read("caster -Vh").stop, Some(("-Vh".into(), CLI_JOINED)));
        assert_eq!(read("caster -- x").stop, Some(("--".into(), CLI_ESCAPE)));
        assert_eq!(read("caster --config ? x").stop, Some(("?".into(), CLI_SPLIT)));
        assert_eq!(read("caster --config ? x").at, 2);
        assert_eq!(read("caster ask $X").at, 2);
    }

    /// `decision add --from-question` is no owner act; the free-text form is (R-OWN-01).

    #[test]
    fn decision_add_from_question_is_not_an_owner_command() {
        let p = PolicySpec {
            actor: crate::Actor::Lane,
            owner_commands: vec![v(&["caster", "decision", "add"]), v(&["caster", "go"])],
            ..Default::default()
        };
        let view = View::from_policy(&p);
        let canon = |_: &Path| None;
        let at = At {
            cwd: view.default_cwd(),
            branch: None,
            canon: &canon,
            read: None,
        };
        for cmd in [
            "caster decision add --from-question 3",
            "caster decision add --from-question=3",
        ] {
            assert_eq!(view.command(cmd, Shell::Sh, false, &at), Out::Allow, "{cmd}");
        }
        for cmd in [
            "caster decision add \"ship it\"",
            "caster go",
            "caster decision add -- --from-question",
        ] {
            assert!(
                matches!(
                    view.command(cmd, Shell::Sh, false, &at),
                    Out::Deny(Hit { rule: Rule::Own01, .. })
                ),
                "{cmd}"
            );
        }
    }

    #[test]
    fn home_variables_expand() {
        let home = Path::new("/h");
        assert_eq!(expand_home_vars("$HOME/.ssh", Some(home)), "/h/.ssh");
        assert_eq!(expand_home_vars("${HOME}", Some(home)), "/h");
        assert_eq!(expand_home_vars("$env:USERPROFILE\\x", Some(home)), "/h\\x");
        assert_eq!(expand_home_vars("$HOMEDIR/x", Some(home)), "$HOMEDIR/x");
    }

    #[test]
    fn policy_pattern_sets_are_compiled_once_per_spec() {
        let mut spec = PolicySpec::default();
        spec.roots.repo = PathBuf::from("/policy-cache-test/repo");
        spec.protected_paths = vec!["caster.toml".into(), "docs/process/**".into()];
        spec.secret_paths = vec![".env".into()];
        let same = spec.clone();
        let mut edited = spec.clone();
        edited.protected_paths.push("extra/**".into());
        let a = View::from_policy(&spec);
        let b = View::from_policy(&same);
        assert!(
            Arc::ptr_eq(&a.protected, &b.protected),
            "an equal spec reuses the compiled protected set"
        );
        assert!(Arc::ptr_eq(&a.secret, &b.secret), "and the secret set");
        let c = View::from_policy(&edited);
        assert!(
            !Arc::ptr_eq(&a.protected, &c.protected),
            "an edited spec compiles its own"
        );
        assert!(Arc::ptr_eq(&a.secret, &c.secret), "the secret set did not change");
        assert!(c.protected.hits("/policy-cache-test/repo/extra/x", Reach::File, false));
        assert!(!a.protected.hits("/policy-cache-test/repo/extra/x", Reach::File, false));
    }

    /// The exempt set is cached by its own list: a spec without an exemption, or with another one, never reuses
    /// the set compiled for a charter spec, and the protected and secret sets stay shared.
    #[test]
    fn exempt_set_changes_compiled_set_cache_key() {
        let plain = PolicySpec {
            actor: crate::Actor::Lane,
            roots: crate::Roots {
                repo: PathBuf::from("/policy-exempt-cache-test/repo"),
                ..Default::default()
            },
            protected_paths: vec!["guarded/**".into()],
            ..Default::default()
        };
        let mut charter = plain.clone();
        charter.protected_exempt = vec!["guarded/mine/**".into()];
        let mut other = plain.clone();
        other.protected_exempt = vec!["guarded/theirs/**".into()];
        let c = View::from_policy(&charter);
        let p = View::from_policy(&plain);
        let o = View::from_policy(&other);
        let again = charter.clone();
        let again = View::from_policy(&again);
        assert!(
            Arc::ptr_eq(&c.protected, &p.protected),
            "the exemption leaves the protected set alone"
        );
        assert!(Arc::ptr_eq(&c.secret, &p.secret));
        assert!(
            Arc::ptr_eq(&c.exempt, &again.exempt),
            "an equal exemption reuses its set"
        );
        assert!(!Arc::ptr_eq(&c.exempt, &p.exempt), "no exemption, no shared set");
        assert!(!Arc::ptr_eq(&c.exempt, &o.exempt), "another exemption, another set");
        let k = "/policy-exempt-cache-test/repo/guarded/mine/x";
        let mut st = St::new(PathBuf::from("/policy-exempt-cache-test/repo"));
        assert!(c.protected.hits(k, Reach::File, false));
        assert!(c.exempt_covers(k, Reach::File, false, true, &st));
        assert!(
            !c.exempt_covers(k, Reach::File, false, false, &st),
            "an inexact target is never exempt"
        );
        assert!(!p.exempt_covers(k, Reach::File, false, true, &st));
        assert!(!o.exempt_covers(k, Reach::File, false, true, &st));
        st.inexact = true;
        assert!(
            !c.exempt_covers(k, Reach::File, false, true, &st),
            "nor a write after an extended glob or a change of directory"
        );
        st.inexact = false;
        st.cwd_known = false;
        assert!(
            !c.exempt_covers(k, Reach::File, false, true, &st),
            "nor one from an unknown cwd"
        );
    }
}
