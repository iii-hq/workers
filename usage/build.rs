//! Build script for the usage worker: builds the console page that `src/ui.rs`
//! embeds, `ui/dist/page.js` and `styles.css`, when it is missing or stale.
//!
//! Set `SKIP_UI_BUILD=1` to use the existing `dist/` outputs as they are.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);
}
