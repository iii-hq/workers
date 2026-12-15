//! Handing freed heap back to the operating system after work that read a
//! lot: a pass over a whole session, or a search that built text.
//!
//! The allocator keeps memory a large, short-lived read freed, for reuse.
//! On macOS it returns it only under memory pressure, so the process
//! footprint stays at its peak long after the work is done. These calls
//! ask the allocator to return its idle pages now.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// At most one release per this many milliseconds: a release walks the
/// allocator's free lists, so a burst of work releases once.
const MIN_INTERVAL_MS: u64 = 1_000;

static LAST_RELEASE_MS: AtomicU64 = AtomicU64::new(0);

/// Ask the allocator to return freed memory to the OS, at most once per
/// [`MIN_INTERVAL_MS`]. A no-op where the platform has no such call.
pub fn release_free_memory() {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let last = LAST_RELEASE_MS.load(Ordering::Relaxed);
    if now.saturating_sub(last) < MIN_INTERVAL_MS
        || LAST_RELEASE_MS
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    release();
}

#[cfg(target_os = "macos")]
fn release() {
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    // SAFETY: a null zone means every malloc zone, and a goal of 0 asks for
    // as much as each zone can give back; the call only returns free pages.
    unsafe {
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn release() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: glibc's malloc_trim only releases free memory at the top of
    // the heap and in free chunks; a pad of 0 keeps nothing in reserve.
    unsafe {
        malloc_trim(0);
    }
}

#[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
fn release() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_runs_and_is_rate_limited() {
        LAST_RELEASE_MS.store(0, Ordering::Relaxed);
        release_free_memory();
        let first = LAST_RELEASE_MS.load(Ordering::Relaxed);
        assert!(first > 0);
        release_free_memory();
        assert_eq!(LAST_RELEASE_MS.load(Ordering::Relaxed), first);
    }
}
