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
    // The target's, not the build host's: a build script's own cfg is the host.
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let target = var("TARGET");
    let msvc = var("CARGO_CFG_TARGET_ENV") == "msvc";
    let mut build = cc::Build::new();
    build
        .files(files)
        .include("vendor/iiiui")
        .include("vendor/quickjs")
        .define("_GNU_SOURCE", None)
        .define("NDEBUG", None)
        .define("CONFIG_VERSION", Some("\"2026-06-04\""))
        .opt_level(2)
        .debug(false)
        .warnings(false);
    if msvc {
        // Windows: clang-cl, never MSVC's cl, which has none of the GNU extensions QuickJS is written in; the
        // app's native/windows (vendor/windows) for the pthread.h and sys/time.h QuickJS takes from a Unix. The
        // 128-bit division of its BigInt (__udivti3) links against Rust's own compiler builtins.
        if !compiler_set(&target) {
            build.compiler(clang_cl());
        }
        build
            .include("vendor/windows")
            .define("_CRT_SECURE_NO_WARNINGS", None)
            .flag("/clang:-std=gnu11")
            .flag("/J") // char unsigned
            .flag("/clang:-fwrapv");
    } else {
        build.std("gnu11").flag("-funsigned-char").flag("-fwrapv");
    }
    build
        .flag_if_supported("-Wno-sign-compare")
        .flag_if_supported("-Wno-unused-parameter")
        .flag_if_supported("-Wno-unused-function")
        .flag_if_supported("-Wno-unused-variable")
        .flag_if_supported("-Wno-unused-but-set-variable")
        .flag_if_supported("-Wno-implicit-fallthrough")
        .flag_if_supported("-Wno-missing-field-initializers");
    build.compile("iiiui");
    // musl's libc holds the maths and the threads itself, and an -lm there finds the build host's glibc libm.a, which
    // needs glibc's errno. Windows's are in its C runtime and kernel32, which Rust links anyway.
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

/// A C compiler named for this target (CC_<target>, TARGET_CC, CC), as cargo-xwin sets: cc uses it then. Each is
/// registered, so setting one later builds the C again (cc registers them only when it reads them itself).
fn compiler_set(target: &str) -> bool {
    let keys = [
        format!("CC_{target}"),
        format!("CC_{}", target.replace('-', "_")),
        "TARGET_CC".to_string(),
        "CC".to_string(),
    ];
    for k in &keys {
        println!("cargo:rerun-if-env-changed={k}");
    }
    keys.iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

/// clang-cl on PATH, or where LLVM's Windows installer puts it (GitHub's Windows images have it there).
fn clang_cl() -> std::path::PathBuf {
    let installed = std::path::Path::new(r"C:\Program Files\LLVM\bin\clang-cl.exe");
    let on_path = std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path)
            .any(|dir| dir.join("clang-cl.exe").is_file() || dir.join("clang-cl").is_file())
    });
    if !on_path && installed.is_file() {
        installed.to_path_buf()
    } else {
        "clang-cl".into()
    }
}
