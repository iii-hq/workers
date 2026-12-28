include!("../build/firmware_check.rs");
include!("../build/static_kernel.rs");

#[test]
fn firmware_check_rejects_an_lfs_pointer_and_a_wrong_sum() {
    let sums = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/firmware/SHA256SUMS"))
        .unwrap();
    let real = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/firmware/libkrunfw-linux-x86_64.so"
    ))
    .unwrap();
    assert!(check_firmware("libkrunfw-linux-x86_64.so", &real, &sums).is_ok());
    let lfs = b"version https://git-lfs.github.com/spec/v1\n";
    assert!(
        check_firmware("libkrunfw-linux-x86_64.so", lfs, &sums)
            .unwrap_err()
            .contains("not an ELF")
    );
    let mut tampered = real.clone();
    *tampered.last_mut().unwrap() ^= 1;
    assert!(
        check_firmware("libkrunfw-linux-x86_64.so", &tampered, &sums)
            .unwrap_err()
            .contains("SHA256SUMS")
    );
}

#[test]
fn firmware_check_handles_dylib_and_unlisted_files() {
    let sums = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/firmware/SHA256SUMS"))
        .unwrap();
    let dylib = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/firmware/libkrunfw-darwin-aarch64.dylib"
    ))
    .unwrap();
    assert!(check_firmware("libkrunfw-darwin-aarch64.dylib", &dylib, &sums).is_ok());
    // An ELF is not a Mach-O, and a file without a SHA256SUMS line is refused.
    assert!(
        check_firmware("libkrunfw-darwin-aarch64.dylib", b"\x7fELF", &sums)
            .unwrap_err()
            .contains("Mach-O")
    );
    assert!(
        check_firmware("libkrunfw-linux-riscv64.so", b"\x7fELF", &sums)
            .unwrap_err()
            .contains("no entry")
    );
}

/// The macOS kernel comes out of the pinned dylib without running it: the
/// `_KERNEL_BUNDLE` bytes, less the literal's NUL, with the pinned length,
/// the aarch64 `Image` magic and the pinned sha256. Runs on every host.
#[test]
fn the_darwin_kernel_is_read_from_the_mach_o() {
    let dylib = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/firmware/libkrunfw-darwin-aarch64.dylib"
    ))
    .unwrap();
    let image = darwin_kernel(&DARWIN_KERNEL, &dylib).unwrap();
    assert_eq!(image.len(), DARWIN_KERNEL.len);
    assert_eq!(image.len() % 65536, 0, "msb_krun maps whole pages");
    assert_eq!(&image[0x38..0x3c], b"ARM\x64");

    let fails = |bytes: &[u8], pin: &DarwinKernel| darwin_kernel(pin, bytes).unwrap_err();
    assert!(fails(b"\x7fELF", &DARWIN_KERNEL).contains("not a 64-bit arm64 Mach-O"));
    assert!(fails(&dylib[..4096], &DARWIN_KERNEL).contains("truncated"));
    let other = DarwinKernel {
        symbol: "_OTHER",
        ..DARWIN_KERNEL
    };
    assert!(fails(&dylib, &other).contains("no _OTHER symbol"));
    let longer = DarwinKernel {
        len: DARWIN_KERNEL.len + 1,
        ..DARWIN_KERNEL
    };
    assert!(fails(&dylib, &longer).contains("expected"));
    let mut tampered = dylib.clone();
    let at = dylib.len() / 2;
    tampered[at] ^= 1;
    assert!(fails(&tampered, &DARWIN_KERNEL).contains("sha256"));
}
