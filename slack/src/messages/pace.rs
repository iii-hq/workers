//! How often one Slack method may be asked in one workspace.
//!
//! Slack counts requests per method, workspace and app, and publishes two
//! limits for `conversations.history` and `conversations.replies`: 50 or more
//! a minute for an app made inside its own workspace or approved for the Slack
//! Marketplace, and 1 a minute with at most 15 messages for any other app
//! (<https://docs.slack.dev/apis/web-api/rate-limits/>). Nothing tells an app
//! which of the two it has. One refusal does not either: a chat that pages
//! through a long history can cause it. An app under the lower limit is refused
//! again after a request or two.

use std::time::{Duration, Instant};

/// After a refusal so soon after another. More than the minute of the lower
/// limit, so there is room for a chat to read what it was told about.
pub const SLOW: Duration = Duration::from_secs(90);
/// How long that keeps the pace slow.
const SLOW_FOR: Duration = Duration::from_secs(3600);
/// Two refusals belong together when they lie no further apart than this...
const TOGETHER: Duration = Duration::from_secs(600);
/// ... with no more requests of ours from one to the other.
const HARDLY_ASKED: u32 = 3;

#[derive(Debug)]
pub struct Pace {
    normal: Duration,
    next: Option<Instant>,
    slow_until: Option<Instant>,
    refused_at: Option<Instant>,
    asked_since: u32,
}

impl Pace {
    /// At most one request in `normal` while Slack does not object.
    pub fn every(normal: Duration) -> Self {
        Self {
            normal,
            next: None,
            slow_until: None,
            refused_at: None,
            asked_since: 0,
        }
    }

    pub fn ready(&self, now: Instant) -> bool {
        self.next.is_none_or(|next| now >= next)
    }

    pub fn slow(&self, now: Instant) -> bool {
        self.slow_until.is_some_and(|until| now < until)
    }

    /// True once, when the slow pace has come to its end.
    pub fn slow_is_over(&mut self, now: Instant) -> bool {
        self.slow_until.take_if(|until| now >= *until).is_some()
    }

    fn distance(&self, now: Instant) -> Duration {
        if self.slow(now) { SLOW } else { self.normal }
    }

    pub fn asked(&mut self, now: Instant) {
        self.asked_since = self.asked_since.saturating_add(1);
        self.next = Some(now + self.distance(now));
    }

    /// Slack refused what was [`asked`](Self::asked) last and said to wait
    /// `retry_after`.
    pub fn refused(&mut self, now: Instant, retry_after: Duration) {
        let again = self.asked_since <= HARDLY_ASKED
            && self
                .refused_at
                .is_some_and(|at| now.duration_since(at) < TOGETHER);
        if again || self.slow(now) {
            self.slow_until = Some(now + SLOW_FOR);
        }
        self.refused_at = Some(now);
        self.asked_since = 0;
        self.next = Some(now + retry_after.max(self.distance(now)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn pace() -> (Pace, Instant) {
        (Pace::every(3 * SECOND), Instant::now())
    }

    #[test]
    fn requests_keep_their_distance() {
        let (mut pace, now) = pace();
        assert!(pace.ready(now));
        pace.asked(now);
        assert!(!pace.ready(now + 2 * SECOND));
        assert!(pace.ready(now + 3 * SECOND));
    }

    #[test]
    fn one_refusal_waits_as_long_as_slack_says_and_no_longer() {
        let (mut pace, now) = pace();
        pace.asked(now);
        pace.refused(now, 30 * SECOND);
        assert!(!pace.ready(now + 29 * SECOND));
        let again = now + 30 * SECOND;
        assert!(pace.ready(again));
        pace.asked(again);
        assert!(pace.ready(again + 3 * SECOND), "a chat may have caused it");
    }

    #[test]
    fn refused_again_at_once_is_the_lower_limit_for_an_hour() {
        let (mut pace, now) = pace();
        pace.asked(now);
        pace.refused(now, 60 * SECOND);
        // One request goes through, the next is refused.
        pace.asked(now + 60 * SECOND);
        let second = now + 63 * SECOND;
        pace.asked(second);
        pace.refused(second, SECOND);
        assert!(pace.slow(second));
        assert!(!pace.ready(second + 89 * SECOND), "one in 90 seconds");
        assert!(pace.ready(second + 90 * SECOND));
        pace.asked(second + 90 * SECOND);
        assert!(!pace.ready(second + 179 * SECOND));
        let later = second + 3601 * SECOND;
        pace.asked(later);
        assert!(pace.ready(later + 3 * SECOND));
    }

    #[test]
    fn refusals_far_apart_do_not_belong_together() {
        let (mut pace, now) = pace();
        pace.asked(now);
        pace.refused(now, 30 * SECOND);
        for n in 1..=10u32 {
            pace.asked(now + n * 30 * SECOND);
        }
        pace.refused(now + 300 * SECOND, 30 * SECOND);
        assert!(!pace.slow(now + 300 * SECOND), "ten were answered between");
        let later = now + 2000 * SECOND;
        pace.asked(later);
        pace.refused(later, 30 * SECOND);
        assert!(!pace.slow(later), "half an hour lies between");
    }
}
