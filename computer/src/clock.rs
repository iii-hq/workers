//! Two clocks. What is told to others says when, by the machine's own
//! ([`now_ms`]): somebody can set that one, and a network corrects it. How long
//! ago something was, or how long it lasts, is counted by one that only goes
//! forward ([`steady_ms`]).

use std::sync::LazyLock;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn system_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// The machine's clock (ms since 1970).
#[cfg(not(test))]
pub fn now_ms() -> i64 {
    system_ms()
}

/// Milliseconds that nothing sets back or ahead. They start at what the
/// machine's clock read when the worker began.
pub fn steady_ms() -> i64 {
    static BEGAN: LazyLock<(Instant, i64)> = LazyLock::new(|| (Instant::now(), system_ms()));
    let (began, at) = *BEGAN;
    at + began.elapsed().as_millis() as i64
}

/// The two clocks go apart by this much on their own (ms), and by as long as
/// this thread waited between reading one and the other.
const APART_MS: i64 = 50;

/// What the machine's clock says now of the steady moment `at`: the same answer
/// each time, until somebody sets it.
pub fn told(at: i64) -> i64 {
    static AHEAD: AtomicI64 = AtomicI64::new(0);
    let began = steady_ms();
    let ahead = now_ms() - began;
    let known = AHEAD.load(Ordering::Relaxed);
    if (ahead - known).abs() <= APART_MS + (steady_ms() - began) {
        return at + known;
    }
    AHEAD.store(ahead, Ordering::Relaxed);
    at + ahead
}

#[cfg(test)]
thread_local! {
    static STEP_MS: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn now_ms() -> i64 {
    system_ms() + STEP_MS.get()
}

/// Somebody sets the machine's clock `by_ms` ahead, for this test's thread.
#[cfg(test)]
pub fn step(by_ms: i64) {
    STEP_MS.set(STEP_MS.get() + by_ms);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_that_is_set_moves_no_duration() {
        let (began, then) = (steady_ms(), now_ms());
        step(-20_000);
        assert!(now_ms() < then);
        assert!((0..5_000).contains(&(steady_ms() - began)));
        // A moment is told by the clock people see now.
        assert!((-50..=5_000).contains(&(now_ms() - told(began))));
        assert_eq!(told(began), told(began));
    }
}
