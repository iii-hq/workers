//! Build script for the `voice` worker.
//!
//! 1. Forwards the build-time target triple to the binary as `env!("TARGET")`
//!    (used by `manifest.rs` for the registry `supported_targets` field).
//! 2. Builds the injected console UI that `src/ui.rs` embeds via
//!    `include_str!` when it is missing or stale. Set `SKIP_UI_BUILD=1` to
//!    use the existing `ui/dist/` outputs as-is.

#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    const WHISPER_CMAKE: &str = "CMAKE_PROJECT_whisper.cpp_INCLUDE";
    let target = std::env::var("TARGET").expect("Cargo sets TARGET");
    let os = std::env::var("CARGO_CFG_TARGET_OS").expect("Cargo sets CARGO_CFG_TARGET_OS");
    let windows_vulkan = target == "x86_64-pc-windows-msvc";
    println!("cargo:rustc-check-cfg=cfg(voice_accelerator)");
    if os == "macos" || target == "x86_64-unknown-linux-gnu" || windows_vulkan {
        println!("cargo:rustc-cfg=voice_accelerator");
    }
    // Embedded Whisper also supports Vulkan on other Linux targets.
    println!("cargo:rustc-check-cfg=cfg(voice_whisper_vulkan)");
    println!("cargo:rerun-if-env-changed={WHISPER_CMAKE}");
    if os == "linux" || windows_vulkan {
        println!("cargo:rustc-cfg=voice_whisper_vulkan");
        let expected = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("cmake/whisper.cmake");
        let configured =
            std::env::var_os(WHISPER_CMAKE).and_then(|path| std::fs::canonicalize(path).ok());
        assert!(
            configured.is_some() && configured == expected.canonicalize().ok(),
            "Vulkan-enabled Voice builds need the Whisper CMake hook. Build from the Workers repository so Cargo reads .cargo/config.toml."
        );
    }
    if target == "x86_64-unknown-linux-gnu" {
        // The CUDA child uses the same no-TTS Sherpa archive with a separately loaded ORT.
        println!("cargo:rustc-link-arg=-Wl,--wrap=OrtGetApiBase");
    }
    println!("cargo:rustc-env=TARGET={target}");

    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);
}
