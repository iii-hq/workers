fn main() {
    println!("cargo:rerun-if-env-changed=III_LLVM");
    // At an address that is known, the compiler starts twice as fast: see `build.rs` of iiic.
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "linux"
        && std::env::var_os("III_LLVM").is_some()
    {
        println!("cargo:rustc-link-arg-bins=-no-pie");
    }
}
