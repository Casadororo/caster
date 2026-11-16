//! caster-cli: the CLI adapter generated from the registry (architecture §7.13, §6.1 to §6.3, §8.1): the clap
//! tree with the global flags, the envelope, exit codes, `--format jsonl|md`, `--timings` and completions.
//!
//! - [`command`] builds the tree from the registry: one subcommand per CLI path, each with its op input's
//!   arguments and, when the op's effect is not Read, `--plan` (alias `--dry-run`); the global flags of §8.1;
//!   the adapter-level `completions`; and the `mcp`, `cockpit` and hidden `hook` stubs that the `caster` binary
//!   dispatches before this adapter runs.
//! - [`run`] parses, builds the context, runs the op and prints the result. `--json` prints exactly one envelope
//!   on stdout on every path: success, op failure, usage error (exit 2), `--help` (`caster.help/1`) and
//!   `--version`. `--format jsonl` prints one envelope per item of a list result; `text` and `md` print the
//!   op's text on stdout and errors on stderr.
//! - Exit codes come from [`caster_contracts::ErrorCode::exit_code`]; a successful result whose data reports
//!   findings (`"ok": false` at the top level) exits 10 (architecture §6.2).
//! - The envelope's `warnings` are the coded entries of the data's top-level `warnings` list
//!   (`"W_OVERLAP: …"`), until ops hand the adapter their warnings directly.

mod console;
mod output;
mod tree;

pub use output::{COMPLETIONS_CONTRACT, CompletionsOutput, HELP_CONTRACT, HelpOutput, VERSION_CONTRACT};

use caster_contracts::meta::VersionOutput;
use caster_contracts::{CasterError, ENVELOPE, Envelope, ErrorCode, Meta};
use caster_op::{Ctx, GlobalOpts, OpEntry, Registry, Rendered};
use clap::error::ErrorKind;
use output::{Mode, Prescan};
use serde::Serialize;
use std::ffi::OsString;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

/// The version every envelope reports in `meta.version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The full command tree: every op's CLI path, the global flags, `completions`, and the `mcp`, `cockpit` and
/// hidden `hook` stubs that the `caster` binary dispatches itself.
pub fn command(reg: &Registry) -> clap::Command {
    tree::build(reg)
}

/// Parses `argv`, builds the context with `make_ctx`, runs the op and prints the result; returns the exit code
/// (architecture §6.2). `--json` prints exactly one envelope, usage errors included.
pub fn run(reg: &Registry, argv: Vec<OsString>, make_ctx: &dyn Fn(&GlobalOpts) -> Result<Ctx, CasterError>) -> u8 {
    let vt_on = console::enable_vt();
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    run_streams(reg, argv, make_ctx, &mut stdout.lock(), &mut stderr.lock(), vt_on)
}

/// [`run`] with explicit output streams: results and envelopes go to `out`, text errors and timings to `err`.
pub fn run_with(
    reg: &Registry,
    argv: Vec<OsString>,
    make_ctx: &dyn Fn(&GlobalOpts) -> Result<Ctx, CasterError>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    run_streams(reg, argv, make_ctx, out, err, true)
}

/// [`run_with`], told whether the console on stdout shows colour escapes (see [`console::enable_vt`]).
fn run_streams(
    reg: &Registry,
    argv: Vec<OsString>,
    make_ctx: &dyn Fn(&GlobalOpts) -> Result<Ctx, CasterError>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    vt_on: bool,
) -> u8 {
    let start = Instant::now();
    let pre = output::prescan(reg, &argv);
    let matches = match command(reg).try_get_matches_from(&argv) {
        Ok(m) => m,
        Err(e) => return clap_error(reg, &e, &pre, start, out, err),
    };
    let mut timings = Timings::new(start);
    let (path, leaf) = tree::leaf(&matches);
    let opts = tree::global_opts(leaf);
    let mode = Mode::of(opts.format);
    timings.mark("parse");

    let Some(entry) = reg.find_cli(&path) else {
        let code = adapter_command(reg, &path, leaf, mode, start, out, err);
        timings.print(opts.timings, err);
        return code;
    };

    let (result, project) = run_op(entry, leaf, &opts, make_ctx, vt_on, &mut timings);
    let code = output::exit_code(&result);
    let meta = Meta::new(VERSION, project, millis(start.elapsed()));
    match mode {
        Mode::Text => match &result {
            Ok(r) => output::write_text(out, &r.text),
            Err(e) => output::write_text(err, &output::error_text(e)),
        },
        _ => output::write_envelope(out, mode, envelope(entry, result, meta)),
    }
    let _ = out.flush();
    timings.mark("output");
    timings.print(opts.timings, err);
    code
}

/// The envelope of an op's result.
pub fn envelope(op: &OpEntry, r: Result<Rendered, CasterError>, meta: Meta) -> Envelope {
    output::envelope_of(op, r, meta)
}

/// The completion script of a shell.
pub fn completions(reg: &Registry, shell: clap_complete::Shell) -> String {
    let mut cmd = command(reg);
    let mut buf = Vec::new();
    clap_complete::generate(shell, &mut cmd, "caster", &mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// Checks the contract, builds the context and runs the op, catching a panic as `INTERNAL`. Returns the result
/// and the project ID for `meta.project`.
fn run_op(
    entry: &OpEntry,
    leaf: &clap::ArgMatches,
    opts: &GlobalOpts,
    make_ctx: &dyn Fn(&GlobalOpts) -> Result<Ctx, CasterError>,
    vt_on: bool,
    timings: &mut Timings,
) -> (Result<Rendered, CasterError>, Option<String>) {
    if let Some(n) = opts.contract
        && let Err(e) = check_contract(entry, n)
    {
        return (Err(e), None);
    }
    let mut ctx = match make_ctx(opts) {
        Ok(c) => c,
        Err(e) => return (Err(e), None),
    };
    // The command line is the authority on the global flags; a console that cannot show colour adds `--no-color`.
    ctx.opts = opts.clone();
    if console::colour_refused(vt_on, &ctx.env) {
        ctx.opts.no_color = true;
    }
    timings.mark("context");
    let project = ctx.project.as_ref().map(|p| p.id.clone()).filter(|id| !id.is_empty());
    let r = catch_unwind(AssertUnwindSafe(|| (entry.run_matches)(&ctx, leaf))).unwrap_or_else(|_| {
        Err(CasterError::new(
            ErrorCode::Internal,
            format!(
                "`caster {}` stopped on an internal error; the details are on stderr",
                entry.command_line()
            ),
        ))
    });
    timings.mark("run");
    (r, project)
}

/// `--contract <n>`: this version serves one major per data contract (architecture §6.3).
fn check_contract(entry: &OpEntry, n: u32) -> Result<(), CasterError> {
    let major = entry
        .data_contract
        .rsplit_once('/')
        .and_then(|(_, m)| m.parse::<u32>().ok());
    if major == Some(n) {
        return Ok(());
    }
    Err(CasterError::new(
        ErrorCode::ContractUnsupported,
        format!(
            "`caster {}` serves {} only; contract {n} is not served",
            entry.command_line(),
            entry.data_contract
        ),
    )
    .with_run(&format!("caster {} --json", entry.command_line())))
}

/// The adapter-level commands: `completions`, and the stubs reached only when a global flag precedes them.
fn adapter_command(
    reg: &Registry,
    path: &[String],
    leaf: &clap::ArgMatches,
    mode: Mode,
    start: Instant,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let meta = || Meta::new(VERSION, None, millis(start.elapsed()));
    let first = path.first().map(String::as_str).unwrap_or("");
    if first == tree::COMPLETIONS
        && let Some(shell) = tree::shell(leaf)
    {
        let script = completions(reg, shell);
        match mode {
            Mode::Text => output::write_text(out, &script),
            _ => {
                let mut data = CompletionsOutput::default();
                data.shell = shell.to_string();
                data.script = script;
                output::write_envelope(
                    out,
                    mode,
                    success(tree::COMPLETIONS, COMPLETIONS_CONTRACT, &data, meta()),
                );
            }
        }
        return 0;
    }
    let typed = path.join(" ");
    let e = match first {
        tree::HOOK | tree::MCP | tree::COCKPIT => CasterError::new(
            ErrorCode::Usage,
            format!("`caster {typed}` is dispatched by the binary itself and takes no global flag before it"),
        )
        .with_run(&format!("caster {typed}")),
        _ => CasterError::new(ErrorCode::Usage, format!("`caster {typed}` is not a command")).with_run("caster --help"),
    };
    let code = e.exit_code();
    match mode {
        Mode::Text => output::write_text(err, &output::error_text(&e)),
        _ => output::write_envelope(out, mode, Envelope::failure(&path.join("."), "", e, meta())),
    }
    code
}

/// A command line clap refused, or one that asked for help or the version.
fn clap_error(
    reg: &Registry,
    e: &clap::Error,
    pre: &Prescan,
    start: Instant,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let meta = Meta::new(VERSION, None, millis(start.elapsed()));
    let rendered = e.render().to_string();
    match (e.kind(), pre.mode) {
        (ErrorKind::DisplayHelp | ErrorKind::DisplayVersion, Mode::Text) => {
            output::write_text(out, &rendered);
            0
        }
        (ErrorKind::DisplayHelp, mode) => {
            let mut data = HelpOutput::default();
            data.command = pre.command();
            data.text = rendered;
            output::write_envelope(out, mode, success(&pre.op_name(reg), HELP_CONTRACT, &data, meta));
            0
        }
        (ErrorKind::DisplayVersion, mode) => {
            let mut data = VersionOutput::default();
            data.version = VERSION.to_string();
            data.contract = ENVELOPE.to_string();
            data.target = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
            output::write_envelope(out, mode, success("version", VERSION_CONTRACT, &data, meta));
            0
        }
        (_, Mode::Text) => {
            output::write_text(err, &rendered);
            ErrorCode::Usage.exit_code()
        }
        (kind, mode) => {
            let message = if kind == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand {
                format!("`{}` needs a subcommand", pre.command())
            } else {
                output::first_paragraph(&rendered)
            };
            let error = output::usage_error(&message, pre);
            let env = match pre.op(reg) {
                Some(entry) => envelope(entry, Err(error), meta),
                None => Envelope::failure(&pre.op_name(reg), "", error, meta),
            };
            output::write_envelope(out, mode, env);
            ErrorCode::Usage.exit_code()
        }
    }
}

/// A success envelope for an adapter-level output.
fn success<T: Serialize>(op: &str, contract: &str, data: &T, meta: Meta) -> Envelope {
    match serde_json::to_value(data) {
        Ok(v) => Envelope::success(op, contract, v, Vec::new(), meta),
        Err(_) => Envelope::failure(
            op,
            contract,
            CasterError::new(ErrorCode::Internal, "the output does not serialise to JSON"),
            meta,
        ),
    }
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// `--timings`: the phases of one invocation, written to stderr.
struct Timings {
    start: Instant,
    last: Instant,
    phases: Vec<(&'static str, Duration)>,
}

impl Timings {
    fn new(start: Instant) -> Self {
        Self {
            start,
            last: start,
            phases: Vec::new(),
        }
    }

    fn mark(&mut self, phase: &'static str) {
        let now = Instant::now();
        self.phases.push((phase, now - self.last));
        self.last = now;
    }

    fn print(&self, enabled: bool, err: &mut dyn Write) {
        if !enabled {
            return;
        }
        let mut parts: Vec<String> = self
            .phases
            .iter()
            .map(|(name, d)| format!("{name} {} ms", millis(*d)))
            .collect();
        parts.push(format!("total {} ms", millis(self.start.elapsed())));
        let _ = writeln!(err, "timings: {}", parts.join(", "));
    }
}
