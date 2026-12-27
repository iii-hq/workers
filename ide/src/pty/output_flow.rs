//! How much output may be on its way to the page.
//!
//! Output goes out as calls nobody waits for, so a program that prints faster
//! than the line carries used to fill the worker's send queue. Everything typed
//! after that, Ctrl+C included, showed its effect only once the queue had gone
//! out. Now every so often one of these calls waits for its answer. The program
//! waits meanwhile, as it does in any terminal that is slower than it.

use std::time::{Duration, Instant};

/// Output between two answers: 64 KiB, what T3 Code lets travel as well. It is
/// a second on a slow phone line, and no limit to notice on a fast one.
const CONFIRM_EVERY_BYTES: usize = 64 * 1024;
/// How long an answer may take. Over a line slower than this allows, output
/// piles up as it did before.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(5);
/// How long nothing is asked of a page that didn't answer: a phone that sleeps
/// must not hold up a build.
const LEFT_ALONE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct OutputFlow {
    page: String,
    unconfirmed: usize,
    left_alone_until: Option<Instant>,
}

impl OutputFlow {
    /// Counts `bytes` for `page`. True when the call that carries them has to
    /// wait for its answer.
    pub fn waits(&mut self, page: &str, bytes: usize, now: Instant) -> bool {
        if self.page != page {
            *self = Self {
                page: page.to_string(),
                ..Self::default()
            };
        }
        if self.left_alone_until.is_some_and(|until| now < until) {
            return false;
        }
        self.left_alone_until = None;
        self.unconfirmed += bytes;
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

    const CHUNK: usize = 16 * 1024;

    #[test]
    fn every_64_kib_one_call_waits() {
        let mut flow = OutputFlow::default();
        let now = Instant::now();
        let waits: Vec<bool> = (0..9).map(|_| flow.waits("a", CHUNK, now)).collect();
        assert_eq!(
            waits,
            [false, false, false, true, false, false, false, true, false]
        );
    }

    #[test]
    fn typing_never_waits() {
        let mut flow = OutputFlow::default();
        let now = Instant::now();
        assert!((0..1_000).all(|_| !flow.waits("a", 8, now)));
    }

    #[test]
    fn a_page_that_does_not_answer_is_left_alone_for_a_while() {
        let mut flow = OutputFlow::default();
        let now = Instant::now();
        assert!(flow.waits("a", CONFIRM_EVERY_BYTES, now));
        flow.unanswered(now);
        let later = now + LEFT_ALONE - Duration::from_millis(1);
        assert!(!flow.waits("a", CONFIRM_EVERY_BYTES, later));
        assert!(flow.waits("a", CONFIRM_EVERY_BYTES, now + LEFT_ALONE));
    }

    #[test]
    fn another_page_starts_anew() {
        let mut flow = OutputFlow::default();
        let now = Instant::now();
        flow.unanswered(now);
        assert!(!flow.waits("b", CONFIRM_EVERY_BYTES - 1, now));
        assert!(flow.waits("b", 1, now));
        assert!(!flow.waits("a", 1, now));
    }
}
