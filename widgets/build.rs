//! Builds what `src/sdk.rs` embeds, `native-ui/dist/`: the SDK in front of
//! every widget, and what the compiler knows of it.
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
        assets: &["dist/sdk.js", "dist/sdk.json"],
        packages: &["packages/native-ui"],
        extra: &[],
        skip_env: "SKIP_UI_BUILD",
    });
}
