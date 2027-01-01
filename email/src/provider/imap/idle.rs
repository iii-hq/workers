//! Real-time IDLE listener. Server pushes `EXISTS` → we fetch the new UIDs
//! and dispatch via [`crate::events::dispatcher`]. NO polling here
//! ([`super::poll`] serves a server without IDLE): the timers are the RFC 2177
//! IDLE refresh (29 minutes without any response from the server, after which
//! the listener searches above its mark once, as after any wake), the backoff
//! between reads of a mark store that does not answer at a start, a start's
//! short wait for the observers the engine reports, and how long the server
//! may take to answer a command.
//!
//! Each start (first connect, reconnect, restart) resumes from the mark
//! [`super::resume`] stored for the folder, so mail that landed while the
//! listener was away is announced before it idles, up to
//! `limits.max_catch_up_messages` (none by default). Before every IDLE the
//! listener also looks above its mark once more: a server reports mail that
//! lands while the listener is busy fetching outside IDLE, where the next
//! wait does not see it. (A push that lands between that last search and the
//! IDLE command still waits for the next push or the refresh.)

use anyhow::{Result, anyhow};
use async_imap::extensions::idle::IdleResponse;
use std::fmt::Debug;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::timeout;

use super::fetch;
use super::lost_fetches::{LostFetches, MAX_LOST_FETCHES};
use super::resume::{self, Mark, MarkStore, Place, PrimeReason, Start, Stored};
use crate::events::Event;
use crate::events::dispatcher::{Delivery, EventDispatcher};

/// Waits before reading the mark store again when it did not answer, e.g.
/// while `state` is still starting next to this worker: about 24 s of
/// backoff over eight reads, plus up to the 5 s call timeout per read while
/// `state` hangs (about a minute in all). Listeners starting together share
/// one claim call, so that holds however many folders are watched.
const LOAD_RETRY_BACKOFF_MS: [u64; 7] = [250, 500, 1_000, 2_000, 4_000, 8_000, 8_000];

/// How long the server may take over a search, a fetch or a `NOOP` before the
/// session counts as gone: a message it never answers for would otherwise
/// stop the folder at every start.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

/// What a listener announces new mail to, and where it records how far it got.
pub struct Feed {
    pub dispatcher: Arc<dyn EventDispatcher>,
    pub marks: Arc<dyn MarkStore>,
    /// The folder, and the server and login it was read through this time.
    pub place: Place,
    /// Most UIDs announced by one catch-up at a start; older ones are passed
    /// over. Shared with the configuration, so a new limit applies at the
    /// next start.
    pub max_catch_up: Arc<AtomicUsize>,
    /// The messages whose fetch ended this listener's sessions, kept across
    /// its reconnects.
    pub lost_fetches: Arc<LostFetches>,
}

/// Announce what arrived since the stored mark, then park on IDLE until the
/// server pushes data or shuts down. Returns the underlying connection error
/// so the supervisor (`connection::run_until_shutdown`) can decide whether to
/// reconnect.
pub async fn run<T>(mut session: async_imap::Session<T>, feed: Feed) -> Result<()>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let mut high_water = resume_point(&mut session, &feed).await?;
    let (account, folder) = (&feed.place.account, &feed.place.folder);

    loop {
        announce_new(&mut session, &feed, &mut high_water).await?;

        let mut idle = session.idle();
        idle.init()
            .await
            .map_err(|e| anyhow!("idle init failed: {e}"))?;

        // RFC 2177: re-issue IDLE every < 30 min. Return value resolves the
        // INSTANT the server pushes data; the timeout only fires if the server
        // is silent.
        let outcome = {
            let (idle_wait, _interrupt) = idle.wait_with_timeout(Duration::from_secs(29 * 60));
            idle_wait.await
        };

        session = idle
            .done()
            .await
            .map_err(|e| anyhow!("idle done failed: {e}"))?;

        match outcome {
            // The new UIDs are fetched at the top of the loop.
            Ok(IdleResponse::NewData(_)) => {}
            Ok(IdleResponse::Timeout) => {
                // Server was silent for 29min — re-IDLE. Not a poll: the wait
                // would have returned earlier if anything arrived.
                tracing::info!(account = %account, folder = %folder, "imap IDLE: 29min refresh");
            }
            // The stream ended (the interrupt is kept until the wait ends): let
            // the supervisor reconnect.
            Ok(IdleResponse::ManualInterrupt) => {
                return Err(anyhow!("idle wait ended without a response"));
            }
            Err(e) => return Err(anyhow!("idle wait failed: {e}")),
        }
    }
}

/// Announces every UID above the mark, searching again after each batch until
/// none is left or none of a batch could be announced. The first search that
/// succeeds after a start is the catch-up: capped, and once the observers are
/// known. A search the server refuses is tried again at the next wake.
pub(super) async fn announce_new<T>(
    session: &mut async_imap::Session<T>,
    feed: &Feed,
    high_water: &mut HighWater,
) -> Result<()>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    loop {
        let before = high_water.uid;
        let found = timeout(ANSWER_TIMEOUT, fetch::uids_above(session, before))
            .await
            .map_err(|_| anyhow!("no answer to the search for new mail"))??;
        let Some(mut new_uids) = found else {
            tracing::warn!(
                account = %feed.place.account,
                folder = %feed.place.folder,
                high_water = before,
                "imap: the server refused the search for new mail; tried again at the \
                 next push, refresh or look"
            );
            return Ok(());
        };
        new_uids.retain(|uid| !high_water.arrived_unobserved(*uid));
        let passed_over = high_water.unobserved.iter().map(|(_, through)| *through);
        if let Some(through) = passed_over.max()
            && new_uids.is_empty()
            && high_water.uid < through
        {
            high_water.uid = through;
            high_water.save(feed).await;
        }
        let due = std::mem::replace(&mut high_water.due, Due::Nothing);
        match due {
            Due::Nothing => {}
            Due::Head(reason) => {
                high_water.uid = new_uids.last().copied().unwrap_or(0);
                high_water.start(feed, reason).await;
                continue;
            }
            Due::CatchUp { below } => {
                let live = new_uids.split_off(new_uids.partition_point(|uid| *uid < below));
                new_uids = capped(feed, high_water, new_uids).await;
                new_uids.extend(live);
                if !new_uids.is_empty() {
                    feed.dispatcher.observers_known().await;
                }
            }
        }
        if !new_uids.is_empty() {
            tracing::info!(
                account = %feed.place.account,
                folder = %feed.place.folder,
                new_uid_count = new_uids.len(),
                high_water = before,
                "imap: new uids fetched"
            );
            announce(session, feed, new_uids, high_water).await?;
        }
        if due == Due::Nothing && high_water.uid == before {
            return Ok(());
        }
    }
}

/// Where the listener starts: the stored mark when it still applies, with
/// what is above it due as a catch-up, else `UIDNEXT - 1`.
pub(super) async fn resume_point<T>(
    session: &mut async_imap::Session<T>,
    feed: &Feed,
) -> Result<HighWater>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let (account, folder) = (&feed.place.account, &feed.place.folder);
    let mailbox = session
        .select(folder)
        .await
        .map_err(|e| anyhow!("imap SELECT for uidnext failed: {e}"))?;
    // Without UIDNEXT everything may be older than this start.
    let uid_next = mailbox.uid_next.unwrap_or(u32::MAX);
    // Without UIDVALIDITY no stored mark applies: start from UIDNEXT - 1.
    let mut stored = Stored::Nothing;
    if let Some(uid_validity) = mailbox.uid_validity {
        stored = feed.marks.load(&feed.place, uid_validity).await;
        for backoff_ms in LOAD_RETRY_BACKOFF_MS {
            if stored != Stored::Unreadable {
                break;
            }
            tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
            stored = feed.marks.load(&feed.place, uid_validity).await;
        }
    }
    let mut high_water = HighWater {
        uid_validity: mailbox.uid_validity,
        uid: 0,
        due: Due::Nothing,
        unobserved: Vec::new(),
        waits_for_observer: false,
    };

    match resume::start(stored, mailbox.uid_validity, uid_next) {
        // The first search says which UID is the highest.
        Start::Prime(_, reason) if mailbox.uid_next.is_none() => {
            high_water.due = Due::Head(reason);
        }
        Start::Prime(uid, reason) => {
            high_water.uid = uid;
            high_water.start(feed, reason).await;
        }
        Start::Resume(after) => {
            tracing::info!(
                account = %account,
                folder = %folder,
                high_water = after,
                "imap: resuming from the stored mark"
            );
            high_water.uid = after;
            high_water.due = Due::CatchUp { below: uid_next };
        }
    }
    Ok(high_water)
}

/// At most `max_catch_up` of `uids` (sorted, oldest first): the newest. The
/// older ones are passed over: the mark moves past them, they are logged as a
/// range, and `email::list` still reads them.
async fn capped(feed: &Feed, high_water: &mut HighWater, uids: Vec<u32>) -> Vec<u32> {
    let max_catch_up = feed.max_catch_up.load(Ordering::Relaxed);
    let skipped_from = uids.first().copied();
    let caught = resume::catch_up(uids, max_catch_up);
    if let Some(through) = caught.skipped_through {
        if max_catch_up == 0 {
            tracing::info!(
                account = %feed.place.account,
                folder = %feed.place.folder,
                skipped = caught.skipped,
                "imap: catch-up is off (limits.max_catch_up_messages: 0); \
                 mail that arrived while away is not announced"
            );
        } else {
            tracing::warn!(
                account = %feed.place.account,
                folder = %feed.place.folder,
                skipped = caught.skipped,
                skipped_from,
                skipped_through = through,
                announced = caught.announce.len(),
                max_catch_up,
                "imap: more mail arrived while away than \
                 limits.max_catch_up_messages; older messages are not announced"
            );
        }
        high_water.uid = through;
        high_water.save(feed).await;
    }
    caught.announce
}

/// What the first search that succeeds after a start is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Due {
    /// Nothing special: it finds live mail.
    Nothing,
    /// The highest UID in the folder, to start from: `SELECT` left out
    /// `UIDNEXT`.
    Head(PrimeReason),
    /// The mail that arrived while the listener was away: the UIDs under this
    /// one. Those from it on arrived since.
    CatchUp { below: u32 },
}

/// The highest UID announced, and the `UIDVALIDITY` it belongs to.
pub(super) struct HighWater {
    pub(super) uid_validity: Option<u32>,
    pub(super) uid: u32,
    due: Due,
    /// The UIDs above the first and up to the second of each pair arrived
    /// while nothing observed: passed over ([`super::poll`]).
    pub(super) unobserved: Vec<(u32, u32)>,
    /// Whether a message that finds no observer stays above the mark, to be
    /// announced once something observes again, instead of being passed over.
    pub(super) waits_for_observer: bool,
}

impl HighWater {
    /// The mail above the mark is live: no catch-up is due for it.
    pub(super) fn nothing_missed(&mut self) {
        if self.owes_catch_up() {
            self.due = Due::Nothing;
        }
    }

    /// Whether the catch-up of a start has not run yet.
    pub(super) fn owes_catch_up(&self) -> bool {
        matches!(self.due, Due::CatchUp { .. })
    }

    fn arrived_unobserved(&self, uid: u32) -> bool {
        let mut times = self.unobserved.iter();
        times.any(|(after, through)| uid > *after && uid <= *through)
    }

    /// The mark to keep; none without UIDVALIDITY, since it could not be
    /// checked on the next start.
    fn mark(&self) -> Option<Mark> {
        self.uid_validity.map(|uid_validity| Mark {
            uid_validity,
            uid: self.uid,
        })
    }

    async fn save(&self, feed: &Feed) {
        if let Some(mark) = self.mark() {
            feed.marks.save(&feed.place, mark).await;
        }
    }

    /// Starts here instead of at a stored mark. Stored now, so a restart
    /// before the first new message still resumes from here.
    async fn start(&self, feed: &Feed, reason: PrimeReason) {
        tracing::info!(
            account = %feed.place.account,
            folder = %feed.place.folder,
            high_water = self.uid,
            ?reason,
            "imap: starting from the newest message"
        );
        if reason != PrimeReason::StoreUnavailable {
            self.save(feed).await;
        } else if let Some(mark) = self.mark() {
            // Not over a mark `state` could not return: kept in memory, so a
            // reconnect resumes from here.
            feed.marks.remember(&feed.place, mark).await;
        }
    }
}

/// Whether the connection still answers; an error when it is gone. A `NOOP`
/// the server refuses is an answer too. (`Session::noop` takes a stream that
/// just ended, as when the server closes it cleanly, for success.)
pub(crate) async fn still_there<T>(session: &mut async_imap::Session<T>) -> Result<()>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    use async_imap::error::Error::{Bad, No};
    match timeout(ANSWER_TIMEOUT, session.run_command_and_check_ok("NOOP")).await {
        Ok(Ok(()) | Err(No(_) | Bad(_))) => Ok(()),
        Ok(Err(e)) => Err(anyhow!("{e}")),
        Err(_) => Err(anyhow!("no answer")),
    }
}

/// Announces `uids` in order, moving and saving the mark after each call:
/// with catch-up on, a crash in between announces that message again on
/// restart. Stops at the first one nothing observes when `high_water` waits
/// for an observer.
async fn announce<T>(
    session: &mut async_imap::Session<T>,
    feed: &Feed,
    uids: Vec<u32>,
    high_water: &mut HighWater,
) -> Result<()>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let (account, folder) = (&feed.place.account, &feed.place.folder);
    for uid in uids {
        if feed
            .lost_fetches
            .given_up(&feed.place, high_water.uid_validity, uid)
        {
            // Resuming at it once more would end this session too, and nothing
            // after it would ever be announced.
            tracing::warn!(
                account = %account,
                folder = %folder,
                uid,
                sessions = MAX_LOST_FETCHES,
                "imap: fetching this message ended every session that tried; \
                 passed over, email::on-new-mail is not called for it"
            );
            if uid > high_water.uid {
                high_water.uid = uid;
                high_water.save(feed).await;
            }
            continue;
        }
        let answer = timeout(ANSWER_TIMEOUT, fetch::fetched_headers(session, uid)).await;
        let fetched = match answer {
            Ok(Ok(Some(summary))) => Ok(summary),
            Ok(Ok(None)) => Err(anyhow!("the server sent no headers for uid {uid}")),
            Ok(Err(e)) => Err(e),
            // What the session answers next may still belong to this fetch.
            Err(_) => {
                feed.lost_fetches
                    .lost(&feed.place, high_water.uid_validity, uid);
                return Err(anyhow!("no answer to the fetch of uid {uid}"));
            }
        };
        match fetched {
            Ok(summary) => {
                feed.lost_fetches.fetched();
                tracing::info!(
                    account = %account,
                    folder = %folder,
                    uid,
                    "imap: new message; dispatching email::on-new-mail"
                );
                // Not at info: a catch-up may find many, observed or not.
                tracing::debug!(
                    account = %account,
                    folder = %folder,
                    uid,
                    from = summary.from.as_deref().unwrap_or(""),
                    subject = summary.subject.as_deref().unwrap_or(""),
                    "imap: new message's sender and subject"
                );
                let delivery = feed
                    .dispatcher
                    .dispatch(Event {
                        account: account.clone(),
                        folder: folder.clone(),
                        uid,
                        uid_validity: high_water.uid_validity,
                        message_id: summary.message_id,
                        from: summary.from,
                        subject: summary.subject,
                        snippet: summary.snippet,
                        ts: summary.ts,
                    })
                    .await;
                if delivery == Delivery::Unobserved && high_water.waits_for_observer {
                    // The observer left since the pass began.
                    return Ok(());
                }
                if delivery != Delivery::Sent {
                    // Nothing observes, or the call failed: passed over, as
                    // live mail always was; it must not hold up the folder.
                    tracing::info!(
                        account = %account,
                        folder = %folder,
                        uid,
                        ?delivery,
                        "imap: email::on-new-mail not delivered; passed over"
                    );
                }
                if uid > high_water.uid {
                    high_water.uid = uid;
                    high_water.save(feed).await;
                }
            }
            Err(e) => {
                // A fetch that failed because the connection is gone: reconnect
                // instead of failing every message after it. The next session
                // resumes at this message, so it is counted.
                if let Err(gone) = still_there(session).await {
                    feed.lost_fetches
                        .lost(&feed.place, high_water.uid_validity, uid);
                    return Err(anyhow!(
                        "connection lost while fetching uid {uid}: {e}; NOOP: {gone}"
                    ));
                }
                tracing::warn!(
                    account = %account,
                    folder = %folder,
                    uid,
                    error = %e,
                    "header fetch failed; retried on the next pass unless a later message is announced first"
                );
            }
        }
    }
    Ok(())
}
