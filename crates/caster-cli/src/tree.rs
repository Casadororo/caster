//! The clap tree generated from the registry, the global flags of architecture §8.1, and the adapter-level
//! commands (`completions`, and the `hook` and `mcp` stubs that the `caster` binary dispatches).

use caster_op::{Format, GlobalOpts, OpEntry, Registry};
use clap::builder::EnumValueParser;
use clap::{Arg, ArgAction, ArgMatches, Command};
use std::path::PathBuf;

/// The fixed help width, so help text (and its goldens) does not depend on the terminal.
pub(crate) const TERM_WIDTH: usize = 100;

pub(crate) const ROOT_ABOUT: &str = "Run a software project with a team of AI agents: \
     slices, lanes, gates, reviews and merges";

/// The adapter-level commands. A registry op of the same name takes precedence over the stub.
pub(crate) const COMPLETIONS: &str = "completions";
pub(crate) const HOOK: &str = "hook";
pub(crate) const MCP: &str = "mcp";

/// Clap IDs of the global flags. They are prefixed so they never collide with an op input's own IDs.
pub(crate) const ID_JSON: &str = "global.json";
pub(crate) const ID_FORMAT: &str = "global.format";
pub(crate) const ID_PROJECT: &str = "global.project";
pub(crate) const ID_CONFIG: &str = "global.config";
pub(crate) const ID_YES: &str = "global.yes";
pub(crate) const ID_QUIET: &str = "global.quiet";
pub(crate) const ID_NO_COLOR: &str = "global.no_color";
pub(crate) const ID_TIMINGS: &str = "global.timings";
pub(crate) const ID_CONTRACT: &str = "global.contract";
/// `--plan` (alias `--dry-run`): only on ops whose effect is not Read.
pub(crate) const ID_PLAN: &str = "global.plan";
const ID_SHELL: &str = "shell";

const GLOBAL_HEADING: &str = "Global options";

/// One node of the command tree: a CLI word, the op at that path (if any) and the longer paths under it.
struct Node {
    word: &'static str,
    op: Option<OpEntry>,
    children: Vec<Node>,
}

fn insert(nodes: &mut Vec<Node>, path: &[&'static str], e: OpEntry) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    let i = match nodes.iter().position(|n| n.word == *first) {
        Some(i) => i,
        None => {
            nodes.push(Node {
                word: first,
                op: None,
                children: Vec::new(),
            });
            nodes.len() - 1
        }
    };
    if rest.is_empty() {
        nodes[i].op = Some(e);
    } else {
        insert(&mut nodes[i].children, rest, e);
    }
}

fn nodes(reg: &Registry) -> Vec<Node> {
    let mut roots = Vec::new();
    for e in reg.iter() {
        insert(&mut roots, e.cli, *e);
    }
    roots
}

/// The full command tree: every op's CLI path, the global flags, `completions`, and the `hook` and `mcp` stubs.
pub(crate) fn build(reg: &Registry) -> Command {
    let mut root = Command::new("caster")
        .bin_name("caster")
        .version(crate::VERSION)
        .about(ROOT_ABOUT)
        .term_width(TERM_WIDTH)
        .subcommand_required(true)
        .arg_required_else_help(true)
        .args(global_args());
    for n in &nodes(reg) {
        root = root.subcommand(node_command(n));
    }
    let taken = |word: &str| reg.iter().any(|e| e.cli.first() == Some(&word));
    if !taken(COMPLETIONS) {
        root = root.subcommand(completions_command());
    }
    if !taken(MCP) {
        root = root.subcommand(mcp_stub());
    }
    if !taken(HOOK) {
        root = root.subcommand(hook_stub());
    }
    root
}

fn node_command(n: &Node) -> Command {
    let mut c = match &n.op {
        Some(e) => op_command(n.word, e),
        None => Command::new(n.word)
            .about(group_about(n))
            .subcommand_required(true)
            .arg_required_else_help(true),
    };
    if !n.children.is_empty() && n.op.is_some() {
        // A path that is both an op and a prefix of longer paths: its own arguments or one subcommand.
        c = c.args_conflicts_with_subcommands(true).subcommand_negates_reqs(true);
    }
    for child in &n.children {
        c = c.subcommand(node_command(child));
    }
    c
}

/// The command of one op: its input's arguments, its one-line about, and `--plan` when its effect is not Read.
fn op_command(word: &'static str, e: &OpEntry) -> Command {
    // The input struct's doc comment may arrive as the long about; the op's own line is the one shown.
    let mut c = (e.augment)(Command::new(word)).about(e.about).long_about(None);
    if e.effect.plannable() {
        c = c.arg(
            Arg::new(ID_PLAN)
                .long("plan")
                .visible_alias("dry-run")
                .action(ArgAction::SetTrue)
                .help("Print the plan and change nothing")
                .help_heading(GLOBAL_HEADING),
        );
    }
    c
}

fn group_about(n: &Node) -> String {
    let words: Vec<&str> = n.children.iter().map(|c| c.word).collect();
    format!("Commands: {}", words.join(", "))
}

fn global_args() -> Vec<Arg> {
    let flag = |id: &'static str, long: &'static str, help: &'static str| {
        Arg::new(id)
            .long(long)
            .action(ArgAction::SetTrue)
            .global(true)
            .help(help)
            .help_heading(GLOBAL_HEADING)
    };
    vec![
        flag(ID_JSON, "json", "Print exactly one JSON envelope on stdout"),
        Arg::new(ID_FORMAT)
            .long("format")
            .value_name("FORMAT")
            .value_parser(EnumValueParser::<Format>::new())
            .hide_possible_values(true)
            .global(true)
            .help("Output format: text, json, jsonl (one envelope per item) or md")
            .help_heading(GLOBAL_HEADING),
        Arg::new(ID_PROJECT)
            .short('C')
            .long("project")
            .value_name("DIR")
            .value_parser(clap::value_parser!(PathBuf))
            .global(true)
            .help("Run as if started in DIR")
            .help_heading(GLOBAL_HEADING),
        Arg::new(ID_CONFIG)
            .long("config")
            .value_name("FILE")
            .value_parser(clap::value_parser!(PathBuf))
            .global(true)
            .help("Read the user config from FILE")
            .help_heading(GLOBAL_HEADING),
        flag(ID_YES, "yes", "Answer yes to every confirmation"),
        flag(ID_QUIET, "quiet", "Print the shortest useful text"),
        flag(ID_NO_COLOR, "no-color", "Never colour the text output"),
        flag(ID_TIMINGS, "timings", "Print timings to stderr"),
        Arg::new(ID_CONTRACT)
            .long("contract")
            .value_name("N")
            .value_parser(clap::value_parser!(u32).range(1..))
            .global(true)
            .help("Serve major N of the data contract")
            .help_heading(GLOBAL_HEADING),
    ]
}

fn completions_command() -> Command {
    Command::new(COMPLETIONS)
        .about("Print the shell completion script")
        .arg(
            Arg::new(ID_SHELL)
                .value_name("SHELL")
                .required(true)
                .value_parser(EnumValueParser::<clap_complete::Shell>::new()),
        )
}

/// `caster mcp serve`, dispatched by the binary before this adapter runs.
fn mcp_stub() -> Command {
    Command::new(MCP)
        .about("Serve the MCP tools over stdio")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("serve")
                .about("Serve the MCP tools over stdio (newline-delimited JSON-RPC)")
                .arg(
                    Arg::new("families")
                        .long("families")
                        .value_name("F,…")
                        .value_delimiter(',')
                        .action(ArgAction::Append)
                        .value_parser(["core", "review", "owner", "economy", "recovery", "admin"])
                        .help("The tool families; admin is opt-in"),
                )
                .arg(
                    Arg::new("schema")
                        .long("schema")
                        .value_name("PROFILE")
                        .value_parser(["compact", "full"])
                        .help("How much of each schema the tool listing carries"),
                ),
        )
}

/// `caster hook <event>`, dispatched by the binary; hidden.
fn hook_stub() -> Command {
    Command::new(HOOK)
        .about("Answer a Claude Code hook on stdin")
        .hide(true)
        .arg(Arg::new("event").value_name("EVENT").required(true))
}

/// The subcommand chain of parsed matches and the leaf's matches.
pub(crate) fn leaf(m: &ArgMatches) -> (Vec<String>, &ArgMatches) {
    let mut path = Vec::new();
    let mut cur = m;
    while let Some((name, sub)) = cur.subcommand() {
        path.push(name.to_string());
        cur = sub;
    }
    (path, cur)
}

/// The completion shell of `caster completions <shell>`.
pub(crate) fn shell(m: &ArgMatches) -> Option<clap_complete::Shell> {
    m.try_get_one::<clap_complete::Shell>(ID_SHELL).ok().flatten().copied()
}

fn flag(m: &ArgMatches, id: &str) -> bool {
    m.try_get_one::<bool>(id).ok().flatten().copied().unwrap_or(false)
}

/// The global flags as parsed on the leaf command (global flags propagate to it wherever they were typed).
///
/// `--json` is `--format json`; an explicit `--format jsonl` keeps its one-envelope-per-item form.
pub(crate) fn global_opts(m: &ArgMatches) -> GlobalOpts {
    let mut o = GlobalOpts::default();
    let format = m.try_get_one::<Format>(ID_FORMAT).ok().flatten().copied();
    o.format = match format {
        Some(Format::Jsonl) => Format::Jsonl,
        _ if flag(m, ID_JSON) => Format::Json,
        Some(f) => f,
        None => Format::Text,
    };
    o.json = matches!(o.format, Format::Json | Format::Jsonl);
    o.plan = flag(m, ID_PLAN);
    o.yes = flag(m, ID_YES);
    o.quiet = flag(m, ID_QUIET);
    o.no_color = flag(m, ID_NO_COLOR);
    o.timings = flag(m, ID_TIMINGS);
    o.contract = m.try_get_one::<u32>(ID_CONTRACT).ok().flatten().copied();
    o.project = m.try_get_one::<PathBuf>(ID_PROJECT).ok().flatten().cloned();
    o.config = m.try_get_one::<PathBuf>(ID_CONFIG).ok().flatten().cloned();
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The policy finds the op a command line runs past the global options of `caster_op::GLOBAL_FLAGS`: the tree
    /// must define exactly those, with and without a value as listed, or a value could pass for an op's word.
    #[test]
    fn tree_global_options_are_the_table_the_policy_reads() {
        let mut root = build(&Registry::new());
        root.build();
        let mut typed: Vec<(String, bool)> = Vec::new();
        for a in root.get_arguments() {
            let value = a.get_action().takes_values();
            let longs = a.get_long().into_iter().chain(a.get_all_aliases().unwrap_or_default());
            typed.extend(longs.map(|l| (format!("--{l}"), value)));
            let shorts = a
                .get_short()
                .into_iter()
                .chain(a.get_all_short_aliases().unwrap_or_default());
            typed.extend(shorts.map(|s| (format!("-{s}"), value)));
        }
        typed.sort();
        let mut table: Vec<(String, bool)> = caster_op::GLOBAL_FLAGS
            .iter()
            .map(|(f, v)| ((*f).to_string(), *v))
            .collect();
        table.sort();
        assert_eq!(typed, table);
        // Every one is global: a subcommand takes it before or after its own words.
        for a in root.get_arguments() {
            let id = a.get_id().as_str();
            assert!(
                a.is_global_set() || matches!(id, "help" | "version"),
                "{id} is not global"
            );
        }
    }
}
