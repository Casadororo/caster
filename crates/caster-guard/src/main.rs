//! caster-guard: the executor policy guard (architecture §7.6, §12.2 item 4, R-EXEC-01).
//!
//! An executor CLI runs it before every tool use, from the managed block `caster executor install` writes into
//! the vendor config. It answers with its exit code:
//!
//! - `caster-guard check --policy <file> [--format toolcall|argv] [--cwd <dir>] [-- <argv>...]`: exit 0 allows;
//!   exit 2 blocks, with `Blocked: not permitted in this sandbox.` on stderr and, when the policy refused the
//!   call, a neutral hint such as `Hint: stay inside this repository.` Nothing else is printed: no rule ID, no
//!   rule text, no path, no tool name.
//!   - `toolcall` (the default without `--`) reads a JSON object with `tool_name` and `tool_input` on stdin,
//!     the shape executor CLIs send their hooks; `argv` (the default with `--`) takes the command after `--`.
//!   - Relative paths resolve against `--cwd`, else the call's own `cwd` field, else the process's working
//!     directory. That directory must itself lie inside the clone or a readable directory, or every call blocks.
//! - `caster-guard explain --policy <file> [--format toolcall|argv] [--cwd <dir>] [-- <command>...]`, for the
//!   owner's debugging: prints `verdict: allow`, or `verdict: deny` with the neutral kind (`path`, `publish`,
//!   `hooks`, `history`, `branch`, `command`, `dynamic`, `input`) and the hint, and exits like `check`. Without
//!   `--format`, a single argument after `--` is read as a whole command line. `explain` is not neutral: on a
//!   failure its stderr gives the reason, which can quote the policy path or an OS error. Never wire it into a
//!   hook; only `check` is a hook command.
//!
//! The guard fails closed: an unreadable or invalid policy, a call it cannot read, an unknown working directory,
//! a malformed command line and a panic all exit 2. It never exits with any other code, because a hook runner
//! may treat other codes as a non-blocking error. The policy itself is a `GuardSpec` (architecture §11) in JSON.
//!
//! It links caster-policy without its `primary` feature, so the binary carries only the executor rules and
//! neutral texts; `xtask guard-scan` proves it names nothing of the primary (architecture §2).

mod call;
mod cli;
mod run;
mod spec;

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    // A panic message could quote the call or a source path: the hook stays silent, and the panic blocks.
    std::panic::set_hook(Box::new(|_| {}));
    let mut stderr = std::io::stderr();
    let status = run::guarded(&mut stderr, || {
        let args: Vec<OsString> = std::env::args_os().skip(1).collect();
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let stderr = std::io::stderr();
        let mut io = run::Io {
            stdin: &mut stdin.lock(),
            stdout: &mut stdout.lock(),
            stderr: &mut stderr.lock(),
            cwd: std::env::current_dir().ok(),
        };
        run::main(&args, &mut io)
    });
    status.exit_code()
}
