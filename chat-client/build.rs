//! Builds the page of `src/ui.rs` (`ui/dist/`) when it is missing or older than its source. Set `SKIP_UI_BUILD=1` to
//! use what is there as it is.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);
}
