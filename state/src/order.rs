//! The place of each change among all of a store's changes, for the `order`
//! of its event.
//!
//! `state::on-changed` runs once per write, at the same time as the calls for
//! the writes next to it, so the events of writes made within a few
//! milliseconds of each other arrive in any order. The place is taken where
//! the change is made (under the store's lock, or in the script that writes to
//! Redis), so whoever hears them can tell which came last.
//!
//! It is a count that keeps up with the clock, in microseconds since the
//! epoch, and one more than the last when the clock is behind it. The store
//! keeps the last one (Redis in a key its scripts write, kv next to the scope
//! files), so it goes on growing when the clock goes back, also after a
//! restart. It stays a whole number that JavaScript holds exactly until the
//! year 2255.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The last place given. It only grows while the process runs, also when the
/// clock is set back.
#[derive(Debug, Default)]
pub struct Order(AtomicU64);

impl Order {
    /// Goes on after `last`, a place given before: by the same store, before
    /// it was started again.
    pub fn after(last: u64) -> Self {
        Self(AtomicU64::new(last))
    }

    /// The last place given, to a change or to a read.
    pub fn last(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    /// The place of a change made at `clock`: after every place given before.
    /// Take it while no other change can be made.
    pub fn of_change(&self, clock: u64) -> u64 {
        let next = |last: u64| Some(clock.max(last + 1));
        match self
            .0
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, next)
        {
            Ok(last) | Err(last) => clock.max(last + 1),
        }
    }

    /// The place of a read that begins at `clock`: every change up to it was
    /// made already, and the next one comes after it. Take it while no change
    /// can be made, before anything is read.
    pub fn of_read(&self, clock: u64) -> u64 {
        self.0.fetch_max(clock, Ordering::AcqRel).max(clock)
    }
}

/// What a write answered, with its place among the store's changes. `None`
/// when the store could not give it one.
#[derive(Debug, Clone, PartialEq)]
pub struct Ordered<T> {
    pub result: T,
    pub order: Option<u64>,
}

impl<T> std::ops::Deref for Ordered<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.result
    }
}

/// This machine's clock, in microseconds since the epoch.
pub fn clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_micros() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_grow_when_the_clock_stands_still_or_is_set_back() {
        let order = Order::default();
        assert_eq!(order.of_change(100), 100);
        assert_eq!(order.of_change(100), 101);
        assert_eq!(order.of_change(50), 102);
        assert_eq!(order.of_change(500), 500);
    }

    #[test]
    fn a_read_is_between_the_changes_before_it_and_those_after() {
        let order = Order::default();
        let before = order.of_change(100);
        // Nothing was written for a while, and the read says so.
        let read = order.of_read(200);
        assert!(before <= read);
        assert!(order.of_change(150) > read, "also when the clock went back");
        let last = order.of_change(300);
        assert_eq!(order.of_read(250), last);
    }

    #[test]
    fn places_go_on_after_those_given_before_a_restart() {
        let order = Order::after(1_000);
        assert_eq!(order.of_read(500), 1_000, "the clock went back");
        assert_eq!(order.of_change(500), 1_001);
        assert_eq!(order.last(), 1_001);
        assert_eq!(order.of_change(5_000), 5_000);
    }

    #[test]
    fn javascript_holds_a_place_exactly() {
        let max_safe_integer = (1u64 << 53) - 1;
        let order = Order::default();
        let now = order.of_change(clock());
        // 2026-01-01, and a hundred years from now.
        assert!(now > 1_767_225_600_000_000);
        assert!(now + 100 * 366 * 86_400_000_000 < max_safe_integer);
    }

    #[test]
    fn places_taken_at_once_are_all_different() {
        let order = Order::default();
        let mut given: Vec<u64> = std::thread::scope(|threads| {
            let hands: Vec<_> = (0..4)
                .map(|_| {
                    threads.spawn(|| (0..1000).map(|_| order.of_change(7)).collect::<Vec<_>>())
                })
                .collect();
            hands.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        given.sort_unstable();
        given.dedup();
        assert_eq!(given.len(), 4000);
    }
}
