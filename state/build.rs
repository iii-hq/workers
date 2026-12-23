//! Build script for the `state` worker.
//!
//! 1. Forwards the build-time target triple to the binary as `env!("TARGET")`
//!    (used by `manifest.rs` for the registry `supported_targets` field).
//! 2. Builds the injected console UI that `src/ui.rs` embeds via
//!    `include_str!` when it is missing or stale. Set `SKIP_UI_BUILD=1` to
//!    use the existing `ui/dist/` outputs as-is.
//! 3. Builds the native app for the iii app (`native-ui/dist/native.js` and
//!    the widget declarations `dist/native.widgets.json`, embedded by
//!    `src/native_ui.rs`) the same way, also when the SDK it bundles changed.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    println!(
        "cargo:rustc-env=TARGET={}",
        std::env::var("TARGET").unwrap()
    );

    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);
    ui_build::ensure_built(&ui_build::Frontend {
        dir: "native-ui",
        assets: &["dist/native.js", "dist/native.widgets.json"],
        packages: &["packages/native-ui"],
        extra: &[],
        skip_env: "SKIP_UI_BUILD",
    });
}
