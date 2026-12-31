//! Builds what the binary embeds when it is missing or older than its source: the page of the ADE of `src/ui.rs`
//! (`ui/dist/`) and the native app of `src/native_ui.rs` (`native-ui/dist/`). Set `SKIP_UI_BUILD=1` to use what is
//! there as it is.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);
    ui_build::ensure_built(&ui_build::Frontend {
        dir: "native-ui",
        assets: &["dist/native.js"],
        packages: &["packages/native-ui"],
        // What the worker says, the order of messages and more that shows nothing by itself is the page's.
        extra: &["ui/src"],
        skip_env: "SKIP_UI_BUILD",
    });
}
