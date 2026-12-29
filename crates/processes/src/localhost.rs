//! Which `localhost` a process sees.

use std::sync::OnceLock;

/// Names the `localhost` of this process: the running system, and in it the
/// network a container may have to itself. Two workers with the same key reach
/// the same programs under `localhost`; with different ones they don't, also on
/// one machine. Random, the same until the machine restarts, and only good for
/// comparing. `None` where it can't be read, which says nothing.
pub fn localhost_key() -> Option<&'static str> {
    static KEY: OnceLock<Option<String>> = OnceLock::new();
    KEY.get_or_init(read).as_deref()
}

#[cfg(target_os = "linux")]
fn read() -> Option<String> {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let network = std::fs::read_link("/proc/self/ns/net").ok()?;
    let network = network.to_str()?;
    let network = network.strip_prefix("net:[")?.strip_suffix(']')?;
    Some(format!("{}-{network}", boot.trim()))
}

#[cfg(target_os = "macos")]
fn read() -> Option<String> {
    let mut buffer = [0_u8; 64];
    let mut len = buffer.len();
    // SAFETY: the name ends with a zero byte, and `len` is the buffer's length.
    let status = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    let key = std::ffi::CStr::from_bytes_until_nul(&buffer).ok()?;
    let key = key.to_str().ok()?;
    (status == 0 && !key.is_empty()).then(|| key.to_string())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn read() -> Option<String> {
    None
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn a_process_has_one_and_reads_the_same_again() {
        let key = localhost_key().expect("this system tells it");
        assert!(
            key.len() > 30 && !key.contains(char::is_whitespace),
            "{key}"
        );
        assert_eq!(read().as_deref(), Some(key));
    }
}
