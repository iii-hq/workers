//! Build script for the queue worker: builds the native app the iii app draws
//! when it is missing or stale. `src/native_ui.rs` embeds
//! `native-ui/dist/native.js`, with its widgets' declarations.
//!
//! Set `SKIP_UI_BUILD=1` to use the existing `dist/` outputs as they are.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    println!(
        "cargo:rustc-env=TARGET={}",
        std::env::var("TARGET").unwrap()
    );

    ui_build::ensure_built(&ui_build::Frontend {
        dir: "native-ui",
        assets: &["dist/native.js", "dist/native.widgets.json"],
        packages: &["packages/native-ui"],
        extra: &[],
        skip_env: "SKIP_UI_BUILD",
    });
}
