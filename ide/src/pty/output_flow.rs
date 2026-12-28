//! How much output may be on its way to the page.
//!
//! Output goes out as calls nobody waits for, so a program that prints faster
//! than the line carries used to fill the worker's send queue. Everything typed
//! after that, Ctrl+C included, showed its effect only once the queue had gone
//! out. Now every so often one of these calls asks for an answer, and with too
//! much unanswered nothing more is sent. The program waits meanwhile, as it does
//! in any terminal that is slower than it.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;

/// What may travel unanswered, up to the end of a read: two to three seconds at
/// 50 KB/s. That is 64 to 96 KiB of output, and as much per round trip on a fast
/// line: nothing to notice nearby, about 640 KiB/s when the answer takes 100 ms.
const UNANSWERED_BYTES: usize = 96 * 1024;
/// What travels between two questions. Several of them are open at a time, so
/// on a fast line an answer is there before anything has to wait for it.
const ASK_EVERY_BYTES: usize = UNANSWERED_BYTES / 4;
/// What travels around the data of one call. It counts: a program that prints
/// line by line sends more of this than of output.
const ENVELOPE_BYTES: usize = 400;
/// How long an answer may take: enough for 8 KB/s. On a slower line output
/// piles up. A page that is gone doesn't take this long, the engine answers for
/// it.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(15);
/// How long nothing is asked of a page that didn't answer: a phone that sleeps
/// may hold a build up for 15 s in 75, not all the time.
const LEFT_ALONE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct OutputFlow {
    access_key: String,
    /// Sent since the last question.
    unasked: usize,
    /// The open questions, the oldest first, with what each one answers for.
    asked: VecDeque<(usize, JoinHandle<bool>)>,
    left_alone_until: Option<Instant>,
}

impl OutputFlow {
    /// Counts a call with `data` bytes, as they travel, for the page that
    /// attached with `access_key`. A page that comes back has a new one and
    /// starts anew, except when it only repeats the same attach. True when this
    /// call has to ask for an answer; it is then handed to `asked`.
    pub fn asks(&mut self, access_key: &str, data: usize, now: Instant) -> bool {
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
        self.unasked += data + ENVELOPE_BYTES;
        self.unasked >= ASK_EVERY_BYTES
    }

    /// The call that asks is on its way; `answer` is false when none came.
    pub fn asked(&mut self, answer: JoinHandle<bool>) {
        self.asked
            .push_back((std::mem::take(&mut self.unasked), answer));
    }

    /// Returns once little enough is unanswered to send more.
    pub async fn room(&mut self) {
        loop {
            let full = self.unanswered() >= UNANSWERED_BYTES;
            let Some((_, oldest)) = self.asked.front_mut() else {
                return;
            };
            if !full && !oldest.is_finished() {
                return;
            }
            let answered = oldest.await.unwrap_or(false);
            self.asked.pop_front();
            if !answered {
                self.asked.clear();
                self.unasked = 0;
                self.left_alone_until = Some(Instant::now() + LEFT_ALONE);
            }
        }
    }

    fn unanswered(&self) -> usize {
        self.asked.iter().map(|(bytes, _)| bytes).sum()
    }
}

#[cfg(test)]
mod tests {
    use std::future::{pending, ready};

    use super::*;

    /// The data of a call that is a question's worth.
    const QUESTION: usize = ASK_EVERY_BYTES - ENVELOPE_BYTES;

    async fn has_room(flow: &mut OutputFlow) -> bool {
        tokio::time::timeout(Duration::from_millis(50), flow.room())
            .await
            .is_ok()
    }

    /// Sends until something has to wait, with `answer` for every question.
    async fn questions_until_full(
        flow: &mut OutputFlow,
        answer: impl Fn() -> JoinHandle<bool>,
    ) -> Option<usize> {
        for n in 1..=20 {
            assert!(flow.asks("a", QUESTION, Instant::now()));
            flow.asked(answer());
            if !has_room(flow).await {
                return Some(n);
            }
        }
        None
    }

    #[tokio::test]
    async fn sends_on_with_open_questions_and_waits_when_too_much_is_unanswered() {
        let mut flow = OutputFlow::default();
        let never = || tokio::spawn(pending());
        assert_eq!(questions_until_full(&mut flow, never).await, Some(4));
        assert_eq!(flow.unanswered(), UNANSWERED_BYTES);
    }

    #[tokio::test]
    async fn goes_on_when_the_oldest_question_is_answered() {
        let mut flow = OutputFlow::default();
        let (answer, answered) = tokio::sync::oneshot::channel();
        assert!(flow.asks("a", QUESTION, Instant::now()));
        flow.asked(tokio::spawn(async { answered.await.unwrap_or(false) }));
        for _ in 0..3 {
            assert!(flow.asks("a", QUESTION, Instant::now()));
            flow.asked(tokio::spawn(pending()));
        }
        assert!(!has_room(&mut flow).await);
        answer.send(true).unwrap();
        assert!(has_room(&mut flow).await);
    }

    #[tokio::test]
    async fn never_waits_for_a_page_that_answers() {
        let mut flow = OutputFlow::default();
        let at_once = || tokio::spawn(ready(true));
        assert_eq!(questions_until_full(&mut flow, at_once).await, None);
    }

    #[test]
    fn short_lines_count_with_what_travels_around_them() {
        let mut flow = OutputFlow::default();
        let now = Instant::now();
        let line = 80;
        let sent = 1 + (0..).take_while(|_| !flow.asks("a", line, now)).count();
        assert_eq!(sent, ASK_EVERY_BYTES.div_ceil(line + ENVELOPE_BYTES));
    }

    #[tokio::test]
    async fn a_page_that_does_not_answer_is_left_alone_for_a_while() {
        let mut flow = OutputFlow::default();
        assert!(flow.asks("a", QUESTION, Instant::now()));
        flow.asked(tokio::spawn(ready(false)));
        // Lets the task end, so that the answer is there to be read.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let before = Instant::now();
        assert!(has_room(&mut flow).await);
        assert!(!flow.asks("a", QUESTION, before + LEFT_ALONE - Duration::from_secs(1)));
        assert!(flow.asks("a", QUESTION, Instant::now() + LEFT_ALONE));
    }

    #[tokio::test]
    async fn a_page_that_attaches_again_starts_anew() {
        let mut flow = OutputFlow::default();
        let never = || tokio::spawn(pending());
        assert!(questions_until_full(&mut flow, never).await.is_some());
        assert!(!flow.asks("b", QUESTION - 1, Instant::now()));
        assert!(has_room(&mut flow).await);
        assert!(flow.asks("b", 1, Instant::now()));
    }
}
