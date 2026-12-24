//! What time it is, for everything this worker writes down and waits for.

use std::sync::{Mutex, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Milliseconds since 1970. While the worker runs this never goes back: when
/// the machine's clock is set to an earlier time, it goes on from where it
/// was, so that no wait stands still until the old time comes again.
pub fn now() -> i64 {
    static CLOCK: Clock = Clock(Mutex::new(None));
    CLOCK.read(machine(), Instant::now())
}

/// How far [`now`] is ahead of the machine's clock, which is the one that
/// stamps files.
pub fn ahead() -> i64 {
    (now() - machine()).max(0)
}

/// The machine's own clock, in milliseconds since 1970.
fn machine() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

/// The last time the machine's clock was believed, and when that was by one
/// that can't be set.
struct Clock(Mutex<Option<(i64, Instant)>>);

impl Clock {
    fn read(&self, machine: i64, at: Instant) -> i64 {
        let mut believed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let least = believed.map_or(i64::MIN, |(then, since)| {
            let passed = at.saturating_duration_since(since).as_millis();
            then.saturating_add(i64::try_from(passed).unwrap_or(i64::MAX))
        });
        if machine >= least {
            *believed = Some((machine, at));
        }
        machine.max(least)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn time_goes_on_when_the_machines_clock_goes_back() {
        let (clock, begun) = (Clock(Mutex::new(None)), Instant::now());
        let after = |seconds: u64| begun + Duration::from_secs(seconds);
        assert_eq!(clock.read(1_000_000, begun), 1_000_000);
        assert_eq!(clock.read(1_010_000, after(10)), 1_010_000);
        // Set back by 900 seconds: five more passed, and five are counted.
        assert_eq!(clock.read(115_000, after(15)), 1_015_000);
        assert_eq!(clock.read(120_000, after(20)), 1_020_000);
        // One that asked before and is served after goes no further back.
        assert_eq!(clock.read(113_000, after(5)), 1_010_000);
        // Set forward, as after a sleep the other clock doesn't count.
        assert_eq!(clock.read(9_000_000, after(30)), 9_000_000);
        assert_eq!(clock.read(9_001_000, after(31)), 9_001_000);
    }

    #[test]
    fn it_is_the_machines_time_as_a_rule() {
        assert!((now() - machine()).abs() < 1_000);
        assert!(ahead() < 1_000);
    }
}
