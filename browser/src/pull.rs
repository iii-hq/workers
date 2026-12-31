//! `browser::frame` as a pull: a viewer keeps a few calls waiting here, and
//! each is room for one picture.
//!
//! An observer of `browser::on-frame-event` gets every frame, and what its
//! network cannot take waits in the engine (up to 1,024 calls per observer,
//! `max_in_flight` or not), so the picture falls further behind each second.
//! A viewer that pulls (`viewer_id` with `wait_ms`) is never owed anything:
//! a picture goes out only when one of its calls waits for it, and while none
//! does the newest takes the place of the last.
//!
//! The state is the viewer's: it starts with its lease
//! (`Sessions::join_viewer`) and goes with it, when the viewer stops, its
//! lease lapses or the page closes; the calls still waiting are answered
//! then, at once.
//!
//! Everything here is behind one plain lock that is never held across an
//! await: the screencast pump hands its frame over and goes on.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::{Notify, oneshot};
use tokio::time::Instant;

use crate::pace::Pace;
use crate::session::LatestFrame;

/// Most a call may ask to wait (ms).
pub const MAX_WAIT_MS: u64 = 25_000;
/// Calls one viewer may have waiting. One more answers the oldest without a
/// picture: a viewer whose connection dropped left calls behind that nobody
/// hears.
pub const MAX_WAITING: usize = 4;
/// How long a call waits for its viewer's lease when it comes first: a viewer
/// sends its start and its first calls together.
const LEASE_GRACE: Duration = Duration::from_millis(1_500);
/// A picture handed out this long ago that the viewer still does not have
/// was lost with its connection: it may be handed out again.
const LOST_AFTER: Duration = Duration::from_secs(2);

/// The answer to a call.
#[derive(Debug, Clone)]
pub enum Answer {
    /// A picture this viewer was not given yet.
    Picture(LatestFrame),
    /// None came in time; the viewer asks again.
    Nothing,
    /// The viewer holds no lease (it stopped or lapsed, or the page closed):
    /// it starts again.
    Gone,
}

/// The viewers of one page that pull its pictures.
#[derive(Default)]
pub struct Pulls {
    inner: Mutex<Inner>,
    /// A viewer's moving pictures should go light (`Pulls::light`).
    pub slowed: Notify,
    /// A call began to wait: `wanted` may say otherwise.
    pub asked: Notify,
}

#[derive(Default)]
struct Inner {
    newest: Option<LatestFrame>,
    viewers: HashMap<String, Puller>,
    /// The page closed: nobody will join any more.
    closed: bool,
    tickets: u64,
}

#[derive(Default)]
struct Puller {
    /// It holds a lease.
    joined: bool,
    /// Its calls, oldest first.
    waiting: VecDeque<Waiting>,
    /// `frame_seq` of the last picture handed to it.
    handed: u64,
    handed_at: Option<Instant>,
    /// The newest picture it says it has (`since_frame`).
    seen: u64,
    pace: Pace,
}

struct Waiting {
    ticket: u64,
    answer: oneshot::Sender<Answer>,
}

impl Waiting {
    /// Whether its caller is still there.
    fn listens(&self) -> bool {
        !self.answer.is_closed()
    }
}

impl Pulls {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A viewer got its lease: its calls are answered from now on.
    pub fn join(&self, viewer_id: &str) {
        let mut inner = self.lock();
        inner
            .viewers
            .entry(viewer_id.to_string())
            .or_default()
            .joined = true;
        let now = Instant::now();
        inner.serve(viewer_id, now);
        inner.time_the_trip(viewer_id, now);
        self.asked.notify_one();
    }

    /// A viewer's lease ended. Its calls are answered `Gone` (their senders
    /// go with it).
    pub fn leave(&self, viewer_id: &str) {
        self.lock().viewers.remove(viewer_id);
    }

    /// A screencast is about to start: the last picture of the one before is
    /// not a first one for its viewers.
    pub fn forget(&self) {
        self.lock().newest = None;
    }

    /// The page closed.
    pub fn close(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        inner.viewers.clear();
        inner.newest = None;
    }

    /// Whether this viewer's network takes moving pictures only when they are
    /// light.
    pub fn light(&self, viewer_id: &str) -> bool {
        self.lock()
            .viewers
            .get(viewer_id)
            .is_some_and(|viewer| viewer.pace.light())
    }

    /// The page rests. True when a viewer of light pictures would now do with
    /// sharp ones again.
    pub fn rest(&self) -> bool {
        let now = Instant::now();
        let mut sharper = false;
        for viewer in self.lock().viewers.values_mut() {
            sharper |= viewer.pace.rest(now, viewer.waiting.len());
        }
        sharper
    }

    /// Whether a call waits for a picture.
    pub fn wanted(&self) -> bool {
        self.lock()
            .viewers
            .values()
            .any(|viewer| viewer.joined && viewer.waiting.iter().any(Waiting::listens))
    }

    /// The newest picture, for whoever has a call waiting.
    pub fn offer(&self, picture: &LatestFrame) {
        let mut inner = self.lock();
        // A capture and the screencast hand theirs over side by side.
        if inner.newest.as_ref().is_some_and(|n| n.seq > picture.seq) {
            return;
        }
        inner.newest = Some(picture.clone());
        let now = Instant::now();
        let ids: Vec<String> = inner
            .viewers
            .iter()
            .filter(|(_, viewer)| !viewer.waiting.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            inner.serve(&id, now);
        }
    }

    /// One call of `viewer_id`: a picture newer than `since` and than every
    /// one it was given, waiting up to `wait` for it. `issued` is the newest
    /// `frame_seq` of the tab: a `since` past it is from before the worker
    /// restarted, and says nothing.
    pub async fn pull(
        &self,
        viewer_id: &str,
        since: Option<u64>,
        issued: u64,
        wait: Duration,
    ) -> Answer {
        let asked = Instant::now();
        let (ticket, mut answer) = {
            let mut inner = self.lock();
            if inner.closed {
                return Answer::Gone;
            }
            let since = since.filter(|seq| *seq <= issued).unwrap_or(0);
            let (ticket, answer, slowed) = inner.ask(viewer_id, since, asked);
            if slowed {
                self.slowed.notify_one();
            }
            self.asked.notify_one();
            (ticket, answer)
        };
        let mut until = asked + wait.min(LEASE_GRACE);
        loop {
            match tokio::time::timeout_at(until, &mut answer).await {
                Ok(Ok(answer)) => return answer,
                // The viewer went, and its calls with it.
                Ok(Err(_)) => return Answer::Gone,
                Err(_) => {}
            }
            let mut inner = self.lock();
            // Answered between the clock and this lock.
            match answer.try_recv() {
                Ok(answer) => return answer,
                Err(oneshot::error::TryRecvError::Closed) => return Answer::Gone,
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
            let joined = inner
                .viewers
                .get(viewer_id)
                .is_some_and(|viewer| viewer.joined);
            if joined && until < asked + wait {
                until = asked + wait;
                continue;
            }
            inner.forget(viewer_id, ticket);
            if let Some(viewer) = inner.viewers.get_mut(viewer_id) {
                viewer.pace.sent_nothing(Instant::now());
            }
            return if joined {
                Answer::Nothing
            } else {
                Answer::Gone
            };
        }
    }

    /// Hand again what was lost on the way (see `LOST_AFTER`): on a page that
    /// does not repaint nothing else would bring it. Called by the reaper.
    pub fn resend_lost(&self) {
        let mut inner = self.lock();
        // Without a lease only a call that waits for one keeps a name here.
        inner
            .viewers
            .retain(|_, viewer| viewer.joined || viewer.waiting.iter().any(Waiting::listens));
        let now = Instant::now();
        let lost: Vec<String> = inner
            .viewers
            .iter_mut()
            .filter(|(_, viewer)| {
                !viewer.waiting.is_empty()
                    && viewer.seen < viewer.handed
                    && viewer.handed_at.is_some_and(|at| now - at >= LOST_AFTER)
            })
            .map(|(id, viewer)| {
                viewer.handed = viewer.seen;
                id.clone()
            })
            .collect();
        for id in lost {
            inner.serve(&id, now);
        }
    }
}

impl Inner {
    fn ask(
        &mut self,
        viewer_id: &str,
        since: u64,
        now: Instant,
    ) -> (u64, oneshot::Receiver<Answer>, bool) {
        self.tickets += 1;
        let ticket = self.tickets;
        let (answer, receiver) = oneshot::channel();
        let viewer = self.viewers.entry(viewer_id.to_string()).or_default();
        viewer.seen = viewer.seen.max(since);
        viewer.waiting.retain(Waiting::listens);
        viewer.waiting.push_back(Waiting { ticket, answer });
        let slowed = viewer.pace.back(now, since, viewer.waiting.len());
        if viewer.waiting.len() > MAX_WAITING
            && let Some(oldest) = viewer.waiting.pop_front()
        {
            let _ = oldest.answer.send(Answer::Nothing);
        }
        self.serve(viewer_id, now);
        self.time_the_trip(viewer_id, now);
        (ticket, receiver, slowed)
    }

    /// The newest picture to the oldest call of this viewer, if it is news to
    /// it. One picture, one call: the next waits for the next picture.
    fn serve(&mut self, viewer_id: &str, now: Instant) {
        let (Some(newest), Some(viewer)) = (&self.newest, self.viewers.get_mut(viewer_id)) else {
            return;
        };
        if !viewer.joined || newest.seq <= viewer.handed.max(viewer.seen) {
            return;
        }
        while let Some(call) = viewer.waiting.pop_front() {
            // A call nobody listens to any more takes nothing.
            if call.answer.send(Answer::Picture(newest.clone())).is_ok() {
                viewer.handed = newest.seq;
                viewer.handed_at = Some(now);
                viewer
                    .pace
                    .sent(now, newest.seq, newest.kb(), newest.density <= 1.0);
                return;
            }
        }
    }

    /// With two calls waiting and nothing to show, one goes back at once to
    /// measure the way there and back; the other is still there for the next
    /// picture.
    fn time_the_trip(&mut self, viewer_id: &str, now: Instant) {
        let Some(viewer) = self.viewers.get_mut(viewer_id) else {
            return;
        };
        if viewer.joined
            && viewer.waiting.len() >= 2
            && viewer.pace.wants_the_trip(now)
            && let Some(call) = viewer.waiting.pop_front()
            && call.answer.send(Answer::Nothing).is_ok()
        {
            viewer.pace.sent_nothing(now);
        }
    }

    fn forget(&mut self, viewer_id: &str, ticket: u64) {
        let Some(viewer) = self.viewers.get_mut(viewer_id) else {
            return;
        };
        viewer.waiting.retain(|call| call.ticket != ticket);
        if !viewer.joined && viewer.waiting.is_empty() {
            self.viewers.remove(viewer_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use chromiumoxide::cdp::browser_protocol::page;

    fn picture(seq: u64) -> LatestFrame {
        LatestFrame {
            frame: Arc::new(page::EventScreencastFrame {
                data: String::from("/9j/").into(),
                metadata: page::ScreencastFrameMetadata {
                    offset_top: 0.0,
                    page_scale_factor: 1.0,
                    device_width: 412.0,
                    device_height: 760.0,
                    scroll_offset_x: 0.0,
                    scroll_offset_y: 0.0,
                    timestamp: None,
                },
                session_id: 0,
            }),
            seq,
            timestamp: 0,
            density: 1.0,
            url: String::new(),
        }
    }

    const WAIT: Duration = Duration::from_secs(10);

    /// A call of `viewer` on its own task, waiting by the time this returns.
    async fn call(
        pulls: &Arc<Pulls>,
        viewer: &'static str,
        since: Option<u64>,
    ) -> tokio::task::JoinHandle<Answer> {
        let pulls = pulls.clone();
        let call = tokio::spawn(async move { pulls.pull(viewer, since, 1_000, WAIT).await });
        tokio::task::yield_now().await;
        call
    }

    async fn seq(call: tokio::task::JoinHandle<Answer>) -> u64 {
        match call.await.unwrap() {
            Answer::Picture(picture) => picture.seq,
            other => panic!("no picture: {other:?}"),
        }
    }

    /// Viewers whose way there and back is measured, so no call of the test is
    /// taken for that, each with the pictures 1 and 2.
    async fn joined(viewers: &[&'static str]) -> Arc<Pulls> {
        let pulls = Arc::new(Pulls::default());
        let mut calls = Vec::new();
        for viewer in viewers {
            pulls.join(viewer);
            let first = call(&pulls, viewer, None).await;
            calls.push(call(&pulls, viewer, None).await);
            assert!(matches!(first.await.unwrap(), Answer::Nothing));
            calls.push(call(&pulls, viewer, None).await);
        }
        pulls.offer(&picture(1));
        pulls.offer(&picture(2));
        for (at, call) in calls.into_iter().enumerate() {
            assert_eq!(seq(call).await, at as u64 % 2 + 1);
        }
        pulls
    }

    #[tokio::test(start_paused = true)]
    async fn a_caller_that_is_gone_wants_no_picture() {
        let pulls = joined(&["v"]).await;
        let call = call(&pulls, "v", Some(2)).await;
        assert!(pulls.wanted());
        call.abort();
        let _ = call.await;
        assert!(!pulls.wanted());
    }

    #[tokio::test(start_paused = true)]
    async fn calls_are_answered_in_their_order_each_with_a_picture_of_its_own() {
        let pulls = joined(&["a"]).await;
        let (first, second) = (
            call(&pulls, "a", Some(2)).await,
            call(&pulls, "a", Some(2)).await,
        );
        pulls.offer(&picture(3));
        pulls.offer(&picture(4));
        // Nobody waits for this one, and the next takes its place.
        pulls.offer(&picture(5));
        pulls.offer(&picture(6));
        assert_eq!(seq(first).await, 3);
        assert_eq!(seq(second).await, 4);
        assert_eq!(seq(call(&pulls, "a", Some(4)).await).await, 6);
        // The newest was handed out: the next call waits.
        let waits = call(&pulls, "a", Some(4)).await;
        assert!(!waits.is_finished());
        pulls.offer(&picture(7));
        assert_eq!(seq(waits).await, 7);
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_comes_back_without_a_picture_when_its_wait_is_over() {
        let pulls = joined(&["a"]).await;
        let asked = Instant::now();
        let answer = pulls.pull("a", Some(2), 2, WAIT).await;
        assert!(matches!(answer, Answer::Nothing), "{answer:?}");
        assert_eq!(asked.elapsed(), WAIT);
        // No wait: a look.
        let answer = pulls.pull("a", Some(2), 2, Duration::ZERO).await;
        assert!(matches!(answer, Answer::Nothing), "{answer:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_fifth_call_sends_the_oldest_home() {
        let pulls = joined(&["a"]).await;
        let mut calls = VecDeque::new();
        for _ in 0..MAX_WAITING + 1 {
            calls.push_back(call(&pulls, "a", Some(2)).await);
        }
        let oldest = calls.pop_front().unwrap();
        assert!(matches!(oldest.await.unwrap(), Answer::Nothing));
        pulls.offer(&picture(3));
        assert_eq!(seq(calls.pop_front().unwrap()).await, 3);
        assert!(calls.iter().all(|call| !call.is_finished()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_viewer_that_goes_gets_its_calls_back_at_once() {
        let pulls = joined(&["a", "b"]).await;
        let (a, b) = (
            call(&pulls, "a", Some(2)).await,
            call(&pulls, "b", Some(2)).await,
        );
        let now = Instant::now();
        pulls.leave("a");
        assert!(matches!(a.await.unwrap(), Answer::Gone));
        tokio::task::yield_now().await;
        assert!(!b.is_finished(), "the other viewer still waits");
        pulls.close();
        assert!(matches!(b.await.unwrap(), Answer::Gone));
        assert_eq!(now.elapsed(), Duration::ZERO);
        let late = pulls.pull("b", None, 9, WAIT).await;
        assert!(matches!(late, Answer::Gone));
        assert_eq!(now.elapsed(), Duration::ZERO, "a closed page keeps nobody");
    }

    /// The page went on while nobody watched.
    #[tokio::test(start_paused = true)]
    async fn a_new_screencast_owes_its_viewers_a_picture_of_its_own() {
        let pulls = joined(&["a"]).await;
        pulls.leave("a");
        pulls.forget();
        pulls.join("a");
        let first = call(&pulls, "a", None).await;
        assert!(matches!(first.await.unwrap(), Answer::Nothing), "the trip");
        let call = call(&pulls, "a", None).await;
        assert!(!call.is_finished(), "it got the last picture of before");
        pulls.offer(&picture(3));
        assert_eq!(seq(call).await, 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_viewer_holds_nothing_back_from_a_fast_one() {
        let pulls = joined(&["slow", "fast"]).await;
        let slow = call(&pulls, "slow", Some(2)).await;
        for n in 3..20 {
            let fast = call(&pulls, "fast", Some(n - 1)).await;
            pulls.offer(&picture(n));
            assert_eq!(seq(fast).await, n);
        }
        // It got the first it waited for, and then the newest.
        assert_eq!(seq(slow).await, 3);
        assert_eq!(seq(call(&pulls, "slow", Some(3)).await).await, 19);
    }

    #[tokio::test(start_paused = true)]
    async fn calls_wait_a_moment_for_their_viewers_lease() {
        let pulls = Arc::new(Pulls::default());
        pulls.offer(&picture(1));
        let early = call(&pulls, "a", None).await;
        assert!(!early.is_finished());
        pulls.join("a");
        assert_eq!(seq(early).await, 1);
        let asked = Instant::now();
        assert!(matches!(
            pulls.pull("nobody", None, 9, WAIT).await,
            Answer::Gone
        ));
        assert_eq!(asked.elapsed(), LEASE_GRACE);
        assert!(!pulls.lock().viewers.contains_key("nobody"));
        // One that went before that is let go of with the next look.
        let name = "gone before its lease";
        let gone = tokio::time::timeout(LEASE_GRACE / 2, pulls.pull(name, None, 9, WAIT));
        assert!(gone.await.is_err());
        assert!(pulls.lock().viewers.contains_key(name));
        pulls.resend_lost();
        assert!(!pulls.lock().viewers.contains_key(name));
    }

    /// The picture went out to a call whose connection had died; the viewer
    /// asks again on a new one, still with the picture before it.
    #[tokio::test(start_paused = true)]
    async fn a_picture_lost_on_its_way_is_handed_out_again() {
        let pulls = joined(&["a"]).await;
        let lost = call(&pulls, "a", Some(2)).await;
        pulls.offer(&picture(3));
        assert_eq!(seq(lost).await, 3);
        let again = call(&pulls, "a", Some(2)).await;
        pulls.resend_lost();
        tokio::task::yield_now().await;
        assert!(!again.is_finished(), "it may still be on its way");
        tokio::time::advance(LOST_AFTER).await;
        pulls.resend_lost();
        assert_eq!(seq(again).await, 3);
    }

    /// After a restart of the worker its count starts over; a viewer still
    /// asks for what is newer than the old one's.
    #[tokio::test(start_paused = true)]
    async fn a_since_the_worker_never_issued_says_nothing() {
        let pulls = Arc::new(Pulls::default());
        pulls.join("a");
        pulls.offer(&picture(1));
        let answer = pulls.pull("a", Some(4_000), 1, WAIT).await;
        assert!(matches!(answer, Answer::Picture(p) if p.seq == 1));
    }
}
