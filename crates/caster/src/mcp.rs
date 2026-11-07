//! `caster mcp serve [--families F,…] [--schema compact|full]` (architecture §9).

use crate::{context, registry};
use caster_mcp::{SchemaProfile, ServeOpts};
use caster_op::{GlobalOpts, McpFamily};
use std::ffi::OsString;
use std::process::ExitCode;

/// The usage line printed with an argument error.
const USAGE: &str =
    "usage: caster mcp serve [--families core,review,owner,economy,recovery,admin] [--schema compact|full]";

/// Parses the arguments after `mcp`: `serve`, then `--families` (comma-separated, repeatable) and `--schema`,
/// each as `--flag value` or `--flag=value`.
pub fn parse_serve_args(args: &[String]) -> Result<ServeOpts, String> {
    let mut it = args.iter();
    match it.next().map(String::as_str) {
        Some("serve") => {}
        Some(other) => return Err(format!("unknown mcp command `{other}`")),
        None => return Err("missing mcp command `serve`".into()),
    }
    let mut opts = ServeOpts::default();
    let mut families: Option<Vec<McpFamily>> = None;
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || -> Result<String, String> {
            match &inline {
                Some(v) => Ok(v.clone()),
                None => it.next().cloned().ok_or_else(|| format!("{flag} needs a value")),
            }
        };
        match flag {
            "--families" => {
                let list = families.get_or_insert_with(Vec::new);
                for name in value()?.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                    let f = McpFamily::from_name(name).ok_or_else(|| format!("unknown MCP family `{name}`"))?;
                    if !list.contains(&f) {
                        list.push(f);
                    }
                }
            }
            "--schema" => {
                let v = value()?;
                opts.schema = SchemaProfile::from_name(&v).ok_or_else(|| format!("unknown schema profile `{v}`"))?;
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    if let Some(f) = families {
        if f.is_empty() {
            return Err("--families names no family".into());
        }
        opts.families = f;
    }
    Ok(opts)
}

/// Serves MCP on stdin and stdout. Argument errors exit 2; a context or server error exits with its code.
pub fn mcp_main(args: &[OsString]) -> ExitCode {
    let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let opts = match parse_serve_args(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("caster mcp: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let mut global = GlobalOpts::default();
    global.json = true;
    let ctx = match context(&global) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("caster mcp: {}: {}", e.code, e.message);
            return ExitCode::from(e.exit_code());
        }
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    match caster_mcp::serve(&registry(), ctx, opts, stdin.lock(), stdout.lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("caster mcp: {}: {}", e.code, e.message);
            ExitCode::from(e.exit_code())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn mcp_serve_defaults_to_every_family_but_admin_and_compact_schemas() {
        let o = parse_serve_args(&args(&["serve"])).unwrap();
        assert_eq!(o.families, McpFamily::DEFAULT);
        assert!(!o.families.contains(&McpFamily::Admin));
        assert_eq!(o.schema, SchemaProfile::Compact);
    }

    #[test]
    fn mcp_serve_parses_families_and_schema_in_both_forms() {
        let o = parse_serve_args(&args(&["serve", "--families", "core,admin", "--schema=full"])).unwrap();
        assert_eq!(o.families, vec![McpFamily::Core, McpFamily::Admin]);
        assert_eq!(o.schema, SchemaProfile::Full);
        let o = parse_serve_args(&args(&["serve", "--families=review", "--families", "review,owner"])).unwrap();
        assert_eq!(o.families, vec![McpFamily::Review, McpFamily::Owner]);
    }

    #[test]
    fn mcp_serve_refuses_bad_arguments() {
        for bad in [
            &["serve", "--families", "nope"][..],
            &["serve", "--schema", "huge"],
            &["serve", "--schema"],
            &["serve", "--families", ","],
            &["serve", "--port", "1"],
            &["list"],
            &[],
        ] {
            assert!(parse_serve_args(&args(bad)).is_err(), "{bad:?} parsed");
        }
    }
}
