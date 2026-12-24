//! The listener for a server without `IDLE`: looks for new mail on an
//! interval (`limits.poll_interval_ms`), only while something observes
//! `email::on-new-mail`. It resumes, announces and keeps its mark as
//! [`super::idle`] does.
//!
//! It looks every second, in this process's memory, whether something still
//! observes. When the observer leaves, also in the middle of a look, it notes
//! the folder's newest message, then asks the server nothing. Once something
//! observes again, the mail up to that message is announced, since it arrived
//! while observed, and the mail of the time in between is passed over, as it is
//! with `IDLE`.
//!
//! What a look finds is this server's live mail, also over a new connection:
//! the server may have ended the silent one. Only a look that comes much too
//! late ([`MAX_LATE`]), also because the machine slept, the first one of the
//! listener and the first one of another mailbox are a catch-up
//! (`limits.max_catch_up_messages`, off by default).

use anyhow::{Result, anyhow};
use std::fmt::Debug;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;

use super::fetch;
use super::idle::{self, Feed, HighWater};
use super::resume::Place;

/// How often the listener looks whether something observes. It reads this
/// process's memory only.
const OBSERVED_CHECK: Duration = Duration::from_secs(1);

/// Longest the server may take over a `SELECT` or the search for the newest
/// message. The steps of a look have limits of their own, and none for the
/// whole: cut off between a call and its mark, it would announce that message
/// again.
const PASS_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// How late a look may come and still find live mail. It covers a silent
/// connection that turns out dead (two minutes without an answer) and a message
/// that ends three sessions in a row the same way.
const MAX_LATE: Duration = Duration::from_secs(10 * 60);

/// How soon the server has to show that it is there when an observer leaves or
/// is back: what arrives until then counts as arrived before that. Also how
/// long after an observer came back a new session can still tell when it did.
const PROMPT: Duration = Duration::from_secs(10);

/// A moment on the clock that stands still while the machine sleeps, and on
/// the one that does not.
type Moment = (Instant, SystemTime);

/// What the supervisor keeps of a listener across its sessions.
#[derive(Debug)]
pub struct Seen {
    wall_clock: fn() -> SystemTime,
    /// The mailbox and folder the rest is about.
    place: Option<Place>,
    /// When the listener last had nothing to do but wait, for the next look or
    /// for an observer; `None` until its first catch-up is over.
    on_time: Option<Moment>,
    /// The `UIDVALIDITY` the UIDs below belong to.
    uid_validity: Option<u32>,
    /// The folder's newest message when the observer left; `None` while
    /// something observes.
    left_at: Option<u32>,
    /// The times in which nothing observed, until the mark is past them: the
    /// folder's newest message at the start and at the end of each.
    unobserved: Vec<(u32, u32)>,
}

impl Default for Seen {
    fn default() -> Self {
        Self::by(SystemTime::now)
    }
}

impl Seen {
    /// Nothing seen yet; `wall_clock` tells the time.
    pub fn by(wall_clock: fn() -> SystemTime) -> Self {
        Self {
            wall_clock,
            place: None,
            on_time: None,
            uid_validity: None,
            left_at: None,
            unobserved: Vec::new(),
        }
    }

    fn now(&self) -> Moment {
        (Instant::now(), (self.wall_clock)())
    }

    /// How long ago `then` was, the time the machine slept included. A wall
    /// clock that was set back says nothing.
    fn age(&self, then: Moment) -> Duration {
        let by_the_wall = (self.wall_clock)().duration_since(then.1);
        then.0.elapsed().max(by_the_wall.unwrap_or_default())
    }

    /// The listener waits. Not while a catch-up is due: what that is about
    /// would be live mail to the next session.
    fn waits(&mut self, high_water: &HighWater) {
        if !high_water.owes_catch_up() {
            self.on_time = Some(self.now());
        }
    }
}

/// Announces what arrived since the stored mark, then looks again on the
/// interval. Returns the connection's error, for the supervisor to reconnect.
pub async fn run<T>(
    mut session: async_imap::Session<T>,
    feed: Feed,
    interval_ms: &AtomicU64,
    seen: &mut Seen,
) -> Result<()>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    if seen.place.as_ref() != Some(&feed.place) {
        *seen = Seen {
            place: Some(feed.place.clone()),
            ..Seen::by(seen.wall_clock)
        };
    }
    let mut high_water = in_time(idle::resume_point(&mut session, &feed)).await?;
    let age = seen.on_time.map(|at| seen.age(at));
    // An observer is back, but since when? The server was away or silent, and
    // mail may have arrived for it. With the catch-up on, that decides about
    // everything since the last observer left. With it off, it would drop the
    // mail that waits as well, so only what arrived since is passed over.
    let mut undated = seen.left_at.is_some()
        && feed.dispatcher.observed()
        && age.is_some_and(|age| age > PROMPT)
        && feed.max_catch_up.load(Ordering::Relaxed) > 0;
    match age {
        Some(age) if age <= MAX_LATE && !undated => high_water.nothing_missed(),
        Some(_) => {}
        None => {
            // Before asking who observes: right after a start the engine may
            // not have reported the observers yet.
            idle::announce_new(&mut session, &feed, &mut high_water).await?;
            seen.waits(&high_water);
        }
    }
    high_water.waits_for_observer = true;
    // UIDs name nothing in a folder that was renumbered. A connection that ends
    // at `SELECT` reports no `UIDVALIDITY`, which says nothing about them.
    if high_water.uid_validity.is_some() && high_water.uid_validity != seen.uid_validity {
        seen.uid_validity = high_water.uid_validity;
        seen.left_at = None;
        seen.unobserved.clear();
    }
    loop {
        if !feed.dispatcher.observed() {
            if seen.left_at.is_none() {
                seen.left_at = Some(in_time(newest(&mut session, &high_water)).await?);
            }
            seen.waits(&high_water);
            tokio::time::sleep(OBSERVED_CHECK).await;
            continue;
        }
        if !undated && let Some(after) = seen.left_at {
            let through = in_time(newest(&mut session, &high_water)).await?;
            if through > after {
                tracing::info!(
                    account = %feed.place.account,
                    folder = %feed.place.folder,
                    after,
                    through,
                    "imap: mail that arrived while nothing observed email::on-new-mail \
                     is passed over"
                );
            }
            seen.unobserved.push((after, through));
            seen.left_at = None;
        }
        high_water.unobserved.clone_from(&seen.unobserved);
        // Some servers search the folder as they last reported it.
        idle::still_there(&mut session).await?;
        let before = high_water.uid;
        let ended = idle::announce_new(&mut session, &feed, &mut high_water).await;
        if ended.is_ok() || high_water.uid > before {
            seen.waits(&high_water);
            if undated && !high_water.owes_catch_up() {
                seen.left_at = None;
                undated = false;
            }
        }
        ended?;
        seen.unobserved
            .retain(|(_, through)| *through > high_water.uid);
        // Read anew each time: a shorter interval applies to this wait too.
        let looked = Instant::now();
        while feed.dispatcher.observed()
            && looked.elapsed() < Duration::from_millis(interval_ms.load(Ordering::Relaxed))
        {
            let before = seen.now();
            tokio::time::sleep(OBSERVED_CHECK).await;
            if seen.age(before) > MAX_LATE {
                // The next session starts from the time before that.
                return Err(anyhow!("did not run for a while: the machine slept"));
            }
            seen.waits(&high_water);
        }
    }
}

/// The newest UID in the folder; the listener's own position when there is no
/// newer one, or when the server refuses the search.
async fn newest<T>(session: &mut async_imap::Session<T>, high_water: &HighWater) -> Result<u32>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    // Some servers search the folder as they last reported it. A connection
    // that was silent for hours may be gone without a word.
    tokio::time::timeout(PROMPT, idle::still_there(session))
        .await
        .map_err(|_| anyhow!("the server did not answer promptly"))??;
    let above = fetch::uids_above(session, high_water.uid).await?;
    Ok(above
        .and_then(|uids| uids.last().copied())
        .unwrap_or(high_water.uid))
}

async fn in_time<R>(pass: impl Future<Output = Result<R>>) -> Result<R> {
    tokio::time::timeout(PASS_TIMEOUT, pass)
        .await
        .unwrap_or_else(|_| Err(anyhow!("the server did not answer in time")))
}
