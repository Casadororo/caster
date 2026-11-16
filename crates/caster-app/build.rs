//! Checks that the frontend was built, then runs tauri-build with the app's command list (docs/design/app.md §5.3).
//!
//! The build script never runs npm: installing packages here would reach the network during `cargo build` and
//! rerun unpredictably. `cargo xtask app build` builds the frontend first.

include!("src/command_list.rs");

fn main() {
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/dist");
    println!("cargo:rerun-if-changed=../../app/dist");
    println!("cargo:rerun-if-changed=src/command_list.rs");
    if !dist.join("index.html").is_file() {
        eprintln!("app/dist is missing: run `cargo xtask app build` (it needs Node LTS, see docs/design/app.md §5.1)");
        std::process::exit(1);
    }
    // tauri-build embeds the Windows application manifest (Common Controls v6) into the binary only; a test that
    // builds a Tauri app links `TaskDialogIndirect`, which the system's default comctl32 lacks, and would not start
    // (STATUS_ENTRYPOINT_NOT_FOUND). The tests get the same dependency from the MSVC linker.
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        println!("cargo:rustc-link-arg-tests=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-tests=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' \
             version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
    let manifest = tauri_build::AppManifest::new().commands(COMMANDS);
    let attributes = tauri_build::Attributes::new().app_manifest(manifest);
    if let Err(e) = tauri_build::try_build(attributes) {
        eprintln!("tauri-build failed: {e:#}");
        std::process::exit(1);
    }
}
