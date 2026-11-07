//! The git argv model (architecture §11). Git accepts unique prefixes of long options and bundled short flags,
//! so the model normalises both before any rule looks at them:
//!
//! - the subcommands rules care about (`commit`, `merge`, `push`, `config`, `reset`, `rebase`, `branch`,
//!   `checkout`, `switch`, `clean`, plus `pull`, `am` and `tag`) have a table of their options; an abbreviation
//!   that is a unique prefix (`--no-verif`, `--amen`) is expanded to the full option, the way git's
//!   parse-options does it (negations included), and an ambiguous one is kept as [`GitArg::Ambiguous`];
//! - bundled short flags are split (`-an` → `-a -n`), a short option that takes a value takes the rest of the
//!   bundle or the next word, and `--opt=value` is split into option and value;
//! - global options before the subcommand (`-C`, `-c`, `--config-env`, `--git-dir`, `--work-tree`,
//!   `--exec-path` ...) are parsed, not skipped.
//!
//! A value that belongs to an option (`-m "--no-verify"`) is data and never read as an option.

/// Whether an option takes a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Val {
    No,
    /// The next word, or the text after `=` (long) or the rest of the bundle (short).
    Req,
    /// Only attached: `--opt=value` or the rest of a short bundle.
    Opt,
}

use Val::{No, Opt, Req};

/// One subcommand's options: long names (with their value kind and whether `--no-<name>` exists), and short
/// letters mapped to a canonical name and whether the letter means the negated form.
struct Table {
    long: &'static [(&'static str, Val, bool)],
    short: &'static [(char, &'static str, Val, bool)],
}

/// One argument after the subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GitArg {
    /// A known option, under its full long name (or its letter, for an option that has none). `negated` is
    /// true for `--no-<name>`, and for `--<rest>` of an option named `no-<rest>`. `letter` is the short flag it
    /// was written as.
    Opt {
        name: String,
        negated: bool,
        value: Option<String>,
        letter: Option<char>,
    },
    /// A long-option abbreviation that matches several options; git refuses it.
    Ambiguous {
        written: String,
        candidates: Vec<String>,
    },
    /// An option the subcommand's table does not know, or any option of a subcommand without a table.
    Unknown {
        written: String,
        value: Option<String>,
    },
    Positional(String),
    /// `--`: every later argument is positional.
    EndOfOptions,
}

/// A global option (before the subcommand).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GitGlobal {
    /// `-C <dir>`.
    Dir(String),
    /// `-c <key>[=<value>]`; the key as written.
    Config {
        key: String,
        value: Option<String>,
    },
    /// `--config-env <key>=<envvar>`.
    ConfigEnv(String),
    GitDir(String),
    WorkTree(String),
    /// `--exec-path[=<path>]`.
    ExecPath(Option<String>),
    /// Any other known global option.
    Flag(String),
    /// An option git does not know; git refuses the command.
    Unknown(String),
}

/// A git invocation: the global options, the subcommand and its normalised arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GitCall {
    pub globals: Vec<GitGlobal>,
    pub subcommand: Option<String>,
    pub args: Vec<GitArg>,
    /// The subcommand has an option table, so abbreviations were expanded.
    pub has_table: bool,
}

impl GitCall {
    /// The named option, if present and not negated.
    pub fn opt(&self, name: &str) -> Option<&GitArg> {
        self.args
            .iter()
            .find(|a| matches!(a, GitArg::Opt { name: n, negated: false, .. } if n == name))
    }

    pub fn has(&self, name: &str) -> bool {
        self.opt(name).is_some()
    }

    /// The value of the named option, when it has one.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.args.iter().find_map(|a| match a {
            GitArg::Opt {
                name: n,
                negated: false,
                value: Some(v),
                ..
            } if n == name => Some(v.as_str()),
            _ => None,
        })
    }

    /// The positional arguments, in order (those after `--` included).
    pub fn positionals(&self) -> Vec<&str> {
        self.args
            .iter()
            .filter_map(|a| match a {
                GitArg::Positional(p) => Some(p.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The positional arguments before `--`.
    pub fn positionals_before_dashdash(&self) -> Vec<&str> {
        let mut out = Vec::new();
        for a in &self.args {
            match a {
                GitArg::EndOfOptions => break,
                GitArg::Positional(p) => out.push(p.as_str()),
                _ => {}
            }
        }
        out
    }

    pub fn has_dashdash(&self) -> bool {
        self.args.contains(&GitArg::EndOfOptions)
    }

    /// An ambiguous abbreviation that could be `name`.
    pub fn ambiguous_with(&self, name: &str) -> bool {
        self.args
            .iter()
            .any(|a| matches!(a, GitArg::Ambiguous { candidates, .. } if candidates.iter().any(|c| c == name)))
    }

    /// The directory the command runs in: the last `-C`, joined onto the earlier ones the way git does.
    pub fn dirs(&self) -> Vec<&str> {
        self.globals
            .iter()
            .filter_map(|g| match g {
                GitGlobal::Dir(d) => Some(d.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// Parses `argv` (the first word is `git` itself).
pub fn parse(argv: &[String]) -> GitCall {
    let mut call = GitCall::default();
    let mut i = 1;
    while i < argv.len() {
        let a = argv[i].as_str();
        let (global, step) = match a {
            "-C" | "-c" | "--config-env" | "--git-dir" | "--work-tree" | "--namespace" | "--attr-source"
            | "--super-prefix" => match argv.get(i + 1) {
                None => (GitGlobal::Unknown(a.to_string()), 1),
                Some(v) => {
                    let v = v.clone();
                    let g = match a {
                        "-C" => GitGlobal::Dir(v),
                        "-c" => config_global(v),
                        "--config-env" => GitGlobal::ConfigEnv(v),
                        "--git-dir" => GitGlobal::GitDir(v),
                        "--work-tree" => GitGlobal::WorkTree(v),
                        _ => GitGlobal::Flag(format!("{a}={v}")),
                    };
                    (g, 2)
                }
            },
            "--exec-path" => (GitGlobal::ExecPath(None), 1),
            "-p"
            | "--paginate"
            | "-P"
            | "--no-pager"
            | "--bare"
            | "--no-replace-objects"
            | "--no-lazy-fetch"
            | "--no-optional-locks"
            | "--no-advice"
            | "--literal-pathspecs"
            | "--glob-pathspecs"
            | "--noglob-pathspecs"
            | "--icase-pathspecs"
            | "--html-path"
            | "--man-path"
            | "--info-path"
            | "--version"
            | "-v"
            | "--help"
            | "-h" => (GitGlobal::Flag(a.to_string()), 1),
            _ if a.starts_with("--config-env=") => (GitGlobal::ConfigEnv(a["--config-env=".len()..].to_string()), 1),
            _ if a.starts_with("--git-dir=") => (GitGlobal::GitDir(a["--git-dir=".len()..].to_string()), 1),
            _ if a.starts_with("--work-tree=") => (GitGlobal::WorkTree(a["--work-tree=".len()..].to_string()), 1),
            _ if a.starts_with("--exec-path=") => (GitGlobal::ExecPath(Some(a["--exec-path=".len()..].to_string())), 1),
            _ if a.starts_with("--namespace=")
                || a.starts_with("--list-cmds=")
                || a.starts_with("--attr-source=")
                || a.starts_with("--super-prefix=") =>
            {
                (GitGlobal::Flag(a.to_string()), 1)
            }
            // Attached forms git itself does not take; read conservatively.
            _ if a.starts_with("-c") && a.len() > 2 && !a.starts_with("--") => (config_global(a[2..].to_string()), 1),
            _ if a.starts_with("-C") && a.len() > 2 => (GitGlobal::Dir(a[2..].to_string()), 1),
            _ if a.starts_with('-') => (GitGlobal::Unknown(a.to_string()), 1),
            _ => {
                call.subcommand = Some(a.to_string());
                i += 1;
                break;
            }
        };
        call.globals.push(global);
        i += step;
    }
    let table = call.subcommand.as_deref().and_then(table_for);
    call.has_table = table.is_some();
    call.args = parse_args(&argv[i.min(argv.len())..], table);
    call
}

fn config_global(v: String) -> GitGlobal {
    match v.split_once('=') {
        Some((k, val)) => GitGlobal::Config {
            key: k.to_string(),
            value: Some(val.to_string()),
        },
        None => GitGlobal::Config { key: v, value: None },
    }
}

/// Parses the arguments of a subcommand that has no table of its own, as git's generic form would read them.
pub fn parse_generic(tokens: &[String]) -> Vec<GitArg> {
    parse_args(tokens, None)
}

fn parse_args(tokens: &[String], table: Option<&Table>) -> Vec<GitArg> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut end = false;
    while i < tokens.len() {
        let t = tokens[i].as_str();
        i += 1;
        if end {
            out.push(GitArg::Positional(t.to_string()));
            continue;
        }
        if t == "--" {
            out.push(GitArg::EndOfOptions);
            end = true;
            continue;
        }
        if let Some(body) = t.strip_prefix("--") {
            let (name, attached) = match body.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (body, None),
            };
            let Some(table) = table else {
                out.push(GitArg::Unknown {
                    written: t.to_string(),
                    value: attached,
                });
                continue;
            };
            match resolve_long(table, name) {
                Resolved::One(full, negated, val) => {
                    let value = if attached.is_some() {
                        attached
                    } else if val == Req && !negated && i < tokens.len() {
                        i += 1;
                        Some(tokens[i - 1].clone())
                    } else {
                        None
                    };
                    out.push(GitArg::Opt {
                        name: full.to_string(),
                        negated,
                        value,
                        letter: None,
                    });
                }
                Resolved::Many(candidates) => out.push(GitArg::Ambiguous {
                    written: t.to_string(),
                    candidates: candidates.into_iter().map(str::to_string).collect(),
                }),
                Resolved::None => out.push(GitArg::Unknown {
                    written: t.to_string(),
                    value: attached,
                }),
            }
            continue;
        }
        if t.len() > 1 && t.starts_with('-') {
            let chars: Vec<char> = t[1..].chars().collect();
            let Some(table) = table else {
                out.push(GitArg::Unknown {
                    written: t.to_string(),
                    value: None,
                });
                continue;
            };
            let mut k = 0;
            while k < chars.len() {
                let ch = chars[k];
                k += 1;
                match table.short.iter().find(|(c, _, _, _)| *c == ch) {
                    Some(&(_, name, val, negated)) => {
                        let rest: String = chars[k..].iter().collect();
                        let value = match val {
                            No => None,
                            Opt => (!rest.is_empty()).then_some(rest),
                            Req => {
                                if !rest.is_empty() {
                                    Some(rest)
                                } else if i < tokens.len() {
                                    i += 1;
                                    Some(tokens[i - 1].clone())
                                } else {
                                    None
                                }
                            }
                        };
                        let consumed_rest = value.is_some() && val != No;
                        out.push(GitArg::Opt {
                            name: name.to_string(),
                            negated,
                            value,
                            letter: Some(ch),
                        });
                        if consumed_rest {
                            break;
                        }
                    }
                    None => out.push(GitArg::Unknown {
                        written: format!("-{ch}"),
                        value: None,
                    }),
                }
            }
            continue;
        }
        out.push(GitArg::Positional(t.to_string()));
    }
    out
}

enum Resolved {
    One(&'static str, bool, Val),
    Many(Vec<&'static str>),
    None,
}

/// git's parse-options lookup of a long option (`arg` is the text after `--`, before any `=`).
fn resolve_long(table: &Table, arg: &str) -> Resolved {
    for &(name, val, neg) in table.long {
        if arg == name {
            return Resolved::One(name, false, val);
        }
        if neg {
            if arg.strip_prefix("no-") == Some(name) {
                return Resolved::One(name, true, val);
            }
            if !arg.starts_with("no-") && name.strip_prefix("no-") == Some(arg) {
                return Resolved::One(name, true, val);
            }
        }
    }
    let mut found: Vec<(&'static str, bool, Val)> = Vec::new();
    for &(name, val, neg) in table.long {
        let hit = if name.starts_with(arg) {
            Some(false)
        } else if !neg {
            None
        } else if "no-".starts_with(arg) {
            Some(true)
        } else if !arg.starts_with("no-") {
            name.strip_prefix("no-").filter(|p| p.starts_with(arg)).map(|_| true)
        } else {
            arg.strip_prefix("no-").filter(|r| name.starts_with(r)).map(|_| true)
        };
        if let Some(negated) = hit
            && !found.iter().any(|(n, _, _)| *n == name)
        {
            found.push((name, negated, val));
        }
    }
    match found.len() {
        0 => Resolved::None,
        1 => Resolved::One(found[0].0, found[0].1, found[0].2),
        _ => Resolved::Many(found.into_iter().map(|(n, _, _)| n).collect()),
    }
}

fn table_for(sub: &str) -> Option<&'static Table> {
    Some(match sub {
        "commit" => &COMMIT,
        "merge" => &MERGE,
        "pull" => &PULL,
        "am" => &AM,
        "rebase" => &REBASE,
        "push" => &PUSH,
        "config" => &CONFIG,
        "reset" => &RESET,
        "branch" => &BRANCH,
        "checkout" => &CHECKOUT,
        "switch" => &SWITCH,
        "clean" => &CLEAN,
        "tag" => &TAG,
        _ => return None,
    })
}

static COMMIT: Table = Table {
    long: &[
        ("quiet", No, true),
        ("verbose", No, true),
        ("file", Req, true),
        ("author", Req, true),
        ("date", Req, true),
        ("message", Req, true),
        ("reedit-message", Req, true),
        ("reuse-message", Req, true),
        ("fixup", Req, true),
        ("squash", Req, true),
        ("reset-author", No, true),
        ("trailer", Req, true),
        ("signoff", No, true),
        ("template", Req, true),
        ("edit", No, true),
        ("cleanup", Req, true),
        ("status", No, true),
        ("gpg-sign", Opt, true),
        ("all", No, true),
        ("include", No, true),
        ("interactive", No, true),
        ("patch", No, true),
        ("only", No, true),
        ("no-verify", No, true),
        ("dry-run", No, true),
        ("short", No, true),
        ("branch", No, true),
        ("ahead-behind", No, true),
        ("porcelain", No, true),
        ("long", No, true),
        ("null", No, true),
        ("amend", No, true),
        ("no-post-rewrite", No, true),
        ("untracked-files", Opt, true),
        ("pathspec-from-file", Req, true),
        ("pathspec-file-nul", No, true),
        ("allow-empty", No, true),
        ("allow-empty-message", No, true),
    ],
    short: &[
        ('q', "quiet", No, false),
        ('v', "verbose", No, false),
        ('F', "file", Req, false),
        ('m', "message", Req, false),
        ('c', "reedit-message", Req, false),
        ('C', "reuse-message", Req, false),
        ('s', "signoff", No, false),
        ('t', "template", Req, false),
        ('e', "edit", No, false),
        ('S', "gpg-sign", Opt, false),
        ('a', "all", No, false),
        ('i', "include", No, false),
        ('p', "patch", No, false),
        ('o', "only", No, false),
        ('n', "no-verify", No, false),
        ('z', "null", No, false),
        ('u', "untracked-files", Opt, false),
    ],
};

static MERGE: Table = Table {
    long: &[
        ("stat", No, true),
        ("summary", No, true),
        ("compact-summary", No, true),
        ("log", Opt, true),
        ("squash", No, true),
        ("commit", No, true),
        ("edit", No, true),
        ("cleanup", Req, true),
        ("ff", No, true),
        ("ff-only", No, true),
        ("rerere-autoupdate", No, true),
        ("verify-signatures", No, true),
        ("strategy", Req, true),
        ("strategy-option", Req, true),
        ("message", Req, true),
        ("file", Req, true),
        ("into-name", Req, true),
        ("verbose", No, true),
        ("quiet", No, true),
        ("abort", No, false),
        ("quit", No, false),
        ("continue", No, false),
        ("allow-unrelated-histories", No, true),
        ("progress", No, true),
        ("gpg-sign", Opt, true),
        ("autostash", No, true),
        ("overwrite-ignore", No, true),
        ("signoff", No, true),
        ("verify", No, true),
    ],
    short: &[
        ('n', "stat", No, true),
        ('e', "edit", No, false),
        ('s', "strategy", Req, false),
        ('X', "strategy-option", Req, false),
        ('m', "message", Req, false),
        ('F', "file", Req, false),
        ('v', "verbose", No, false),
        ('q', "quiet", No, false),
        ('S', "gpg-sign", Opt, false),
    ],
};

static PULL: Table = Table {
    long: &[
        ("verbose", No, true),
        ("quiet", No, true),
        ("progress", No, true),
        ("recurse-submodules", Opt, true),
        ("rebase", Opt, true),
        ("stat", No, true),
        ("summary", No, true),
        ("compact-summary", No, true),
        ("log", Opt, true),
        ("signoff", Opt, true),
        ("squash", No, true),
        ("commit", No, true),
        ("edit", No, true),
        ("cleanup", Req, true),
        ("ff", No, true),
        ("ff-only", No, true),
        ("verify", No, true),
        ("verify-signatures", No, true),
        ("autostash", No, true),
        ("strategy", Req, true),
        ("strategy-option", Req, true),
        ("gpg-sign", Opt, true),
        ("allow-unrelated-histories", No, true),
        ("all", No, true),
        ("append", No, true),
        ("upload-pack", Req, true),
        ("force", No, true),
        ("tags", No, true),
        ("prune", No, true),
        ("jobs", Opt, true),
        ("dry-run", No, true),
        ("keep", No, true),
        ("depth", Req, true),
        ("shallow-since", Req, true),
        ("shallow-exclude", Req, true),
        ("deepen", Req, true),
        ("unshallow", No, true),
        ("update-shallow", No, true),
        ("refmap", Req, true),
        ("set-upstream", No, true),
        ("ipv4", No, true),
        ("ipv6", No, true),
        ("show-forced-updates", No, true),
    ],
    short: &[
        ('v', "verbose", No, false),
        ('q', "quiet", No, false),
        ('r', "rebase", Opt, false),
        ('n', "stat", No, true),
        ('e', "edit", No, false),
        ('s', "strategy", Req, false),
        ('X', "strategy-option", Req, false),
        ('S', "gpg-sign", Opt, false),
        ('a', "append", No, false),
        ('f', "force", No, false),
        ('t', "tags", No, false),
        ('p', "prune", No, false),
        ('j', "jobs", Opt, false),
        ('k', "keep", No, false),
        ('4', "ipv4", No, false),
        ('6', "ipv6", No, false),
    ],
};

static AM: Table = Table {
    long: &[
        ("interactive", No, true),
        ("3way", No, true),
        ("quiet", No, true),
        ("signoff", No, true),
        ("utf8", No, true),
        ("keep", No, true),
        ("keep-non-patch", No, true),
        ("message-id", No, true),
        ("keep-cr", No, true),
        ("scissors", No, true),
        ("quoted-cr", Req, true),
        ("empty", Req, true),
        ("whitespace", Req, true),
        ("ignore-space-change", No, true),
        ("ignore-whitespace", No, true),
        ("directory", Req, true),
        ("exclude", Req, true),
        ("include", Req, true),
        ("reject", No, true),
        ("patch-format", Req, true),
        ("resolvemsg", Req, true),
        ("continue", No, false),
        ("resolved", No, false),
        ("skip", No, false),
        ("abort", No, false),
        ("quit", No, false),
        ("show-current-patch", Opt, false),
        ("allow-empty", No, true),
        ("committer-date-is-author-date", No, true),
        ("ignore-date", No, true),
        ("rerere-autoupdate", No, true),
        ("gpg-sign", Opt, true),
        ("no-verify", No, true),
    ],
    short: &[
        ('i', "interactive", No, false),
        ('3', "3way", No, false),
        ('q', "quiet", No, false),
        ('s', "signoff", No, false),
        ('u', "utf8", No, false),
        ('k', "keep", No, false),
        ('m', "message-id", No, false),
        ('c', "scissors", No, false),
        ('C', "C", Req, false),
        ('p', "p", Req, false),
        ('r', "continue", No, false),
        ('S', "gpg-sign", Opt, false),
        ('n', "no-verify", No, false),
    ],
};

static REBASE: Table = Table {
    long: &[
        ("onto", Req, true),
        ("keep-base", No, true),
        ("no-verify", No, false),
        ("verify", No, false),
        ("quiet", No, true),
        ("verbose", No, true),
        ("stat", No, true),
        ("signoff", No, true),
        ("committer-date-is-author-date", No, true),
        ("reset-author-date", No, true),
        ("ignore-whitespace", No, true),
        ("whitespace", Req, true),
        ("ignore-date", No, true),
        ("continue", No, false),
        ("skip", No, false),
        ("abort", No, false),
        ("quit", No, false),
        ("edit-todo", No, false),
        ("show-current-patch", No, false),
        ("apply", No, false),
        ("merge", Opt, false),
        ("interactive", No, false),
        ("rerere-autoupdate", No, true),
        ("empty", Req, true),
        ("autosquash", No, true),
        ("gpg-sign", Opt, true),
        ("autostash", No, true),
        ("exec", Req, true),
        ("rebase-merges", Opt, true),
        ("fork-point", No, true),
        ("strategy", Req, true),
        ("strategy-option", Req, true),
        ("root", No, true),
        ("reschedule-failed-exec", No, true),
        ("reapply-cherry-picks", No, true),
        ("update-refs", No, true),
        ("force-rebase", No, true),
        ("ff", No, true),
    ],
    short: &[
        ('q', "quiet", No, false),
        ('v', "verbose", No, false),
        ('n', "stat", No, true),
        ('m', "merge", No, false),
        ('i', "interactive", No, false),
        ('S', "gpg-sign", Opt, false),
        ('x', "exec", Req, false),
        ('r', "rebase-merges", No, false),
        ('s', "strategy", Req, false),
        ('X', "strategy-option", Req, false),
        ('f', "force-rebase", No, false),
        ('C', "C", Req, false),
    ],
};

static PUSH: Table = Table {
    long: &[
        ("verbose", No, true),
        ("quiet", No, true),
        ("repo", Req, true),
        ("all", No, true),
        ("branches", No, true),
        ("mirror", No, true),
        ("delete", No, true),
        ("tags", No, true),
        ("dry-run", No, true),
        ("porcelain", No, true),
        ("force", No, true),
        ("force-with-lease", Opt, true),
        ("force-if-includes", No, true),
        ("recurse-submodules", Req, true),
        ("thin", No, true),
        ("receive-pack", Req, true),
        ("exec", Req, true),
        ("set-upstream", No, true),
        ("progress", No, true),
        ("prune", No, true),
        ("no-verify", No, false),
        ("verify", No, false),
        ("follow-tags", No, true),
        ("signed", Opt, true),
        ("atomic", No, true),
        ("push-option", Req, true),
        ("ipv4", No, true),
        ("ipv6", No, true),
    ],
    short: &[
        ('v', "verbose", No, false),
        ('q', "quiet", No, false),
        ('d', "delete", No, false),
        ('n', "dry-run", No, false),
        ('f', "force", No, false),
        ('u', "set-upstream", No, false),
        ('o', "push-option", Req, false),
        ('4', "ipv4", No, false),
        ('6', "ipv6", No, false),
    ],
};

static CONFIG: Table = Table {
    long: &[
        ("global", No, false),
        ("system", No, false),
        ("local", No, false),
        ("worktree", No, false),
        ("file", Req, false),
        ("blob", Req, false),
        ("get", No, false),
        ("get-all", No, false),
        ("get-regexp", No, false),
        ("get-urlmatch", No, false),
        ("replace-all", No, false),
        ("add", No, false),
        ("unset", No, false),
        ("unset-all", No, false),
        ("rename-section", No, false),
        ("remove-section", No, false),
        ("list", No, false),
        ("fixed-value", No, false),
        ("edit", No, false),
        ("get-color", No, false),
        ("get-colorbool", No, false),
        ("type", Req, true),
        ("bool", No, false),
        ("int", No, false),
        ("bool-or-int", No, false),
        ("bool-or-str", No, false),
        ("path", No, false),
        ("expiry-date", No, false),
        ("null", No, false),
        ("name-only", No, false),
        ("includes", No, true),
        ("show-origin", No, false),
        ("show-scope", No, false),
        ("default", Req, false),
        ("comment", Req, false),
        ("value", Req, false),
        ("all", No, false),
        ("regexp", No, false),
        ("url", Req, false),
    ],
    short: &[
        ('f', "file", Req, false),
        ('l', "list", No, false),
        ('e', "edit", No, false),
        ('t', "type", Req, false),
        ('z', "null", No, false),
    ],
};

static RESET: Table = Table {
    long: &[
        ("quiet", No, true),
        ("mixed", No, false),
        ("soft", No, false),
        ("hard", No, false),
        ("merge", No, false),
        ("keep", No, false),
        ("recurse-submodules", Opt, true),
        ("patch", No, false),
        ("intent-to-add", No, false),
        ("pathspec-from-file", Req, false),
        ("pathspec-file-nul", No, false),
        ("refresh", No, true),
    ],
    short: &[
        ('q', "quiet", No, false),
        ('p', "patch", No, false),
        ('N', "intent-to-add", No, false),
    ],
};

static BRANCH: Table = Table {
    long: &[
        ("verbose", No, true),
        ("quiet", No, true),
        ("track", Opt, true),
        ("set-upstream-to", Req, false),
        ("unset-upstream", No, false),
        ("color", Opt, true),
        ("remotes", No, false),
        ("contains", Req, false),
        ("no-contains", Req, false),
        ("abbrev", Opt, true),
        ("all", No, false),
        ("delete", No, false),
        ("move", No, false),
        ("copy", No, false),
        ("list", No, false),
        ("show-current", No, false),
        ("create-reflog", No, true),
        ("edit-description", No, false),
        ("force", No, false),
        ("merged", Req, false),
        ("no-merged", Req, false),
        ("column", Opt, true),
        ("sort", Req, false),
        ("points-at", Req, false),
        ("ignore-case", No, false),
        ("recurse-submodules", No, true),
        ("format", Req, false),
        ("omit-empty", No, true),
    ],
    short: &[
        ('v', "verbose", No, false),
        ('q', "quiet", No, false),
        ('t', "track", No, false),
        ('u', "set-upstream-to", Req, false),
        ('r', "remotes", No, false),
        ('a', "all", No, false),
        ('d', "delete", No, false),
        ('D', "D", No, false),
        ('m', "move", No, false),
        ('M', "M", No, false),
        ('c', "copy", No, false),
        ('C', "C", No, false),
        ('l', "list", No, false),
        ('f', "force", No, false),
        ('i', "ignore-case", No, false),
    ],
};

static CHECKOUT: Table = Table {
    long: &[
        ("quiet", No, true),
        ("recurse-submodules", Opt, true),
        ("progress", No, true),
        ("track", Opt, true),
        ("guess", No, true),
        ("detach", No, false),
        ("orphan", Req, false),
        ("ignore-other-worktrees", No, false),
        ("force", No, false),
        ("merge", No, false),
        ("overwrite-ignore", No, true),
        ("conflict", Req, false),
        ("patch", No, false),
        ("ignore-skip-worktree-bits", No, false),
        ("pathspec-from-file", Req, false),
        ("pathspec-file-nul", No, false),
        ("ours", No, false),
        ("theirs", No, false),
        ("overlay", No, true),
    ],
    short: &[
        ('q', "quiet", No, false),
        ('b', "b", Req, false),
        ('B', "B", Req, false),
        ('t', "track", No, false),
        ('l', "l", No, false),
        ('d', "detach", No, false),
        ('f', "force", No, false),
        ('m', "merge", No, false),
        ('p', "patch", No, false),
        ('2', "ours", No, false),
        ('3', "theirs", No, false),
    ],
};

static SWITCH: Table = Table {
    long: &[
        ("create", Req, false),
        ("force-create", Req, false),
        ("guess", No, true),
        ("discard-changes", No, false),
        ("quiet", No, true),
        ("recurse-submodules", Opt, true),
        ("progress", No, true),
        ("merge", No, false),
        ("conflict", Req, false),
        ("detach", No, false),
        ("track", Opt, true),
        ("orphan", Req, false),
        ("ignore-other-worktrees", No, false),
        ("force", No, false),
    ],
    short: &[
        ('c', "create", Req, false),
        ('C', "force-create", Req, false),
        ('q', "quiet", No, false),
        ('m', "merge", No, false),
        ('d', "detach", No, false),
        ('t', "track", No, false),
        ('f', "force", No, false),
    ],
};

static CLEAN: Table = Table {
    long: &[
        ("dry-run", No, false),
        ("quiet", No, false),
        ("force", No, false),
        ("interactive", No, false),
        ("exclude", Req, false),
    ],
    short: &[
        ('n', "dry-run", No, false),
        ('q', "quiet", No, false),
        ('f', "force", No, false),
        ('i', "interactive", No, false),
        ('d', "d", No, false),
        ('x', "x", No, false),
        ('X', "X", No, false),
        ('e', "exclude", Req, false),
    ],
};

static TAG: Table = Table {
    long: &[
        ("list", No, false),
        ("contains", Req, false),
        ("no-contains", Req, false),
        ("merged", Req, false),
        ("no-merged", Req, false),
        ("points-at", Req, false),
        ("sort", Req, false),
        ("format", Req, false),
        ("column", Opt, true),
        ("ignore-case", No, false),
        ("color", Opt, true),
        ("verify", No, false),
        ("annotate", No, false),
        ("sign", No, true),
        ("local-user", Req, false),
        ("force", No, false),
        ("delete", No, false),
        ("message", Req, false),
        ("file", Req, false),
        ("trailer", Req, false),
        ("edit", No, true),
        ("cleanup", Req, false),
        ("create-reflog", No, true),
        ("omit-empty", No, true),
    ],
    short: &[
        ('l', "list", No, false),
        ('n', "n", Opt, false),
        ('i', "ignore-case", No, false),
        ('v', "verify", No, false),
        ('a', "annotate", No, false),
        ('s', "sign", No, false),
        ('u', "local-user", Req, false),
        ('f', "force", No, false),
        ('d', "delete", No, false),
        ('m', "message", Req, false),
        ('F', "file", Req, false),
        ('e', "edit", No, false),
    ],
};

/// The option skips the hooks: `--no-verify` (any accepted spelling) or `--verify` negated.
pub fn is_no_verify(arg: &GitArg) -> bool {
    match arg {
        GitArg::Opt { name, negated, .. } => (name == "no-verify" && !negated) || (name == "verify" && *negated),
        GitArg::Unknown { written, .. } => {
            let body = written.trim_start_matches("--");
            written.starts_with("--") && (body == "no-verify" || (body.len() >= 6 && "no-verify".starts_with(body)))
        }
        _ => false,
    }
}

/// The values git treats as data: commit messages and message files (`-m`, `--message`, `-F`, `--file`).
pub fn message_values(call: &GitCall) -> Vec<&str> {
    call.args
        .iter()
        .filter_map(|a| match a {
            GitArg::Opt {
                name, value: Some(v), ..
            } if matches!(name.as_str(), "message" | "file" | "trailer" | "template") => Some(v.as_str()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(cmd: &str) -> GitCall {
        let argv: Vec<String> = cmd.split_whitespace().map(str::to_string).collect();
        parse(&argv)
    }

    fn opt(name: &str, negated: bool, value: Option<&str>, letter: Option<char>) -> GitArg {
        GitArg::Opt {
            name: name.to_string(),
            negated,
            value: value.map(str::to_string),
            letter,
        }
    }

    #[test]
    fn git_option_abbrev_and_bundles() {
        // Unique prefixes expand to the full option.
        assert_eq!(
            p("git commit --no-verif").args,
            vec![opt("no-verify", false, None, None)]
        );
        assert_eq!(p("git commit --amen").args, vec![opt("amend", false, None, None)]);
        assert_eq!(p("git branch --forc").args, vec![opt("force", false, None, None)]);
        // push has three options that start with `--forc`, so git refuses that abbreviation.
        assert!(p("git push --forc").ambiguous_with("force"));
        assert_eq!(p("git reset --har").args, vec![opt("hard", false, None, None)]);
        // `--verify` is the negation of commit's `no-verify`; merge spells it the other way round.
        assert_eq!(p("git commit --verify").args, vec![opt("no-verify", true, None, None)]);
        assert_eq!(p("git merge --no-verify").args, vec![opt("verify", true, None, None)]);
        assert!(is_no_verify(&p("git merge --no-verify").args[0]));
        assert!(!is_no_verify(&p("git commit --verify").args[0]));
        // An ambiguous prefix is kept as such: `--no-ve` is `--no-verify` or `--no-verbose`.
        match &p("git commit --no-ve").args[0] {
            GitArg::Ambiguous { candidates, .. } => {
                assert!(candidates.contains(&"no-verify".to_string()));
                assert!(candidates.contains(&"verbose".to_string()));
            }
            other => panic!("not ambiguous: {other:?}"),
        }
        // Bundled short flags split; a value-taking letter takes the rest of the bundle or the next word.
        assert_eq!(
            p("git commit -an").args,
            vec![
                opt("all", false, None, Some('a')),
                opt("no-verify", false, None, Some('n'))
            ]
        );
        assert_eq!(
            p("git commit -am -n").args,
            vec![
                opt("all", false, None, Some('a')),
                opt("message", false, Some("-n"), Some('m'))
            ]
        );
        assert_eq!(
            p("git commit -amfix").args,
            vec![
                opt("all", false, None, Some('a')),
                opt("message", false, Some("fix"), Some('m'))
            ]
        );
        // `--opt=value` splits; a message value is data.
        assert_eq!(
            p("git commit --message=--no-verify").args,
            vec![opt("message", false, Some("--no-verify"), None)]
        );
        assert_eq!(
            p("git commit -m --no-verify").args,
            vec![opt("message", false, Some("--no-verify"), Some('m'))]
        );
        // After `--`, everything is a path.
        assert_eq!(
            p("git commit -- --no-verify").args,
            vec![GitArg::EndOfOptions, GitArg::Positional("--no-verify".into())]
        );
        // merge's `-n` is `--no-stat`, kept with its letter.
        assert_eq!(p("git merge -n x").args[0], opt("stat", true, None, Some('n')));
        // A subcommand without a table: only a long `--no-verify` prefix is recognised.
        let generic = p("git cherry-pick --no-verif x");
        assert!(!generic.has_table);
        assert!(is_no_verify(&generic.args[0]));
    }

    #[test]
    fn git_globals_are_parsed() {
        let c = p("git -C /r -c core.hooksPath=/dev/null --git-dir=/g --no-pager commit -n");
        assert_eq!(
            c.globals,
            vec![
                GitGlobal::Dir("/r".into()),
                GitGlobal::Config {
                    key: "core.hooksPath".into(),
                    value: Some("/dev/null".into())
                },
                GitGlobal::GitDir("/g".into()),
                GitGlobal::Flag("--no-pager".into()),
            ]
        );
        assert_eq!(c.subcommand.as_deref(), Some("commit"));
        assert!(c.has("no-verify"));
        let c = p("git --config-env core.hooksPath=X status");
        assert_eq!(c.globals, vec![GitGlobal::ConfigEnv("core.hooksPath=X".into())]);
        assert_eq!(c.subcommand.as_deref(), Some("status"));
    }

    #[test]
    fn git_checkout_values() {
        let c = p("git checkout -b feature main");
        assert_eq!(c.value("b"), Some("feature"));
        assert_eq!(c.positionals(), vec!["main"]);
        let c = p("git switch -c x");
        assert_eq!(c.value("create"), Some("x"));
        assert!(c.positionals().is_empty());
    }
}
