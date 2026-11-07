//! caster: the CLI, the MCP server and the hook handler (architecture §7.14).
//!
//! `caster hook <handler>` goes to caster-hooks (always exit 0), `caster mcp serve` to caster-mcp,
//! `caster cockpit [args]` to the `caster-cockpit` binary, and everything else to caster-cli.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    match args.get(1).and_then(|a| a.to_str()) {
        Some("hook") => hook(args.get(2).and_then(|a| a.to_str()).unwrap_or("")),
        Some("mcp") => caster::mcp_main(&args[2..]),
        Some("cockpit") => caster::cockpit_main(&args[2..]),
        _ => ExitCode::from(caster_cli::run(&caster::registry(), args, &caster::context)),
    }
}

/// The hook path: panics are caught inside `hook_main`, so the default panic message is silenced to keep
/// stderr clean; the answer is the JSON on stdout and the exit code is always 0.
fn hook(handler: &str) -> ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    let mut stdin = Vec::new();
    // An unreadable stdin is handled like an unparsable one: the failure policy answers.
    let _ = std::io::stdin().read_to_end(&mut stdin);
    let out = caster::hook_main(handler, &stdin);
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
    ExitCode::SUCCESS
}
