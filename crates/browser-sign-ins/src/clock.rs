use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since 1970, by this computer's clock.
pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}
