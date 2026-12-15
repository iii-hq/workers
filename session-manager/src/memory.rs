//! Handing freed heap back to the operating system after work that read a
//! lot: a pass over a whole session, or a search that built text.
//!
//! The allocator keeps memory a large, short-lived read freed, for reuse,
//! so the process footprint can stay near its peak after the work is done.
//! On glibc, `malloc_trim` returns those idle pages now.
//!
//! macOS has no working equivalent: `malloc_zone_pressure_relief` released
//! 0 bytes on macOS 26 (for all zones, the default zone, and each zone),
//! with 263 MB of footprint over 120 MB of live heap. There the system
//! reclaims idle pages only under memory pressure, so this is a no-op.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// At most one release per this many milliseconds: a release walks the
/// allocator's free lists, so a burst of work releases once.
const MIN_INTERVAL_MS: u64 = 1_000;

static LAST_RELEASE_MS: AtomicU64 = AtomicU64::new(0);

/// Ask the allocator to return freed memory to the OS, at most once per
/// [`MIN_INTERVAL_MS`]. A no-op where the platform has no working call.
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

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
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
