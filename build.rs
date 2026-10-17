//! Build script: compiles the embedded React dashboard before the crate builds.
//!
//! `build.rs` is its own crate, so it needs its own crate-level documentation
//! even though the library is thoroughly documented.
//!
//! **A failed dashboard build FAILS the build.** It used to print a warning and
//! carry on, and the crate embeds `ui/dist` with rust-embed — so the binary
//! compiled green and shipped whatever dashboard was already on disk, stale
//! included. That happened for real: a deploy logged
//! `UI build failed with status: exit status: 2`, finished normally, and the
//! server kept serving the PREVIOUS dashboard until someone noticed the asset
//! hash had not moved.
//!
//! A warning nobody reads is the same argument the canon makes for
//! `dead_code = "deny"`: in an asynchronous workflow the failure has to stop the
//! build, or it is not a failure.

use std::path::Path;
use std::process::Command;

/// Build `ui/` and prove it produced the entry point the crate embeds.
///
/// # Panics
///
/// When `ui/` is absent, when `npm` cannot be run, when `npm run build` fails,
/// or when it reports success without emitting `ui/dist/index.html`. Each message
/// names the command that fixes it, because the reader is looking at a failed
/// build and knows nothing else.
fn main() {
    let ui_dir = Path::new("ui");
    assert!(
        ui_dir.is_dir(),
        "`ui/` is missing, so there is no dashboard to embed. This is a broken \
         checkout rather than a build option -- restore it before building."
    );

    // `.expect` rather than `panic!`: the crate denies `clippy::panic`, and the
    // canon leaves `expect_used` off precisely so an `expect` can carry the
    // message. A build script fails BY aborting, so this is the sanctioned form.
    let status = Command::new("npm")
        .args(["run", "build"])
        .current_dir(ui_dir)
        .status()
        .expect(
            "could not run `npm run build` in ui/. The dashboard is embedded in the \
             binary, so Node and npm are build requirements: install them, then run \
             `cd ui && npm ci`.",
        );

    assert!(
        status.success(),
        "`npm run build` failed ({status}). The crate embeds ui/dist, so continuing \
         would produce a binary serving a stale or absent dashboard while the build \
         looked green. The usual cause is a node_modules that EXISTS but is out of \
         date -- that is not the same as missing. Fix: `cd ui && npm ci`."
    );

    // Assert the EFFECT, not the exit code. A build that reports success without
    // emitting its entry point would otherwise surface as a rust-embed failure
    // somewhere less obvious, or not at all.
    let index = ui_dir.join("dist").join("index.html");
    assert!(
        index.is_file(),
        "`npm run build` reported success but `{}` does not exist, so there is \
         nothing to embed.",
        index.display()
    );

    println!("cargo:warning=UI built successfully");
}
