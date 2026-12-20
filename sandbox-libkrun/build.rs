use std::path::PathBuf;

include!("build/firmware_check.rs");
include!("build/static_kernel.rs");

fn main() {
    // This is a compile-time ABI predicate, not evidence that KVM is usable.
    println!("cargo::rustc-check-cfg=cfg(sealed_vmm_abi)");
    let target_is = |key, value| std::env::var(key).as_deref() == Ok(value);
    if target_is("CARGO_CFG_TARGET_OS", "linux")
        && target_is("CARGO_CFG_TARGET_ARCH", "x86_64")
        && target_is("CARGO_CFG_TARGET_ENV", "gnu")
        && target_is("CARGO_CFG_TARGET_POINTER_WIDTH", "64")
    {
        println!("cargo::rustc-cfg=sealed_vmm_abi");
    }
    // R8: the sealed VM on Hypervisor.framework (Apple Silicon macOS). A
    // compile-time predicate too, not evidence that HVF is usable.
    println!("cargo::rustc-check-cfg=cfg(sealed_hvf)");
    if target_is("CARGO_CFG_TARGET_OS", "macos") && target_is("CARGO_CFG_TARGET_ARCH", "aarch64") {
        println!("cargo::rustc-cfg=sealed_hvf");
    }
    // Dev self-sign (signed door, design section 12 D2/D3) is compiled into
    // every build except a release: `.github/scripts/deployment_train.py`
    // `build()` sets III_RELEASE_BUILD=1 in cargo's environment.
    println!("cargo::rustc-check-cfg=cfg(door_dev_sign)");
    println!("cargo:rerun-if-env-changed=III_RELEASE_BUILD");
    if std::env::var("III_RELEASE_BUILD").as_deref() != Ok("1") {
        println!("cargo::rustc-cfg=door_dev_sign");
    }
    println!("cargo::rustc-check-cfg=cfg(has_libkrunfw)");
    println!("cargo::rustc-check-cfg=cfg(has_static_kernel)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build/firmware_check.rs");
    println!("cargo:rerun-if-changed=build/static_kernel.rs");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    // --- libkrunfw embedding ---
    // The VMM (msb_krun) is compiled as a Rust dependency -- no external libkrun needed.
    // Only libkrunfw (guest kernel firmware) requires embedding.
    let libkrunfw_dest = out_dir.join("libkrunfw");
    if cfg!(feature = "embed-libkrunfw") {
        let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        let (target_os, ext) = if os == "macos" {
            ("darwin", "dylib")
        } else {
            ("linux", "so")
        };

        let file_name = format!("libkrunfw-{target_os}-{arch}.{ext}");
        let fw_path = crate_dir.join("firmware").join(&file_name);
        let sums_path = crate_dir.join("firmware").join("SHA256SUMS");
        println!("cargo:rerun-if-changed={}", fw_path.display());
        println!("cargo:rerun-if-changed={}", sums_path.display());

        // Fail closed: a missing, LFS-pointer or tampered firmware must never ship as a 1-byte stub.
        let bytes = std::fs::read(&fw_path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", fw_path.display()));
        let sums = std::fs::read_to_string(&sums_path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", sums_path.display()));
        check_firmware(&file_name, &bytes, &sums).unwrap_or_else(|e| panic!("{e}"));
        if os == "macos" {
            // macOS links the guest kernel into the binary (msb_krun
            // `static-krunfw`): no dylib is embedded, written or loaded.
            let pin = &DARWIN_KERNEL;
            assert_eq!(file_name, pin.file_name, "no pinned kernel for {file_name}");
            let image = darwin_kernel(pin, &bytes).unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(out_dir.join("kernel.bin"), image).expect("failed to write the kernel");
            std::fs::write(
                out_dir.join("static_kernel.rs"),
                format!(
                    "pub const LEN: usize = {};\npub const GUEST_ADDR: u64 = {:#x};\n\
                     pub const ENTRY_ADDR: u64 = {:#x};\n",
                    image.len(),
                    pin.guest_addr,
                    pin.entry_addr
                ),
            )
            .expect("failed to write the kernel constants");
            println!("cargo:rustc-cfg=has_static_kernel");
            std::fs::write(&libkrunfw_dest, [0u8]).expect("failed to write libkrunfw placeholder");
        } else {
            std::fs::write(&libkrunfw_dest, &bytes).expect("failed to write libkrunfw to OUT_DIR");
        }
    } else {
        std::fs::write(&libkrunfw_dest, [0u8]).expect("failed to write libkrunfw placeholder");
    }
    if std::fs::metadata(&libkrunfw_dest).is_ok_and(|m| m.len() > 1) {
        println!("cargo:rustc-cfg=has_libkrunfw");
    }
}
