//! Renders caster templates during development.
//!
//! - `cargo run -p caster-templates --example render -- plugin <dir>` writes the generated plugin files
//!   (`caster_templates::plugin_files`) under `<dir>`, the repository's `plugin/`; the drift test then passes.
//! - `cargo run -p caster-templates --example render -- <template> [<preset>]` prints one template rendered with
//!   the `init` context of a preset (default `rust`), with a placeholder `gate.verify_sha8`.

use caster_templates::{init_ctx, plugin_files, render};
use serde_json::json;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("render: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, dir] if cmd == "plugin" => {
            for (path, text) in plugin_files().map_err(|e| e.to_string())? {
                let file = Path::new(dir).join(&path);
                if let Some(parent) = file.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
                println!("wrote {}", file.display());
            }
            Ok(())
        }
        [name, rest @ ..] if rest.len() <= 1 => {
            let preset = rest.first().map_or("rust", String::as_str);
            let mut ctx = init_ctx(preset, "example").map_err(|e| e.to_string())?;
            ctx.set("gate.verify_sha8", json!("00000000"));
            print!("{}", render(name, &ctx).map_err(|e| e.to_string())?);
            Ok(())
        }
        _ => Err("usage: render plugin <dir> | render <template> [<preset>]".into()),
    }
}
