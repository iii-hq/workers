//! Build script for the `memory` worker.
//!
//! 1. Forwards the build-time target triple to the binary as `env!("TARGET")`
//!    (used by `manifest.rs` for the registry `supported_targets` field).
//! 2. Builds the embedded frontends when they are missing or stale: the
//!    injected console UI of `src/ui.rs` (`ui/dist/`) and the native app for
//!    the iii app of `src/native_ui.rs` (`native-ui/dist/`, with its widgets'
//!    declarations). Set `SKIP_UI_BUILD=1` to use the existing outputs as
//!    they are.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    println!(
        "cargo:rustc-env=TARGET={}",
        std::env::var("TARGET").unwrap()
    );

    ui_build::ensure_console_ui(&["dist/page.js", "dist/page-body.js", "dist/styles.css"]);
    ui_build::ensure_built(&ui_build::Frontend {
        dir: "native-ui",
        assets: &["dist/native.js", "dist/native.widgets.json"],
        packages: &["packages/native-ui"],
        extra: &[],
        skip_env: "SKIP_UI_BUILD",
    });
}
