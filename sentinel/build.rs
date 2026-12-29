#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    if let Ok(target) = std::env::var("TARGET") {
        println!("cargo:rustc-env=TARGET={target}");
    }

    // `src/ui.rs` embeds the console UI, `src/native_ui.rs` the native UI for
    // the iii app with its widgets' declarations. Set `SKIP_UI_BUILD=1` to
    // use the existing `dist/` outputs as they are.
    ui_build::ensure_console_ui(&["dist/page.js", "dist/page-body.js", "dist/styles.css"]);
    ui_build::ensure_built(&ui_build::Frontend {
        dir: "native-ui",
        assets: &["dist/native.js", "dist/native.widgets.json"],
        packages: &["packages/native-ui"],
        extra: &[],
        skip_env: "SKIP_UI_BUILD",
    });
}
