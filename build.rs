//! Build script: compiles the embedded React dashboard before the crate builds.
//!
//! `build.rs` is its own crate, so it needs its own crate-level documentation
//! even though the library is thoroughly documented.
//!
//! It currently only WARNS when the frontend build fails, which is a known trap:
//! a missing `ui/node_modules` then yields a green build serving an empty
//! dashboard. The canon's own rule — dead code fails the build rather than
//! printing a warning nobody reads — argues for making this fatal.

fn main() {
    // Build the React frontend before compiling
    let ui_dir = std::path::Path::new("ui");
    if ui_dir.exists() {
        let status = std::process::Command::new("npm")
            .args(["run", "build"])
            .current_dir(ui_dir)
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:warning=UI built successfully");
            }
            Ok(s) => {
                println!("cargo:warning=UI build failed with status: {s}");
            }
            Err(e) => {
                println!("cargo:warning=UI build skipped (npm not available): {e}");
            }
        }
    }
}
