//! Answers kept for a moment, so that several screens on one list cost GitHub
//! one read, and kept longer for when GitHub does not answer: a list that says
//! how old it is beats an empty one.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use iii_sdk::errors::Error;
use tokio::time::Instant;

use super::gh::Problem;

/// Questions remembered at once; the one asked longest ago goes first.
const QUESTIONS: usize = 64;
/// How long an answer may stand in for one GitHub does not give.
const STANDS_IN: Duration = Duration::from_secs(6 * 60 * 60);
/// A failure is not tried again before this, or a minute when GitHub limits
/// the calls.
const AFTER_FAILURE: Duration = Duration::from_secs(10);
const AFTER_LIMIT: Duration = Duration::from_secs(60);
/// The least a read asked to be fresh waits after another one.
pub(crate) const FRESH_EVERY: Duration = Duration::from_secs(2);

/// What was asked, and what was written, one after another. It is no time: a
/// clock can be set back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Order(u64);

impl Order {
    pub fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::SeqCst))
    }
}

/// An answer and when it was read.
#[derive(Debug)]
pub(crate) struct Got<T> {
    pub value: Arc<T>,
    pub read_at: DateTime<Utc>,
    /// What was written before this is in it.
    pub asked: Order,
    /// Why this is not a new answer, when GitHub did not give one.
    pub late: Option<Problem>,
}

// Derived, it would ask for `T: Clone`.
impl<T> Clone for Got<T> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            read_at: self.read_at,
            asked: self.asked,
            late: self.late.clone(),
        }
    }
}

impl<T> Got<T> {
    pub fn read_at(&self) -> String {
        self.read_at.to_rfc3339_opts(SecondsFormat::Secs, true)
    }

    /// This older answer for a read that failed, if that passes by itself.
    pub fn instead_of(&self, error: &Error) -> Option<Self> {
        passing(error).map(|problem| late(self, &problem))
    }
}

struct Slot<T> {
    answer: Option<(Got<T>, Instant, Duration)>,
    /// When it arrived. It is as old as when it was asked for.
    came: Option<Instant>,
    /// The last failure, and until when it is not tried again.
    failed: Option<(Problem, Instant)>,
}

type Slots<T> = HashMap<String, (Arc<tokio::sync::Mutex<Slot<T>>>, Instant)>;

/// The answers of one read, by question.
pub(crate) struct Kept<T> {
    slots: Mutex<Slots<T>>,
    /// Answers asked for before this are no longer new: something was written.
    since: Mutex<Option<Order>>,
}

impl<T> Kept<T> {
    pub fn new() -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            since: Mutex::new(None),
        }
    }

    /// Every next question asks GitHub again. The answers stay for when it
    /// does not answer.
    pub fn forget(&self) {
        self.forget_before(Order::next());
    }

    /// The same for what was asked for before this.
    pub fn forget_before(&self, order: Order) {
        let mut since = self.since.lock().unwrap_or_else(|e| e.into_inner());
        *since = Some(since.map_or(order, |since| since.max(order)));
    }

    /// The answer to `question` and how old it is, if it may still stand in and
    /// nothing was written since.
    pub async fn last(&self, question: &str) -> Option<(Got<T>, Duration)> {
        let (got, age, written) = self.before(question).await?;
        (!written).then_some((got, age))
    }

    /// The same, also when something was written since: that it was, is the last.
    pub async fn before(&self, question: &str) -> Option<(Got<T>, Duration, bool)> {
        let slot = {
            let slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            slots.get(question).map(|(slot, _)| slot.clone())
        }?;
        let slot = slot.lock().await;
        let (got, at, _) = slot.answer.as_ref()?;
        let since = *self.since.lock().unwrap_or_else(|e| e.into_inner());
        let written = since.is_some_and(|since| since > got.asked);
        let age = at.elapsed();
        (age < STANDS_IN).then(|| (got.clone(), age, written))
    }

    fn slot(&self, question: &str) -> Arc<tokio::sync::Mutex<Slot<T>>> {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if slots.len() >= QUESTIONS && !slots.contains_key(question) {
            let oldest = slots.iter().min_by_key(|(_, (_, at))| *at);
            if let Some(key) = oldest.map(|(key, _)| key.clone()) {
                slots.remove(&key);
            }
        }
        let empty = || {
            let slot = Slot {
                answer: None,
                came: None,
                failed: None,
            };
            (Arc::new(tokio::sync::Mutex::new(slot)), Instant::now())
        };
        let (slot, asked) = slots.entry(question.to_string()).or_insert_with(empty);
        *asked = Instant::now();
        slot.clone()
    }

    /// The answer to `question`: the kept one while it is new, else what
    /// `read` gives with how long that is new. Callers with one question wait
    /// for one read. An answer is as old as the moment it was asked for: what
    /// was written while GitHub answered may not be in it.
    #[cfg(test)]
    pub async fn get<F, Fut>(&self, question: &str, fresh: bool, read: F) -> Result<Got<T>, Error>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<(T, Duration), Error>>,
    {
        self.get_within(question, fresh.then_some(FRESH_EVERY), read)
            .await
    }

    /// The same for a caller who says how old a kept answer may be: without
    /// `within`, as long as the one who read it said that it is new.
    pub async fn get_within<F, Fut>(
        &self,
        question: &str,
        within: Option<Duration>,
        read: F,
    ) -> Result<Got<T>, Error>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<(T, Duration), Error>>,
    {
        let slot = self.slot(question);
        let asked = Instant::now();
        let mut slot = slot.lock().await;
        let now = Instant::now();
        let since = *self.since.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((got, at, new_for)) = &slot.answer {
            let written = since.is_some_and(|since| since > got.asked);
            let is_new = asked.saturating_duration_since(*at) < within.unwrap_or(*new_for);
            // GitHub can take longer to answer than a page to ask again because
            // of what the answer brought.
            let came = slot.came.map(|came| asked.saturating_duration_since(came));
            let just_came = within.is_some() && came.is_some_and(|ago| ago < FRESH_EVERY);
            if !written && (is_new || just_came) {
                return Ok(got.clone());
            }
        }
        if let (Some((problem, until)), Some((got, at, _))) = (&slot.failed, &slot.answer)
            && now < *until
            && now.duration_since(*at) < STANDS_IN
        {
            return Ok(late(got, problem));
        }
        let (read_at, order) = (Utc::now(), Order::next());
        match read().await {
            Ok((value, new_for)) => {
                let got = Got {
                    value: Arc::new(value),
                    read_at,
                    asked: order,
                    late: None,
                };
                slot.answer = Some((got.clone(), now, new_for));
                slot.came = Some(Instant::now());
                slot.failed = None;
                Ok(got)
            }
            Err(error) => {
                let Some(problem) = passing(&error) else {
                    // Signed out, no access, not there: an old list would lie.
                    slot.answer = None;
                    return Err(error);
                };
                let wait = if problem.code == "rate_limited" {
                    AFTER_LIMIT
                } else {
                    AFTER_FAILURE
                };
                let answer = match &slot.answer {
                    Some((got, at, _)) if now.duration_since(*at) < STANDS_IN => {
                        Ok(late(got, &problem))
                    }
                    _ => Err(error),
                };
                slot.failed = Some((problem, Instant::now() + wait));
                answer
            }
        }
    }
}

fn late<T>(got: &Got<T>, problem: &Problem) -> Got<T> {
    Got {
        value: got.value.clone(),
        read_at: got.read_at,
        asked: got.asked,
        late: Some(problem.clone()),
    }
}

/// A failure that passes by itself, or nothing.
pub(crate) fn passing(error: &Error) -> Option<Problem> {
    let Error::Remote { code, message, .. } = error else {
        return None;
    };
    matches!(
        code.as_str(),
        "offline" | "rate_limited" | "timeout" | "github_error"
    )
    .then(|| Problem {
        code: code.clone(),
        message: message.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reads::gh::failure;
    use std::sync::atomic::{AtomicU32, Ordering};

    const NEW: Duration = Duration::from_secs(20);

    #[tokio::test(start_paused = true)]
    async fn an_answer_is_new_for_a_while_and_then_asked_again() {
        let kept = Kept::new();
        let reads = AtomicU32::new(0);
        let read = || async { Ok((reads.fetch_add(1, Ordering::SeqCst), NEW)) };
        assert_eq!(*kept.get("q", false, read).await.unwrap().value, 0);
        assert_eq!(*kept.get("q", false, read).await.unwrap().value, 0);
        assert_eq!(*kept.get("other", false, read).await.unwrap().value, 1);
        // Asked to be fresh: not twice in two seconds.
        assert_eq!(*kept.get("q", true, read).await.unwrap().value, 0);
        tokio::time::advance(Duration::from_secs(3)).await;
        assert_eq!(*kept.get("q", true, read).await.unwrap().value, 2);
        tokio::time::advance(NEW).await;
        assert_eq!(*kept.get("q", false, read).await.unwrap().value, 3);
        // Something was written.
        tokio::time::advance(Duration::from_millis(5)).await;
        kept.forget();
        assert_eq!(*kept.get("q", false, read).await.unwrap().value, 4);
    }

    /// A page hears of a change and asks to be sure, and GitHub takes two seconds
    /// for each answer: it is the one that brought the change.
    #[tokio::test(start_paused = true)]
    async fn an_answer_that_took_long_is_shared_when_it_has_just_come() {
        let kept = Kept::new();
        let reads = AtomicU32::new(0);
        let slow = || async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            Ok((reads.fetch_add(1, Ordering::SeqCst), NEW))
        };
        kept.get("q", true, slow).await.unwrap();
        tokio::time::advance(Duration::from_millis(300)).await;
        assert_eq!(*kept.get("q", true, slow).await.unwrap().value, 0);
        tokio::time::advance(Duration::from_secs(2)).await;
        assert_eq!(*kept.get("q", true, slow).await.unwrap().value, 1);
        // Something was written since.
        kept.forget();
        assert_eq!(*kept.get("q", true, slow).await.unwrap().value, 2);
    }

    /// GitHub had answered before the write, and the answer arrived after it.
    #[tokio::test(start_paused = true)]
    async fn an_answer_asked_for_before_a_write_is_not_new_after_it() {
        let kept = Arc::new(Kept::new());
        let reads = Arc::new(AtomicU32::new(0));
        let ask = |fresh| {
            let (kept, reads) = (kept.clone(), reads.clone());
            async move {
                let read = || async {
                    let n = reads.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    Ok((n, Duration::from_secs(600)))
                };
                *kept.get("q", fresh, read).await.unwrap().value
            }
        };
        let slow = tokio::spawn(ask(false));
        tokio::time::sleep(Duration::from_millis(500)).await;
        kept.forget();
        // The one that waits for it asked after the write.
        assert_eq!(ask(true).await, 1);
        assert_eq!(slow.await.unwrap(), 0);
        // Without a write, two that ask together still share one read.
        tokio::time::sleep(Duration::from_secs(700)).await;
        let (a, b) = tokio::join!(ask(true), ask(true));
        assert_eq!((a, b), (2, 2));
    }

    #[tokio::test(start_paused = true)]
    async fn an_old_answer_stands_in_and_says_so() {
        let kept = Kept::new();
        kept.get("q", false, || async { Ok((7, NEW)) })
            .await
            .unwrap();
        tokio::time::advance(NEW).await;
        let tries = AtomicU32::new(0);
        let down = || async {
            tries.fetch_add(1, Ordering::SeqCst);
            Err(failure("offline", "error connecting to api.github.com"))
        };
        let got = kept.get("q", false, down).await.unwrap();
        assert_eq!(
            (*got.value, got.late.unwrap().code.as_str()),
            (7, "offline")
        );
        // The next one does not try at once.
        kept.get("q", true, down).await.unwrap();
        assert_eq!(tries.load(Ordering::SeqCst), 1);
        tokio::time::advance(AFTER_FAILURE).await;
        kept.get("q", false, down).await.unwrap();
        assert_eq!(tries.load(Ordering::SeqCst), 2);
        // Signed out: the old list is not theirs to see any more.
        tokio::time::advance(AFTER_FAILURE).await;
        let out = || async { Err(failure("not_signed_in", "gh auth login")) };
        assert!(kept.get("q", false, out).await.is_err());
        assert!(kept.get("q", false, down).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn the_last_answer_says_how_old_it_is() {
        let kept = Kept::new();
        let read = || async { Ok((7, NEW)) };
        kept.get("q", false, read).await.unwrap();
        tokio::time::advance(NEW).await;
        let (old, age) = kept.last("q").await.unwrap();
        assert_eq!(age, NEW);
        let limit = failure("rate_limited", "x");
        let old = old.instead_of(&limit).unwrap();
        assert_eq!((*old.value, old.late.is_some()), (7, true));
        assert!(old.instead_of(&failure("not_found", "x")).is_none());
        assert!(kept.last("another").await.is_none());
        kept.forget();
        assert!(kept.last("q").await.is_none(), "it was written to");
        kept.get("q", false, read).await.unwrap();
        tokio::time::advance(STANDS_IN).await;
        assert!(kept.last("q").await.is_none(), "it is too old");
    }
}
