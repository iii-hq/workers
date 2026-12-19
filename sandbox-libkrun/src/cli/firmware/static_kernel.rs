//! macOS: the guest kernel linked into this binary (msb_krun `static-krunfw`).
//! Other hosts link none ([`require`] fails there; Linux loads libkrunfw).
//!
//! Every VM on macOS, sealed or not, boots this kernel. No libkrunfw file is
//! looked up, copied or loaded: `III_LIBKRUNFW_PATH`, `~/.iii/lib` and the
//! system and Homebrew folders have no effect. So the adapter loads no dylib
//! of its own, and it runs with the hardened runtime without
//! `com.apple.security.cs.disable-library-validation`.
//!
//! `build.rs` reads the image from the pinned `libkrunfw-darwin-aarch64.dylib`
//! (`embed-libkrunfw`) without running it. A build without the feature has
//! no kernel: [`require`] says so, and a VM start fails before the VMM.

#[cfg(target_os = "macos")]
use std::os::raw::c_char;

#[cfg(has_static_kernel)]
mod image {
    include!(concat!(env!("OUT_DIR"), "/static_kernel.rs"));

    /// msb_krun maps the image into the guest: it must be writable and
    /// aligned to the host page. ld64 caps the section alignment at 16 KiB,
    /// the Apple Silicon page, so [`super::require`] checks the address.
    #[repr(C, align(65536))]
    pub(super) struct Image(pub [u8; LEN]);

    pub(super) static mut IMAGE: Image =
        Image(*include_bytes!(concat!(env!("OUT_DIR"), "/kernel.bin")));
}

/// The image's host address, length, load and entry addresses.
#[cfg(has_static_kernel)]
fn image() -> (*mut u8, usize, u64, u64) {
    let image = &raw mut image::IMAGE;
    (
        image.cast(),
        std::mem::size_of::<image::Image>(),
        image::GUEST_ADDR,
        image::ENTRY_ADDR,
    )
}

/// `Ok` when this build boots a VM on macOS: it links the kernel, at an
/// address aligned to the host page. Else why not (no path in the text).
pub fn require() -> Result<(), String> {
    #[cfg(has_static_kernel)]
    {
        let (addr, _, _, _) = image();
        // SAFETY: sysconf has no preconditions.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page <= 0 || !(addr as usize).is_multiple_of(page as usize) {
            return Err(format!(
                "the guest kernel linked into this build is not aligned to the host page \
                 ({page} bytes)"
            ));
        }
        Ok(())
    }
    #[cfg(not(has_static_kernel))]
    {
        Err(
            "this build has no guest kernel: on macOS the kernel is linked into the adapter; \
             rebuild with --features embed-libkrunfw"
                .into(),
        )
    }
}

/// Whether this build boots a VM on macOS ([`require`]).
pub fn available() -> bool {
    require().is_ok()
}

/// msb_krun's `static-krunfw` accessor. Only the default image exists: a
/// `krunfw_path` (non-null `path`) selects nothing, and a build without the
/// kernel, or one at a misaligned address, returns null; msb_krun then
/// fails the build of the VM.
///
/// # Safety
/// msb_krun calls it with valid out-pointers; `path` is null or a
/// NUL-terminated string.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn krunfw_get_kernel(
    path: *const c_char,
    guest_addr: *mut u64,
    entry_addr: *mut u64,
    size: *mut usize,
) -> *mut c_char {
    if !path.is_null() || require().is_err() {
        return std::ptr::null_mut();
    }
    #[cfg(has_static_kernel)]
    {
        let (addr, len, guest, entry) = image();
        // SAFETY: the caller passes valid out-pointers.
        unsafe {
            *guest_addr = guest;
            *entry_addr = entry;
            *size = len;
        }
        addr.cast()
    }
    #[cfg(not(has_static_kernel))]
    {
        let _ = (guest_addr, entry_addr, size);
        std::ptr::null_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_macos_links_a_kernel() {
        assert_eq!(available(), cfg!(has_static_kernel));
        if !cfg!(target_os = "macos") {
            assert!(!available());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_the_default_image_is_served() {
        let (mut guest, mut entry, mut size) = (0u64, 0u64, 0usize);
        let get = |path: *const c_char, g: &mut u64, e: &mut u64, s: &mut usize| {
            // SAFETY: valid out-pointers; `path` is null or a C string.
            unsafe { krunfw_get_kernel(path, g, e, s) }
        };
        let named = get(
            c"/tmp/libkrunfw.5.dylib".as_ptr(),
            &mut guest,
            &mut entry,
            &mut size,
        );
        assert!(named.is_null(), "a krunfw_path selects no image");
        let default = get(std::ptr::null(), &mut guest, &mut entry, &mut size);
        if cfg!(has_static_kernel) {
            require().unwrap();
            let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
            assert!(!default.is_null() && (default as usize).is_multiple_of(page));
            assert_eq!((guest, entry), (0x8000_0000, 0x8000_0000));
            assert!(size > 16 << 20 && size.is_multiple_of(page), "{size}");
            // An aarch64 `Image`: its magic at 0x38.
            let head = unsafe { std::slice::from_raw_parts(default.cast::<u8>(), 0x40) };
            assert_eq!(&head[0x38..0x3c], b"ARM\x64");
        } else {
            assert!(default.is_null());
            assert!(require().unwrap_err().contains("embed-libkrunfw"));
        }
    }
}
