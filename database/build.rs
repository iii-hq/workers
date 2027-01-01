//! Build script for the `database` worker.
//!
//! `src/ui.rs` embeds `ui/dist/page.js`, `ui/dist/page-body.js` and
//! `ui/dist/styles.css` via `include_str!`; the shared helper rebuilds them
//! when missing or stale.
//! `src/native_ui.rs` embeds what the iii app's Chat shows for a query,
//! `native-ui/dist/native.js`, with its declaration.
//! Set `SKIP_UI_BUILD=1` to use the existing `dist/` outputs as-is.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    ui_build::ensure_console_ui(&["dist/page.js", "dist/page-body.js", "dist/styles.css"]);
    ui_build::ensure_built(&ui_build::Frontend {
        dir: "native-ui",
        assets: &["dist/native.js", "dist/native.messages.json"],
        packages: &["packages/native-ui"],
        extra: &[],
        skip_env: "SKIP_UI_BUILD",
    });
}
