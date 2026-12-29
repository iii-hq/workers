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

/// What may travel unanswered at first and at least, up to the end of a read:
/// two to three seconds at 50 KB/s.
const LEAST_UNANSWERED: usize = 96 * 1024;
/// And at most, once answers come quickly. A line that turns slow has this much
/// ahead of it once: five seconds at 100 KB/s.
const MOST_UNANSWERED: usize = 512 * 1024;
/// An answer within this time allows twice as much as was on its way with it.
const QUICK: Duration = Duration::from_millis(500);
/// One that takes longer than this, half.
const SLOW: Duration = Duration::from_secs(2);
/// What travels between two questions. Several of them are open at a time, so
/// on a fast line an answer is there before anything has to wait for it.
const ASK_EVERY_BYTES: usize = LEAST_UNANSWERED / 4;
/// What travels around the data of one call. It counts: a program that prints
/// line by line sends more of this than of output.
const ENVELOPE_BYTES: usize = 400;
/// How long an answer may take: enough for 8 KB/s, and for 35 KB/s when a line
/// turns slow with the most on its way. On a slower one output piles up. A page
/// that is gone doesn't take this long, the engine answers for it.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(15);
/// How long nothing is asked of a page that didn't answer: a phone that sleeps
/// may hold a build up for 15 s in 75, not all the time.
const LEFT_ALONE: Duration = Duration::from_secs(60);

pub struct OutputFlow {
    access_key: String,
    /// How much may be unanswered now.
    limit: usize,
    /// Sent since the last question.
    unasked: usize,
    /// The open questions, the oldest first.
    asked: VecDeque<Question>,
    left_alone_until: Option<Instant>,
}

struct Question {
    /// What it answers for: all sent since the question before it.
    bytes: usize,
    /// All that was unanswered when it was asked, itself included. A quick
    /// answer says that the line carries this much, not more.
    ahead: usize,
    answer: Answer,
}

/// How long the answer took; `None` when none came.
pub type Answer = JoinHandle<Option<Duration>>;

impl Default for OutputFlow {
    fn default() -> Self {
        Self {
            access_key: String::new(),
            limit: LEAST_UNANSWERED,
            unasked: 0,
            asked: VecDeque::new(),
            left_alone_until: None,
        }
    }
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

    /// The call that asks is on its way.
    pub fn asked(&mut self, answer: Answer) {
        let bytes = std::mem::take(&mut self.unasked);
        self.asked.push_back(Question {
            bytes,
            ahead: self.unanswered() + bytes,
            answer,
        });
    }

    /// Returns once little enough is unanswered to send more.
    pub async fn room(&mut self) {
        loop {
            let full = self.unanswered() >= self.limit;
            let Some(oldest) = self.asked.front_mut() else {
                return;
            };
            if !full && !oldest.answer.is_finished() {
                return;
            }
            let ahead = oldest.ahead;
            let answer = (&mut oldest.answer).await.unwrap_or(None);
            self.asked.pop_front();
            match answer {
                Some(took) if took <= QUICK => {
                    self.limit = self.limit.max(ahead * 2).min(MOST_UNANSWERED);
                }
                Some(took) if took > SLOW => {
                    self.limit = self.limit.min(ahead / 2).max(LEAST_UNANSWERED);
                }
                Some(_) => {}
                None => {
                    self.asked.clear();
                    self.unasked = 0;
                    self.limit = LEAST_UNANSWERED;
                    self.left_alone_until = Some(Instant::now() + LEFT_ALONE);
                }
            }
        }
    }

    fn unanswered(&self) -> usize {
        self.asked.iter().map(|question| question.bytes).sum()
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
        answer: impl Fn() -> Answer,
    ) -> Option<usize> {
        for n in 1..=60 {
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
        assert_eq!(flow.unanswered(), LEAST_UNANSWERED);
    }

    #[tokio::test]
    async fn goes_on_when_the_oldest_question_is_answered() {
        let mut flow = OutputFlow::default();
        let (answer, answered) = tokio::sync::oneshot::channel();
        assert!(flow.asks("a", QUESTION, Instant::now()));
        flow.asked(tokio::spawn(async { answered.await.ok() }));
        for _ in 0..3 {
            assert!(flow.asks("a", QUESTION, Instant::now()));
            flow.asked(tokio::spawn(pending()));
        }
        assert!(!has_room(&mut flow).await);
        answer.send(Duration::from_secs(1)).unwrap();
        assert!(has_room(&mut flow).await);
    }

    #[tokio::test]
    async fn never_waits_for_a_page_that_answers() {
        let mut flow = OutputFlow::default();
        let at_once = || tokio::spawn(ready(Some(Duration::ZERO)));
        assert_eq!(questions_until_full(&mut flow, at_once).await, None);
    }

    /// Asks `questions` times before the first answer is read; all of them
    /// took `took`, or never came.
    async fn round(flow: &mut OutputFlow, questions: usize, took: Option<Duration>) {
        for _ in 0..questions {
            assert!(flow.asks("a", QUESTION, Instant::now()));
            let answer = tokio::spawn(ready(took));
            while !answer.is_finished() {
                tokio::task::yield_now().await;
            }
            flow.asked(answer);
        }
        assert!(has_room(flow).await);
    }

    #[tokio::test]
    async fn quick_answers_allow_more_only_when_much_was_on_its_way() {
        let quick = Some(Duration::from_millis(40));
        let mut flow = OutputFlow::default();
        // Typing: each answer is there before the next question.
        for _ in 0..20 {
            round(&mut flow, 1, quick).await;
        }
        assert_eq!(flow.limit, 96 * 1024);
        round(&mut flow, 4, quick).await;
        assert_eq!(flow.limit, 192 * 1024);
        round(&mut flow, 8, quick).await;
        round(&mut flow, 16, quick).await;
        round(&mut flow, 22, quick).await;
        assert_eq!(flow.limit, MOST_UNANSWERED);
    }

    #[tokio::test]
    async fn slow_answers_allow_less_and_none_at_all_the_least() {
        let mut flow = OutputFlow {
            limit: MOST_UNANSWERED,
            access_key: "a".to_string(),
            ..OutputFlow::default()
        };
        round(&mut flow, 16, Some(Duration::from_secs(1))).await;
        assert_eq!(flow.limit, MOST_UNANSWERED);
        for _ in 0..15 {
            assert!(flow.asks("a", QUESTION, Instant::now()));
            flow.asked(tokio::spawn(ready(Some(Duration::from_secs(1)))));
        }
        round(&mut flow, 1, Some(Duration::from_secs(3))).await;
        assert_eq!(flow.limit, 192 * 1024, "half of the 16 questions");
        // With little on its way, a slow answer says the line is slow.
        round(&mut flow, 1, Some(Duration::from_secs(3))).await;
        assert_eq!(flow.limit, LEAST_UNANSWERED);

        flow.limit = MOST_UNANSWERED;
        round(&mut flow, 1, None).await;
        assert_eq!(flow.limit, LEAST_UNANSWERED);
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
        flow.asked(tokio::spawn(ready(None)));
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
