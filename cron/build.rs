//! Build script for the cron worker: builds the embedded frontends when they
//! are missing or stale.
//!
//! - `src/ui.rs` embeds the console UI, `ui/dist/page.js` and `styles.css`;
//! - `src/native_ui.rs` embeds the native app for the iii app,
//!   `native-ui/dist/native.js`, with its widgets' and its message's
//!   declarations.
//!
//! Set `SKIP_UI_BUILD=1` to use the existing `dist/` outputs as they are.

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
        assets: &[
            "dist/native.js",
            "dist/native.widgets.json",
            "dist/native.messages.json",
        ],
        packages: &["packages/native-ui"],
        extra: &[],
        skip_env: "SKIP_UI_BUILD",
    });
}
