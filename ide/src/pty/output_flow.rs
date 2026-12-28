//! How much output may be on its way to the page.
//!
//! Output goes out as calls nobody waits for, so a program that prints faster
//! than the line carries used to fill the worker's send queue. Everything typed
//! after that, Ctrl+C included, showed its effect only once the queue had gone
//! out. Now every so often one of these calls waits for its answer. The program
//! waits meanwhile, as it does in any terminal that is slower than it.

use std::time::{Duration, Instant};

/// What may travel between two answers, two seconds at 50 KB/s. With full reads
/// that is about 64 KiB of output. It also limits a fast line to that much per
/// round trip: nothing to notice nearby, 640 KiB/s when the answer takes 100 ms.
const CONFIRM_EVERY_BYTES: usize = 96 * 1024;
/// What travels around the data of one call. It counts: a program that prints
/// line by line sends more of this than of output.
const ENVELOPE_BYTES: usize = 400;
/// How long an answer may take: enough for 7 KB/s. On a slower line output
/// piles up. A page that is gone doesn't take this long, the engine answers for
/// it.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(15);
/// How long nothing is asked of a page that didn't answer: a phone that sleeps
/// must not hold up a build.
const LEFT_ALONE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct OutputFlow {
    access_key: String,
    unconfirmed: usize,
    left_alone_until: Option<Instant>,
}

impl OutputFlow {
    /// Counts a call with `data` bytes, as they travel, for the page that
    /// attached with `access_key`. A page that comes back has a new one and
    /// starts anew, except when it only repeats the same attach. True when this
    /// call has to wait for its answer.
    pub fn waits(&mut self, access_key: &str, data: usize, now: Instant) -> bool {
        if self.access_key != access_key {
            *self = Self {
                access_key: access_key.to_string(),
                ..Self::default()
            };
        }
        if self.left_alone_until.is_some_and(|until| now < until) {
            return false;
        }
        self.left_alone_until = None;
        self.unconfirmed += data + ENVELOPE_BYTES;
        if self.unconfirmed < CONFIRM_EVERY_BYTES {
            return false;
        }
        self.unconfirmed = 0;
        true
    }

    /// The page didn't answer.
    pub fn unanswered(&mut self, now: Instant) {
        self.left_alone_until = Some(now + LEFT_ALONE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The data of a call that fills a quarter of the limit, and of one that
    /// fills it.
    const QUARTER: usize = CONFIRM_EVERY_BYTES / 4 - ENVELOPE_BYTES;
    const FULL: usize = CONFIRM_EVERY_BYTES - ENVELOPE_BYTES;

    #[test]
    fn a_call_waits_each_time_the_limit_is_reached() {
        let mut flow = OutputFlow::default();
        let now = Instant::now();
        let waits: Vec<bool> = (0..9).map(|_| flow.waits("a", QUARTER, now)).collect();
        assert_eq!(
            waits,
            [false, false, false, true, false, false, false, true, false]
        );
    }

    #[test]
    fn short_lines_count_with_what_travels_around_them() {
        let mut flow = OutputFlow::default();
        let now = Instant::now();
        let line = 80;
        let sent = 1 + (0..).take_while(|_| !flow.waits("a", line, now)).count();
        assert_eq!(sent, CONFIRM_EVERY_BYTES.div_ceil(line + ENVELOPE_BYTES));
    }

    #[test]
    fn a_page_that_does_not_answer_is_left_alone_for_a_while() {
        let mut flow = OutputFlow::default();
        let now = Instant::now();
        assert!(flow.waits("a", FULL, now));
        flow.unanswered(now);
        let later = now + LEFT_ALONE - Duration::from_millis(1);
        assert!(!flow.waits("a", FULL, later));
        assert!(flow.waits("a", FULL, now + LEFT_ALONE));
    }

    #[test]
    fn a_page_that_attaches_again_starts_anew() {
        let mut flow = OutputFlow::default();
        let now = Instant::now();
        assert!(flow.waits("a", FULL, now));
        flow.unanswered(now);
        assert!(!flow.waits("b", FULL - 1, now));
        assert!(flow.waits("b", 1, now));
        assert!(!flow.waits("a", 1, now));
    }
}
