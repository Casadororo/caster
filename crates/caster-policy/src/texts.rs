//! The words of a deny: what was found and the command to use instead.

use crate::engine::{Hit, What};

/// The reason and hint of a deny from `check_bash` or `check_path`.
pub(crate) fn texts(h: &Hit) -> (String, Option<String>) {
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
        What::OwnerUnread(word) => (
            format!(
                "`{word}` may become other or several words when the command runs, so the command may still be an \
                 owner command; agents cannot run those"
            ),
            s("write the command's words literally"),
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
        What::OpsWrite(path) => (
            format!("`{path}` holds caster's own records; agents do not write it"),
            s("use the caster command that records it"),
        ),
        What::Outside(path, root) => (format!("`{path}` is outside {root}"), None),
        What::Protected(path) => (
            format!("`{path}` is a protected path ([guard] protected_paths)"),
            s("report it in the lane report; the owner can allow it with allow-protected"),
        ),
        What::ProtectedShape(path, tool) => (
            format!(
                "this step may write `{path}` only with Write/Edit or as the first command of its own Bash call; no \
                 owner act is needed"
            ),
            if *tool {
                s("name the file by its plain path, with no `..` and no short (8.3) name")
            } else {
                s(
                    "write it with Write/Edit, or make the write the first command of a Bash call, not after a `cd`, \
                     inside `bash -c` or an archive's extraction, with the path written out (no glob, brace or `..`); \
                     make its directory in a call of its own",
                )
            },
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
        What::CliUnread(word, why) => (
            format!(
                "`{word}` {why}, so the op this command runs is not known; only read-only ops are on the reviewer's \
                 allowlist"
            ),
            s("name the op first, written literally, and put its options after it: `caster slice show <ID> --json`"),
        ),
        What::ByName(word, why) => (
            format!("`{word}` {why}, so it may run a program that is not on the reviewer's read-only allowlist"),
            s(
                "run the command by its bare name from the lane worktree, and name a scratch file by its path: \
               `cat build/<ID>/notes.txt`",
            ),
        ),
        What::ReviewerCwd(word, why) => (
            format!(
                "`{word}` runs from a directory this command does not show ({why}), which may be a scratch dir, so it \
                 may run a program that is not on the reviewer's read-only allowlist"
            ),
            s("run the `cd` to an existing directory as its own command first, or stay in the lane worktree"),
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
        What::Unprovable(word, why) => (
            format!("`{word}` may write other paths than it names ({why}), so it cannot be checked"),
            s("name each path literally, relative to the command's directory or absolute"),
        ),
        What::Arith(text) => (
            format!(
                "bash evaluates `{text}` from data, as arithmetic (where a value that holds `a[$(cmd)]` runs `cmd`) or \
                 as a prompt (where `$(cmd)` runs), so what runs is only known when it runs"
            ),
            s("use literal numbers and text, or compute the value in its own command (`expr`, `awk`)"),
        ),
        What::ToolRuns(tool, why) => (
            format!("`{tool}` runs a command that is only known when it runs ({why}), so no rule can check it"),
            s("write the command it should run literally, or run it as a command of its own"),
        ),
        What::MarkerEdit(what) => (
            format!(
                "`{what}` sets or removes a variable that marks an agent's environment, which caster's owner acts and \
                 writers read to refuse an agent; agents leave it as it is"
            ),
            s("run the command without changing the environment's markers"),
        ),
        What::MarkerDrop(form) => (
            format!(
                "`{form}` starts the command without the agent's marker in its environment, where caster cannot tell \
                 an agent runs it, and the program may be caster under another name; agents do not run commands this way"
            ),
            s("run the command directly, in the agent's own environment"),
        ),
        What::OwnerWrapped(form, word) => (
            format!(
                "`{form}` runs a command whose word `{word}` names caster or an owner command, or is only known when it \
                 runs, without the agent's marker, in a console of its own, or with words this check does not see; \
                 agents run caster only directly"
            ),
            s("run caster directly, by its name; owner commands are the owner's"),
        ),
        What::OwnerDef(word, why) => (
            format!("`{word}` {why}; agents do not define such an alias or function"),
            s("run the command it stands for directly; owner commands are the owner's"),
        ),
        What::Defines(name) => (
            format!(
                "`{name}` is an alias (or a function given as text), which makes a later command name run another \
                 command, while this check reads each command by its name"
            ),
            s("write the command it stands for in full"),
        ),
        What::CwdUnknown(path, why) => (
            format!("the command's directory is not known at this write (`{path}` as far as it shows): {why}"),
            s("write with an absolute path, or run the `cd` to an existing directory as its own command first"),
        ),
    }
}
