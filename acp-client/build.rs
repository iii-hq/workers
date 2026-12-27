//! Build script for the `acp-client` worker.
//!
//! Builds the injected console UI that `src/ui.rs` embeds via `include_str!`
//! and the adapter for Cursor's library that `src/cursor.rs` embeds, when one
//! is missing or stale. Set `SKIP_UI_BUILD=1` to use the existing
//! outputs in both `dist/` folders as they are.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);
    ui_build::ensure_built(&ui_build::Frontend {
        dir: "cursor",
        assets: &["dist/adapter.mjs"],
        packages: &[],
        extra: &["cursor/build.mjs"],
        skip_env: "SKIP_UI_BUILD",
    });
}
