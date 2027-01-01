//! Build script for the `system` worker: builds the console UI
//! (`ui/dist/page.js` and `styles.css`, embedded by `src/ui.rs`) and the native app for the iii
//! app (`native-ui/dist/native.js` and the widget declarations
//! `dist/native.widgets.json`, embedded by `src/native_ui.rs`, bundling
//! the `@iii-dev/native-ui` SDK) when they are missing or stale (`ui_build`).
//!
//! Set `SKIP_UI_BUILD=1` to use the existing `dist/` as-is.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);
    ui_build::ensure_built(&ui_build::Frontend {
        dir: "native-ui",
        assets: &["dist/native.js", "dist/native.widgets.json"],
        packages: &["packages/native-ui"],
        extra: &[],
        skip_env: "SKIP_UI_BUILD",
    });
}
