//! The words of a deny. With the `primary` feature a deny says what was found and the command to use instead;
//! without it, and always for the guard, it says only that the action is not permitted, plus a neutral hint:
//! no rule ID, no rule text, no tool name (architecture §7.6).

use crate::engine::{Hit, Rule, What};

/// The reason every guard deny carries.
pub const GUARD_REASON: &str = "not permitted in this sandbox";

/// The neutral kinds a guard verdict's `rule` may hold, in no particular order: `neutral_kind` returns one of them
/// (a test keeps the two together), and a hint is printed only for one of these.
pub const GUARD_KINDS: &[&str] = &[
    "path", "publish", "hooks", "history", "branch", "command", "dynamic", "input",
];

/// The neutral kind of a deny: what the guard's `explain` prints and what a guard verdict's `rule` holds.
pub(crate) fn neutral_kind(h: &Hit) -> &'static str {
    match (h.rule, &h.what) {
        (Rule::Git01, _) => "publish",
        (Rule::Git02, _) => "hooks",
        (Rule::Git03, _) => "history",
        (Rule::Git04, _) => "branch",
        (Rule::Dynamic, _) | (_, What::NotLiteral(_)) => "dynamic",
        (Rule::Parse, _) => "input",
        (
            _,
            What::DeniedCommand(_)
            | What::Owner(_)
            | What::ReviewWrite(_)
            | What::MergeWrite(_)
            | What::AppLaunch(_)
            | What::AppScriptUnread(_),
        ) => "command",
        _ => "path",
    }
}

/// The neutral hint for a kind.
pub(crate) fn neutral_hint(kind: &str) -> &'static str {
    match kind {
        "publish" => "commit your work locally",
        "hooks" => "let the repository hooks run",
        "history" => "add new commits instead of rewriting history",
        "branch" => "stay on your branch",
        "dynamic" => "write the command and its paths literally",
        "input" => "write the command in a simpler form",
        "command" => "this command is not available here",
        _ => "stay inside this repository",
    }
}

/// The reason and hint of a deny from `check_bash` or `check_path`.
pub(crate) fn texts(h: &Hit) -> (String, Option<String>) {
    #[cfg(feature = "primary")]
    {
        rich(h)
    }
    #[cfg(not(feature = "primary"))]
    {
        let kind = neutral_kind(h);
        (GUARD_REASON.to_string(), Some(neutral_hint(kind).to_string()))
    }
}

#[cfg(feature = "primary")]
fn rich(h: &Hit) -> (String, Option<String>) {
    let s = |x: &str| Some(x.to_string());
    match &h.what {
        What::Unparsable => (
            "the command cannot be parsed, so no rule can check it".into(),
            s("write it as plain, separate commands"),
        ),
        What::Dynamic => (
            "the command name is only known when it runs, so no rule can check it".into(),
            s("write the command literally"),
        ),
        What::Ambiguous(w) => (
            format!("`{w}` is an ambiguous abbreviation of a guarded option"),
            s("spell the option out in full"),
        ),
        What::RawPush(what) => (
            format!("`{what}` reaches the remote; the only route there is `caster push`"),
            s("caster push"),
        ),
        What::NoVerify => (
            "skipping the git hooks is refused; the gate runs at every commit".into(),
            s("run the same command without --no-verify"),
        ),
        What::NoVerifyShort => (
            "`-n` on commit or merge skips the git hooks".into(),
            s("run the same command without -n"),
        ),
        What::HooksPathOverride => (
            "`-c core.hooksPath=` may name only the project's hooks dir".into(),
            s("caster lane commit <ID> -m \"<summary>\""),
        ),
        What::ConfigEnv => ("`--config-env` can swap the hooks dir".into(), None),
        What::ConfigInclude => ("`-c include.*` can load a config that swaps the hooks dir".into(), None),
        What::ExecPath => ("`--exec-path=<dir>` replaces git's own commands".into(), None),
        What::HooksPathConfig => (
            "changing core.hooksPath swaps the gate".into(),
            s("caster gate install"),
        ),
        What::GitEnv(name) => (
            format!("the environment variable {name} can skip or redirect the git hooks"),
            s("run the command without it"),
        ),
        What::Rewrite(what, branch) => (
            format!("`{what}` rewrites the protected branch `{branch}`"),
            s("add a new commit instead"),
        ),
        What::ReplaceRef(what) => (
            format!("`{what}` writes a replace ref, which makes one commit read as another; agents never do"),
            s("add a new commit instead"),
        ),
        What::CheckoutProtected(b) => (format!("subagents stay on their branch; `{b}` is protected"), None),
        What::Worktree(verb) => (format!("subagents do not run `git worktree {verb}`"), None),
        What::CleanOutsideScratch => (
            "`git clean` with -d, -x or -X may remove files only under the scratch dir".into(),
            s("git clean -fdx build/<ID>/"),
        ),
        What::ConfigWrite => (
            "subagents leave git config alone; only the --get, --get-all, --list and --show-origin forms read it"
                .into(),
            s("git config --get <key>"),
        ),
        What::Owner(cmd) => (
            format!("`{cmd}` is an owner command; agents cannot run it"),
            s("ask the owner"),
        ),
        What::ReviewWrite(cmd) => (
            format!("`{cmd}` records reviews and decisions, which only the orchestrator and the engine do"),
            s("end with your report: the engine records your step's output"),
        ),
        What::MergeWrite(cmd) => (
            format!("`{cmd}` runs a merge, which only the engine, the merger and the orchestrator do"),
            s("end with your report: the engine merges the slice itself"),
        ),
        What::AppLaunch(how) => (
            format!("{how} starts the desktop app, the owner's own surface; agents cannot launch it"),
            s("ask the owner to open it"),
        ),
        What::AppScriptUnread(script) => (
            format!(
                "the script `{script}` cannot be read in full as text (larger than {} KiB, not UTF-8, unreadable, \
                 or on a network path), so it cannot be cleared of starting the desktop app",
                crate::SCRIPT_MAX_BYTES / 1024
            ),
            s("run its commands directly, or save the script as UTF-8 text under the size cap on a local drive"),
        ),
        What::DeniedCommand(name) => (
            format!("`{name}` in this form starts, attaches to or resumes a session; agents may not"),
            None,
        ),
        What::Background => (
            "subagents run commands in the foreground".into(),
            s("run it without run_in_background, with a timeout of 600000 ms or less"),
        ),
        What::BackgroundOp => (
            "`&` leaves a process running in the background; subagents run in the foreground".into(),
            s("run it in the foreground; a long gate uses `caster gate run --detach` and `caster gate wait`"),
        ),
        What::Detached(name) => (
            format!("`{name}` detaches a process; subagents run in the foreground"),
            None,
        ),
        What::BulkDiff(what) => (
            format!("`{what}` prints whole patches into the orchestrator's context"),
            s("git diff --stat, or ask caster:digest for the detail"),
        ),
        What::LogRead(file) => (
            format!("reading `{file}` whole fills the orchestrator's context"),
            s("pipe it to tail or grep, or ask caster:digest"),
        ),
        What::Secret(path) => (
            format!("`{path}` is a credential path; no agent reads or writes it"),
            None,
        ),
        What::ExecutorHome => ("executor homes are never read or written by agents".into(), None),
        What::OpsWrite(path) => (
            format!("`{path}` holds caster's own records; agents do not write it"),
            s("use the caster command that records it"),
        ),
        What::Outside(path, root) => (format!("`{path}` is outside {root}"), None),
        What::Protected(path) => (
            format!("`{path}` is a protected path ([guard] protected_paths)"),
            s("report it in the lane report; the owner can allow it with allow-protected"),
        ),
        What::Decisions(path) => (
            format!("lanes do not edit STATUS or DECISIONS (`{path}`); the merge writes them"),
            None,
        ),
        What::ReviewRead(path) => (
            format!("a review never reads other reviews, the decisions or the ops dir (`{path}`)"),
            None,
        ),
        What::NotAllowed(cmd) => (
            format!("`{cmd}` is not on the reviewer's read-only allowlist"),
            s("use read-only commands and the configured test commands"),
        ),
        What::NetMember => (
            "a PowerShell .NET method call or member assignment can change files, so it is not on the reviewer's \
             read-only allowlist"
                .into(),
            s("use cmdlets and operators such as -like and -match, not methods"),
        ),
        What::ReviewerEnv(name) => (
            format!("the environment variable {name} can make a read-only command run another program"),
            s("run the command without it"),
        ),
        What::ScratchOnly(path) => (
            format!("reviewers write only under the scratch dir build/<ID>/, not `{path}`"),
            None,
        ),
        What::ReviewerWrite => ("reviewers and digests do not edit files".into(), None),
        What::Project(id, reason) => (format!("{reason} ({id})"), None),
        What::NotLiteral(word) => (
            format!("`{word}` is computed when the command runs, so it cannot be checked"),
            s("write the path literally"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_neutral_kinds_are_exactly_the_guard_kinds() {
        let hits = [
            Hit {
                rule: Rule::Git01,
                what: What::NoVerify,
            },
            Hit {
                rule: Rule::Git02,
                what: What::NoVerify,
            },
            Hit {
                rule: Rule::Git03,
                what: What::NoVerify,
            },
            Hit {
                rule: Rule::Git04,
                what: What::NoVerify,
            },
            Hit {
                rule: Rule::Dynamic,
                what: What::Dynamic,
            },
            Hit {
                rule: Rule::Parse,
                what: What::Unparsable,
            },
            Hit {
                rule: Rule::Exec01,
                what: What::DeniedCommand("x".into()),
            },
            Hit {
                rule: Rule::Path01,
                what: What::Outside("p".into(), "write"),
            },
        ];
        let mut got: Vec<&str> = hits.iter().map(neutral_kind).collect();
        got.sort_unstable();
        let mut want = GUARD_KINDS.to_vec();
        want.sort_unstable();
        assert_eq!(got, want);
    }
}
