//! Builds the embedded screens for the iii app, `native-ui/dist/native.js`, and
//! its widgets' declarations when they are missing or stale
//! (`src/native_ui.rs` embeds them).
//!
//! Set `SKIP_UI_BUILD=1` to use the existing `dist/` output as it is.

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
