//! Compiles the vendored VM (vendor/iiiui, vendor/quickjs: the iii app's native/, byte for byte) into
//! one static library, with the defines and flags of the app's native/Package.swift and Android's
//! CMakeLists.txt: the engine always optimised and without asserts, `char` unsigned, wrapping signed
//! overflow, the release date as the version.

fn main() {
    let files = [
        "vendor/iiiui/iiiui.c",
        "vendor/iiiui/iiiui_host.c",
        "vendor/iiiui/iiiui_bin.c",
        "vendor/quickjs/quickjs.c",
        "vendor/quickjs/dtoa.c",
        "vendor/quickjs/libregexp.c",
        "vendor/quickjs/libunicode.c",
        "vendor/quickjs/cutils.c",
    ];
    let mut build = cc::Build::new();
    build
        .files(files)
        .include("vendor/iiiui")
        .include("vendor/quickjs")
        .define("_GNU_SOURCE", None)
        .define("NDEBUG", None)
        .define("CONFIG_VERSION", Some("\"2026-06-04\""))
        .std("gnu11")
        .opt_level(2)
        .debug(false)
        .flag("-funsigned-char")
        .flag("-fwrapv")
        .warnings(false)
        .flag_if_supported("-Wno-sign-compare")
        .flag_if_supported("-Wno-unused-parameter")
        .flag_if_supported("-Wno-unused-function")
        .flag_if_supported("-Wno-unused-variable")
        .flag_if_supported("-Wno-unused-but-set-variable")
        .flag_if_supported("-Wno-implicit-fallthrough")
        .flag_if_supported("-Wno-missing-field-initializers");
    build.compile("iiiui");
    // The target's, not the build host's: a build script's own cfg is the host. musl's libc holds the maths and the
    // threads itself, and an -lm there finds the build host's glibc libm.a, which needs glibc's errno.
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let unix = var("CARGO_CFG_TARGET_FAMILY")
        .split(',')
        .any(|f| f == "unix");
    if unix && var("CARGO_CFG_TARGET_ENV") != "musl" {
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=pthread");
    }
    println!("cargo:rerun-if-changed=vendor");
    println!("cargo:rerun-if-changed=build.rs");
}
