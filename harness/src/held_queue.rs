//! Held messages: what a person queued and nobody reads until they say so.
//!
//! A message queued behind a running turn was written for that moment. When
//! the harness starts again, minutes or days may have passed, so a message
//! whose send asked for it (`options.hold_on_restart`) is held instead of
//! sent: it keeps its place in the queue ([`QueuedMessage::held`]) and no turn
//! takes it in. A turn the restart cut goes on by itself, and the held ones
//! still wait after it. With the setting `queue.go_on_after_restart` they go on by
//! themselves ([`after_restart`]).
//!
//! A Stop holds them the same way, whoever asks for it: a person in the console
//! ([`crate::functions::stop_and_hold`]), `harness::stop`, or a parent that stops its
//! sub-agent ([`hold_at_end`]). In a session another harness runs, that goes for all
//! that waits ([`hold_all`]).
//!
//! Words said aloud that can be given back are, and never held: a "yes, go ahead" was
//! about that moment, and must not go out with what the person writes later.
//!
//! At a usage limit the whole queue waits along with its session
//! ([`crate::limit_wait`]) and goes on with it.
//!
//! Two things release the others: [`resume`] (`harness::resume_queued`, a client's
//! Resume button; `harness::send_queued` does it for one), and the person's next
//! message. An agent's message, a
//! notification or the answer to a card leaves them held, also an answer that a
//! client sends as a message (one `Header: answer` line per question).
//!
//! Not to be confused with the `held_message` card of `harness::ask::open`: a
//! message another session sent, which waits for the person's approval.
//!
//! Holding is asked for per send because only a client that shows held
//! messages can release them.
//!
//! What a send calls here hands out a box made in its own frame. A send runs deep
//! in a turn's stack, and a debug build makes room in the caller's frame for a
//! future it only boxes, also when nothing is held.

pub mod after_restart;

use futures_util::future::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn;
use crate::functions::send::{DeliveryChannel, Opening, TurnLineage, seed_new};
use crate::side_chat::voice;
use crate::state::{QueuedMessage, list_all_queued, list_queued, swap_queued};
use crate::types::message::AgentMessage;
use crate::types::turn::{TurnRecord, TurnStatus};

/// How often the queue is read again for a message that was edited or moved while it was
/// held or released.
const TRIES: usize = 3;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ResumeQueuedRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ResumeQueuedResponse {
    /// How many held messages were released; 0 when none was held, or when a Stop came
    /// after the request.
    pub resumed: usize,
}

/// Why a message is held ([`QueuedMessage::held_for`]). It decides who releases
/// it ([`Release`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HeldFor {
    /// The harness, or the worker of the chat's agent, started again.
    Restart,
    /// As `Restart`, and the setting lets it go on by itself ([`after_restart`]), once the
    /// agent is there. Stored and told as `restart` with `goes_on` ([`stored`]).
    #[serde(skip)]
    GoesOn,
    /// The person stopped the session.
    Stop,
    /// The answer before it ended at a usage limit: it goes on by itself once
    /// the session has.
    Limit,
    /// The person sent it into a running turn, and the agent did not say whether it took
    /// it. Only they can tell, so only their Resume sends it again.
    Unconfirmed,
    /// The person has it open to edit ([`crate::functions::hold_queued`]). It goes on where
    /// it was once they are done. A Stop and a restart meanwhile replace this.
    Edit,
}

/// Who lets held messages go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Release<'a> {
    /// The person's next message, or `harness::resume` of a chat that waits for its
    /// limit. What waits for that stays: one more try does not lift it.
    Message,
    /// The person's Resume of the queue: all of them.
    Resume,
    /// `harness::resume`, the person's Resume of a chat: its turn goes on, and what waited
    /// behind it. Not what the agent may have already, which that says nothing about.
    GoOn,
    /// An answer got through again after a usage limit: what waited for that.
    Limit,
    /// [`after_restart`]: what waited for that.
    AfterRestart,
    /// The person's "Send now" ([`crate::functions::send_queued`]): the message with this
    /// entry id, also when it waits for the turn to end.
    One(&'a str),
    /// The person is done editing the message with this entry id.
    Edited(&'a str),
}

/// Whether `row` keeps what stands alone behind it waiting. Not one the agent may have: it
/// waits for nobody but the person, and the chat goes on past it.
pub(crate) fn holds_up(row: &QueuedMessage) -> bool {
    row.held && row.held_for != Some(HeldFor::Unconfirmed)
}

impl Release<'_> {
    /// Whether somebody just asked for it, and is there for the answer.
    pub(crate) fn is_a_persons(self) -> bool {
        !matches!(self, Self::Limit | Self::AfterRestart)
    }

    fn takes(self, row: &QueuedMessage) -> bool {
        if let Self::One(entry_id) = self {
            return row.entry_id == entry_id && (row.held || row.after_turn);
        }
        let for_limit = row.held_for == Some(HeldFor::Limit);
        let unconfirmed = row.held_for == Some(HeldFor::Unconfirmed);
        let edited = row.held_for == Some(HeldFor::Edit);
        row.held
            && match self {
                // Not while somebody has it open, who may have come only now.
                Self::Edited(entry_id) => {
                    edited && row.entry_id == entry_id && row.editors.is_empty()
                }
                Self::Message => !for_limit && !unconfirmed && !edited,
                Self::Resume => true,
                Self::GoOn => !unconfirmed,
                Self::Limit => for_limit,
                Self::AfterRestart => row.held_for == Some(HeldFor::GoesOn),
                Self::One(_) => false,
            }
    }
}

/// Hold what waits from the last run. Runs before `harness::turn` is
/// registered: that is what lets a restored step run and read the queue.
/// Answers the rows it held, for [`announce`].
pub async fn hold_at_boot(deps: &Deps) -> Result<Vec<QueuedMessage>, HarnessError> {
    crate::needs_you::at_boot("hold the queued messages", || async {
        let timeout = deps.cfg().await.session_timeout_ms;
        let mut rows = list_all_queued(&deps.iii, timeout).await?;
        rows.retain(|row| row.hold_on_restart);
        after_restart::hold_at_boot(deps, rows).await
    })
    .await
}

/// Hold what waited in `session_id` when it was stopped at `asked_at`
/// ([`crate::functions::stop_and_hold`]). What a person wrote after that is not what
/// they stopped.
pub(crate) async fn hold_session(
    deps: &Deps,
    session_id: &str,
    asked_at: i64,
) -> Result<(), HarnessError> {
    hold_those(deps, session_id, HeldFor::Stop, |row, now| {
        row.hold_on_restart && came_before(row, asked_at, now)
    })
    .await
}

/// Hold all that waited in `session_id` then, whoever sent it: a turn another harness
/// runs was stopped at `asked_at`, and its end would start the next message. Left in the transcript
/// unanswered, as in an iii chat, its agent would never read it. The person's next
/// message takes it along. What its own worker sent goes on ([`ext_turn::is_own_workers`]).
pub(crate) async fn hold_all(
    deps: &Deps,
    session_id: &str,
    asked_at: i64,
) -> Result<(), HarnessError> {
    hold_those(deps, session_id, HeldFor::Stop, |row, now| {
        !ext_turn::is_own_workers(row) && came_before(row, asked_at, now)
    })
    .await
}

/// Hold what stands alone in a chat of iii's own that was stopped at `asked_at`, whoever
/// sent it, and all that waits behind it ([`crate::stands_alone`]): in the transcript it
/// would mean nothing.
pub(crate) async fn hold_alone(
    deps: &Deps,
    session_id: &str,
    asked_at: i64,
) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = list_queued(&deps.iii, session_id, timeout).await?;
    let now = deps.cancels.tick(None);
    let alone = |row: &&QueuedMessage| row.alone.is_some() && came_before(row, asked_at, now);
    let Some(first) = rows.iter().find(alone) else {
        return Ok(());
    };
    // The person wrote since: that goes on, and the rest along with it, in its order.
    let since = |row: &QueuedMessage| {
        !row.held && row.written_at.is_some() && !came_before(row, asked_at, now)
    };
    if rows.iter().any(since) {
        return Ok(());
    }
    hold_those(deps, session_id, HeldFor::Stop, |row, now| {
        is_from(row, first) && came_before(row, asked_at, now)
    })
    .await
}

/// Hold `first` and all that waits behind it.
pub(crate) async fn hold_from(deps: &Deps, first: &QueuedMessage) -> Result<(), HarnessError> {
    hold_those(deps, &first.session_id, HeldFor::Stop, |row, _| {
        is_from(row, first)
    })
    .await
}

/// Whether `row` is `first` or stands behind it.
fn is_from(row: &QueuedMessage, first: &QueuedMessage) -> bool {
    (row.queued_at, &row.id) >= (first.queued_at, &first.id)
}

/// A stopped turn ends: hold what waited at the stop, whoever asked for it, before the
/// turn writes the queue into the transcript. Not when the person wrote since: the
/// next turn answers that, and the rest along with it.
pub(crate) fn hold_at_end<'a>(deps: &'a Deps, record: &'a TurnRecord) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        // A turn that fails before it sees the stop has not noted it.
        let asked_at = record
            .stopped_at
            .max(deps.cancels.stopped_at(&record.turn_id));
        let Some(asked_at) = asked_at.filter(|at| !record.written_since(*at)) else {
            return;
        };
        if let Err(error) = hold_session(deps, &record.session_id, asked_at).await {
            tracing::warn!(session_id = %record.session_id, %error, "could not hold the queue of a stopped turn");
        }
    })
}

/// The session waits for its usage limit, and all of its queue with it, whoever sent
/// it. Not what its own worker sent (as in [`hold_all`]), what no model reads, nor words
/// said aloud: those want their answer now or never. Takes no session lock.
pub(crate) async fn hold_for_limit(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    hold_those(deps, session_id, HeldFor::Limit, |row, _| {
        !ext_turn::is_own_workers(row)
            && row.voice.is_none()
            && !matches!(row.message, AgentMessage::Custom(_))
    })
    .await
}

/// An answer got through again: what waited for the limit goes on as any queued
/// message, for the caller's turn or the next one to read.
pub(crate) async fn release_after_limit(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let at = deps.cancels.tick(None);
    release(deps, session_id, Release::Limit, at)
        .await
        .map(|_| ())
}

/// The message `entry_id` alone, held for a limit just when it was sent, goes on.
/// False while it stays held: somebody paused it meanwhile.
pub(crate) async fn let_go(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
) -> Result<bool, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    // Again for one that was edited or moved in between.
    for _ in 0..TRIES {
        let rows = list_queued(&deps.iii, session_id, timeout).await?;
        let own = rows.into_iter().find(|row| row.entry_id == entry_id);
        let Some(row) = own.filter(|row| row.held) else {
            return Ok(true);
        };
        if row.held_for != Some(HeldFor::Limit) {
            return Ok(false);
        }
        let next = QueuedMessage {
            held: false,
            ..row.clone()
        };
        if swap_queued(&deps.iii, &row, Some(&next), timeout).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Take the message `entry_id` out, whatever became of its hold. False when it is
/// gone already: a turn has read it.
pub(crate) fn take_back<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    entry_id: &'a str,
) -> BoxFuture<'a, Result<bool, HarnessError>> {
    Box::pin(async move {
        let timeout = deps.cfg().await.session_timeout_ms;
        // Again for one that was held or moved in between.
        for _ in 0..TRIES {
            let rows = list_queued(&deps.iii, session_id, timeout).await?;
            let Some(row) = rows.into_iter().find(|row| row.entry_id == entry_id) else {
                return Ok(false);
            };
            if swap_queued(&deps.iii, &row, None, timeout).await? {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// Where a person's message belongs that had to queue at a usage limit: ahead of what
/// waits for the limit, behind what they wrote that way before. `None` when nothing does.
pub(crate) fn ahead_of_the_limit<'a>(
    deps: &'a Deps,
    session_id: &'a str,
) -> BoxFuture<'a, Result<Option<i64>, HarnessError>> {
    Box::pin(async move {
        let timeout = deps.cfg().await.session_timeout_ms;
        let mut rows = list_queued(&deps.iii, session_id, timeout).await?;
        rows.retain(|row| row.held && row.held_for == Some(HeldFor::Limit));
        // One that was put ahead has a place from before it was written.
        let put_ahead = |row: &&QueuedMessage| row.written_at > Some(row.queued_at);
        // They stand first: further down, a release or a move left the same mark.
        let last = rows
            .iter()
            .take_while(put_ahead)
            .last()
            .map(|row| row.queued_at + 1);
        // Room for the next ones.
        Ok(last.or_else(|| rows.first().map(|row| row.queued_at - 1000)))
    })
}

/// The person ended a wait at a usage limit without going on, as with a fresh session:
/// what was held for it stays held as after a Stop, so nothing starts by itself. Takes
/// no session lock, so the caller can hold it.
pub async fn keep_after_limit(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    hold_those(deps, session_id, HeldFor::Stop, |row, _| {
        row.held && row.held_for == Some(HeldFor::Limit)
    })
    .await
}

/// [`keep_after_limit`] where nobody waits for the limit any more: also what the person has
/// open to edit, which would start into it once they are done.
pub(crate) async fn keep_after_wait(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    hold_those(deps, session_id, HeldFor::Stop, |row, _| {
        row.held && matches!(row.held_for, Some(HeldFor::Limit | HeldFor::Edit))
    })
    .await
}

/// Nothing says when a notification came: it counts as before. So does a message with
/// a stamp that the clock has not reached `now`, after the queue was read: it is from
/// before a restart that set the clock back.
fn came_before(row: &QueuedMessage, asked_at: i64, now: i64) -> bool {
    row.written_at.is_none_or(|at| at < asked_at || at >= now)
}

async fn hold_those(
    deps: &Deps,
    session_id: &str,
    reason: HeldFor,
    which: impl Fn(&QueuedMessage, i64) -> bool,
) -> Result<(), HarnessError> {
    // Again for one that was edited or moved in between.
    for _ in 0..TRIES {
        let rows = to_hold(deps, session_id, reason, &which).await?;
        if rows.is_empty() {
            return Ok(());
        }
        let held = hold(deps, rows, reason).await?;
        announce(deps, &held).await;
    }
    let rows = to_hold(deps, session_id, reason, &which).await?;
    if rows.is_empty() {
        return Ok(());
    }
    Err(HarnessError::State(format!(
        "{} queued messages of session {session_id} kept changing and are not held",
        rows.len()
    )))
}

async fn to_hold(
    deps: &Deps,
    session_id: &str,
    reason: HeldFor,
    which: &impl Fn(&QueuedMessage, i64) -> bool,
) -> Result<Vec<QueuedMessage>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut rows = list_queued(&deps.iii, session_id, timeout).await?;
    // One clock for all of them, or the first one read would move it for the next.
    let now = deps.cancels.tick(None);
    rows.retain(|row| which(row, now) && !is_held_for(row, reason));
    Ok(rows)
}

/// Tell clients to read the queue of each session again.
pub async fn announce(deps: &Deps, rows: &[QueuedMessage]) {
    let mut told = std::collections::BTreeSet::new();
    for row in rows {
        if told.insert(&row.session_id) {
            deps.events
                .emit_queued(&row.session_id, &row.entry_id, row.queued_at)
                .await;
        }
    }
}

/// Whether `reason` leaves `row` as it is: held already, and not only for a
/// limit, an edit or a moment after a restart, which a Stop and a restart replace. What the person stopped must not
/// go on by itself. That nobody knows whether the agent has it replaces them all.
fn is_held_for(row: &QueuedMessage, reason: HeldFor) -> bool {
    row.held
        && match reason {
            HeldFor::Limit | HeldFor::Edit | HeldFor::GoesOn => true,
            HeldFor::Unconfirmed => row.held_for == Some(HeldFor::Unconfirmed),
            HeldFor::Restart | HeldFor::Stop => !matches!(
                row.held_for,
                Some(HeldFor::Limit | HeldFor::Edit | HeldFor::GoesOn)
            ),
        }
}

/// The reason a message keeps once it is free, for [`hold_again`]. Not one that was about
/// that hold alone: from here on it is any other message.
pub(crate) fn left_behind(held_for: Option<HeldFor>) -> Option<HeldFor> {
    held_for.filter(|by| !matches!(by, HeldFor::Unconfirmed | HeldFor::Edit))
}

/// The one place that holds messages. Answers those it held; words said aloud
/// are given back instead.
pub(crate) async fn hold(
    deps: &Deps,
    rows: Vec<QueuedMessage>,
    reason: HeldFor,
) -> Result<Vec<QueuedMessage>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut held = Vec::new();
    for row in rows {
        // Held by a boot that failed after it, or by the last run: told again.
        if is_held_for(&row, reason) {
            held.push(row);
            continue;
        }
        if voice::returnable(row.voice.as_ref()) {
            match Box::pin(voice::give_back_one(deps, &row)).await {
                Ok(true) => continue,
                // Rather held than started by the end of the turn.
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(session_id = %row.session_id, %error, "could not give words back");
                }
            }
        }
        let next = QueuedMessage {
            held: true,
            held_for: Some(reason),
            ..row.clone()
        };
        if swap_queued(&deps.iii, &row, Some(&next), timeout).await? {
            held.push(next);
        }
    }
    Ok(held)
}

/// The held messages that go along with the person's message `text`: none when
/// it is their answer to an open card, which is about the card alone, or when
/// the cards cannot be read. Nor when one of the queue stands alone and a card
/// waits for their next message, whatever it says: that is for the session that
/// asked. An unreadable queue answers none too: they stay held, and the send
/// that asked goes on without them.
pub(crate) fn going_along<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    text: &'a str,
) -> BoxFuture<'a, Vec<QueuedMessage>> {
    Box::pin(async move {
        let timeout = deps.cfg().await.session_timeout_ms;
        let mut rows = match list_queued(&deps.iii, session_id, timeout).await {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(session_id, %error, "could not look for held messages");
                return Vec::new();
            }
        };
        let for_limit = |row: &QueuedMessage| row.held && row.held_for == Some(HeldFor::Limit);
        // Left over from a wait that could not be ended on the queue too.
        if rows.iter().any(for_limit)
            && !crate::limit_wait::queue::still_waits(deps, session_id).await
        {
            crate::limit_wait::queue::pause(deps, session_id).await;
            rows = list_queued(&deps.iii, session_id, timeout)
                .await
                .unwrap_or_default();
        }
        let alone = rows.iter().any(crate::stands_alone::has_own_turn);
        rows.retain(|row| Release::Message.takes(row));
        if !rows.is_empty()
            && (crate::ask_store::answers_open_card(deps, session_id, text).await
                || (alone && crate::ask_store::waits_for_next_message(deps, session_id).await))
        {
            rows.clear();
        }
        rows
    })
}

/// How [`QueuedMessage::held_for`] is stored. A harness from before [`HeldFor::GoesOn`] would
/// not find a message whose reason it does not know: it reads `restart` and holds it.
pub(crate) mod stored {
    use super::HeldFor;
    use schemars::JsonSchema;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize, JsonSchema)]
    pub(crate) struct Stored {
        /// What it is held for, or was before it was released. Absent on a message
        /// that never was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held_for: Option<HeldFor>,
        /// With `held_for: "restart"`: it goes on by itself once its agent is there
        /// (`queue.go_on_after_restart`).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        goes_on: bool,
    }

    pub(crate) fn serialize<S: Serializer>(
        held_for: &Option<HeldFor>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let goes_on = *held_for == Some(HeldFor::GoesOn);
        let held_for = match goes_on {
            true => Some(HeldFor::Restart),
            false => *held_for,
        };
        Stored { held_for, goes_on }.serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<HeldFor>, D::Error> {
        let Stored { held_for, goes_on } = Stored::deserialize(deserializer)?;
        Ok(match held_for {
            Some(HeldFor::Restart) if goes_on => Some(HeldFor::GoesOn),
            held_for => held_for,
        })
    }
}

/// Let the turns of `session_id` read its held messages again. The caller
/// makes sure that a turn does. `at` is when the person said so: a stop from
/// before is not about them, so the turn it ends is followed by theirs
/// ([`crate::types::turn::TurnRecord::written_after_stop`]).
pub(crate) fn release<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    by: Release<'a>,
    at: i64,
) -> BoxFuture<'a, Result<Vec<QueuedMessage>, HarnessError>> {
    Box::pin(async move {
        let timeout = deps.cfg().await.session_timeout_ms;
        let mut released: Vec<QueuedMessage> = Vec::new();
        for _ in 0..TRIES {
            let rows = match list_queued(&deps.iii, session_id, timeout).await {
                Ok(rows) => rows,
                Err(error) => {
                    hold_again(deps, released).await;
                    return Err(error);
                }
            };
            let mut changed = false;
            for row in rows {
                if !by.takes(&row) || deps.ext_turns.asked_unknowing(&row, at) {
                    continue;
                }
                let written_at = match by {
                    // The person said nothing new when a limit or a restart is over: a stop
                    // since they wrote it is still about it.
                    Release::Limit | Release::AfterRestart => row.written_at,
                    // What stands alone gives the stamp to what follows it, whoever sent it.
                    Release::Message
                    | Release::Resume
                    | Release::GoOn
                    | Release::One(_)
                    | Release::Edited(_) => {
                        let stamped = row.written_at.is_some() || row.alone.is_some();
                        stamped.then_some(at)
                    }
                };
                let next = QueuedMessage {
                    held: false,
                    held_for: left_behind(row.held_for),
                    after_turn: row.after_turn && !matches!(by, Release::One(_)),
                    written_at,
                    ..row.clone()
                };
                match swap_queued(&deps.iii, &row, Some(&next), timeout).await {
                    Ok(true) => {
                        // Again, when a Stop held it in between.
                        released.retain(|row| row.id != next.id);
                        released.push(next);
                    }
                    // Edited, moved or taken out since. Those behind it wait until it
                    // is read again, or they would go before it.
                    Ok(false) => {
                        changed = true;
                        break;
                    }
                    Err(error) => {
                        // The write may have landed, and only its answer was lost.
                        released.push(next);
                        hold_again(deps, released).await;
                        return Err(error);
                    }
                }
            }
            if !changed {
                released.sort_by(|a, b| (a.queued_at, &a.id).cmp(&(b.queued_at, &b.id)));
                announce(deps, &released).await;
                return Ok(released);
            }
        }
        hold_again(deps, released).await;
        Err(HarnessError::State(format!(
            "the queued messages of session {session_id} kept changing and stay held"
        )))
    })
}

/// [`release`] for a message the person wrote at `at`, before it takes its place in the
/// queue: a turn that ends in between starts the queue from its front. None when they
/// stopped the session since. `stopped_at` is the last turn's.
pub(crate) fn release_before<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    at: i64,
    stopped_at: Option<i64>,
) -> BoxFuture<'a, Result<Vec<QueuedMessage>, HarnessError>> {
    Box::pin(async move {
        if stopped_since(deps, session_id, at) {
            return Ok(Vec::new());
        }
        let stamp = deps.cancels.later_than(at, stopped_at);
        let released = release(deps, session_id, Release::Message, stamp).await?;
        match held_by_a_stop(deps, session_id, at, &released).await? {
            true => Ok(Vec::new()),
            false => Ok(released),
        }
    })
}

/// Hold `released` again when nothing followed the release: left as they are,
/// they would wait for a turn that never comes. One a turn took is gone.
pub(crate) fn hold_again<'a>(deps: &'a Deps, released: Vec<QueuedMessage>) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        let Some(first) = released.first() else {
            return;
        };
        let timeout = deps.cfg().await.session_timeout_ms;
        // Read again: one may have been edited or moved since.
        let rows = match list_queued(&deps.iii, &first.session_id, timeout).await {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, "could not look for the released messages");
                released.clone()
            }
        };
        for row in rows {
            if row.held || !released.iter().any(|r| r.entry_id == row.entry_id) {
                continue;
            }
            // Fresh ones are held late, for a Stop that came meanwhile.
            let mut reason = row.held_for.unwrap_or(HeldFor::Stop);
            // Nothing releases what is held for a limit that is over.
            if reason == HeldFor::Limit
                && !crate::limit_wait::queue::still_waits(deps, &row.session_id).await
            {
                reason = HeldFor::Stop;
            }
            match hold(deps, vec![row], reason).await {
                Ok(rows) => announce(deps, &rows).await,
                Err(error) => tracing::warn!(%error, "could not hold a released message again"),
            }
        }
    })
}

/// Take out what is in the transcript already and only had to be deleted when
/// the last run died: the turn that went on reads it, or the one that was
/// promised for it ([`answer`]).
pub(crate) async fn drop_delivered(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let session = deps.session().await;
    for row in list_queued(&deps.iii, session_id, timeout).await? {
        if row.held && session.entry(session_id, &row.entry_id).await?.is_some() {
            swap_queued(&deps.iii, &row, None, timeout).await?;
        }
    }
    Ok(())
}

/// Take out the unconfirmed messages that stand in the transcript: another harness's
/// worker had taken them, and only the row was left. Not those held for another reason,
/// which can stand there without the agent having got them.
pub(crate) async fn drop_taken(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let session = deps.session().await;
    for row in list_queued(&deps.iii, session_id, timeout).await? {
        if row.held
            && row.held_for == Some(HeldFor::Unconfirmed)
            && session.entry(session_id, &row.entry_id).await?.is_some()
        {
            swap_queued(&deps.iii, &row, None, timeout).await?;
        }
    }
    Ok(())
}

/// The person wrote into an idle session: write its held messages to the
/// transcript, ahead of the new one, so one turn answers them all and the
/// newest has the last word. The caller holds the session lock and seeds that turn.
pub(crate) fn deliver_first<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    at: i64,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        drop_delivered(deps, session_id).await?;
        let released = release(deps, session_id, Release::Message, at).await?;
        // The new message is the one that Stop was for.
        if held_by_a_stop(deps, session_id, at, &released).await? || released.is_empty() {
            return Ok(());
        }
        let timeout = deps.cfg().await.session_timeout_ms;
        let last = match crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await {
            Ok(last) => last,
            Err(error) => {
                hold_again(deps, released).await;
                return Err(error);
            }
        };
        // As in [`answer`]: a Resume can be releasing the first of them just now.
        let rows = match list_queued(&deps.iii, session_id, timeout).await {
            Ok(rows) => rows,
            Err(error) => {
                hold_again(deps, released).await;
                return Err(error);
            }
        };
        let rows = crate::stands_alone::readable(rows);
        let is_idle = last.as_ref().is_some_and(|last| !goes_on(last));
        let mut delivered = Vec::new();
        let written = match &last {
            Some(last) if is_idle => write_promised(deps, last, at, &rows).await.1,
            // The turn that goes on reads them, and a chat without one has none to promise.
            _ => write_noting(deps, session_id, &rows, &mut delivered).await,
        };
        if let Some(runs) = last.as_ref().filter(|last| !last.status.is_terminal()) {
            crate::steered::joined_waiting(deps, runs, &delivered).await;
        }
        // None written: what stands alone came first after all, and no turn goes on to it.
        if written.is_err() || (is_idle && matches!(written, Ok(0))) {
            hold_again(deps, released).await;
        }
        written.map(|_| ())
    })
}

/// [`write`] `rows` for the turn that follows `last`, which is promised before anything
/// is written, as a turn that ends does: should the harness die before the new turn is
/// there, the orphan pass seeds it. Answers the promise, `None` when nothing was
/// written and it was taken back. The caller holds the session lock.
async fn write_promised(
    deps: &Deps,
    last: &TurnRecord,
    at: i64,
    rows: &[QueuedMessage],
) -> (Option<TurnRecord>, Result<usize, HarnessError>) {
    let session_id = last.session_id.as_str();
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut promise = TurnRecord {
        continues: true,
        exchange_finished: false,
        written_at: Some(at),
        updated_at: AgentMessage::now_ms(),
        // A stopped turn answers none of its sends, and this does not make it.
        sends: last.taken().to_vec(),
        ..last.clone()
    };
    crate::inflight::suspect_unenqueued(session_id, &last.turn_id, last.step);
    if let Err(error) = crate::state::put_turn(&deps.iii, &promise, timeout).await {
        // It may have landed.
        let _ = crate::state::put_turn(&deps.iii, last, timeout).await;
        return (None, Err(error));
    }
    // Before anything is written: without its prompt no turn can start.
    let ready = crate::state::hydrate(&deps.iii, &mut promise, timeout).await;
    let written = match ready {
        Ok(()) => write(deps, session_id, rows).await,
        Err(error) => Err(error),
    };
    let to_answer = match &written {
        Ok(count) => *count > 0,
        // An append can land and only its answer be lost.
        Err(_) => any_written(deps, session_id, rows).await,
    };
    if !to_answer {
        let taken_back = crate::state::put_turn(&deps.iii, last, timeout).await;
        return (None, taken_back.and(written));
    }
    (Some(promise), written)
}

/// The message that took `rows` along ([`deliver_first`]) did not get its turn.
/// Those already in the transcript are no longer in the queue, so Resume would
/// not find them: they get a turn without it. The caller holds the session
/// lock.
pub(crate) fn answer_without<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    at: i64,
    rows: &'a [QueuedMessage],
) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        // What [`deliver_first`] promised is owed a turn whatever it wrote: that can be one
        // another Resume had released.
        let is_promise = |last: &TurnRecord| {
            last.status.is_terminal() && last.continues && last.written_at == Some(at)
        };
        let promised = matches!(last_turn(deps, session_id).await, Ok(last) if is_promise(&last));
        if !promised && !any_written(deps, session_id, rows).await {
            return;
        }
        let answered = async {
            crate::functions::delete_session_tree::ensure_live(deps, session_id).await?;
            let mut last = last_turn(deps, session_id).await?;
            // One that goes on reads the transcript. What [`deliver_first`] promised is
            // this one.
            if goes_on(&last) && !is_promise(&last) {
                return Ok(());
            }
            let cfg = deps.cfg().await;
            crate::state::hydrate(&deps.iii, &mut last, cfg.session_timeout_ms).await?;
            let opening = Opening {
                written_at: Some(deps.cancels.later_than(at, last.stopped_at)),
                asked_now: true,
                ..Default::default()
            };
            let lineage = TurnLineage::continuing(&last);
            let mut options = last.options.clone();
            options.carry_on = rows.iter().any(|row| row.carry_on);
            options.news = false;
            seed_new(
                deps,
                &cfg,
                session_id,
                options,
                Some(&last),
                opening,
                &lineage,
            )
            .await
            .map(|_| ())
        };
        if let Err(error) = answered.await {
            tracing::warn!(session_id, %error, "messages that were held are in the chat without a turn");
        }
    })
}

/// Answers how many it wrote: one that somebody else took is not among them.
async fn write(
    deps: &Deps,
    session_id: &str,
    rows: &[QueuedMessage],
) -> Result<usize, HarnessError> {
    write_noting(deps, session_id, rows, &mut Vec::new()).await
}

/// [`write`], which leaves in `delivered` those it wrote, also when it fails.
async fn write_noting(
    deps: &Deps,
    session_id: &str,
    rows: &[QueuedMessage],
    delivered: &mut Vec<QueuedMessage>,
) -> Result<usize, HarnessError> {
    if rows.is_empty() {
        return Ok(0);
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    // Their sends were accepted into the turn before.
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await;
    let turn_id = turn.ok().flatten().map(|turn| turn.turn_id);
    let turn_id = turn_id.unwrap_or_default();
    let session = deps.session().await;
    let rows = rows.to_vec();
    crate::turn_loop::drain_these(deps, &session, session_id, &turn_id, None, rows, delivered)
        .await?;
    Ok(delivered.len())
}

/// The person wrote into a session another harness runs, which takes one
/// message per turn: the held ones follow the turn the new one started. When
/// a turn was running and the new one waits too, they keep their place before
/// it. They stay held when it could not start.
pub(crate) fn follow<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    text: &'a str,
    at: i64,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        if going_along(deps, session_id, text).await.is_empty() {
            return Ok(());
        }
        let _guard = deps.locks.guard(session_id).await;
        match ext_turn::get_record(deps, session_id).await? {
            Some(record) if record.status != TurnStatus::Failed => {
                resume_foreign(deps, record, Release::Message, at)
                    .await
                    .map(|_| ())
            }
            _ => Ok(()),
        }
    })
}

/// Whether the person stopped the session with
/// [`crate::functions::stop_and_hold`] after `at`.
fn stopped_since(deps: &Deps, session_id: &str, at: i64) -> bool {
    deps.cancels.stopped_since(session_id, Some(at)).is_some()
}

/// After a release that the person asked for at `at`: whether they stopped the
/// session since, and what was `released` is held again, whatever stamp the release
/// gave it. The Stop notes itself before it holds the queue, so one of the two sees
/// the other.
pub(crate) async fn held_by_a_stop(
    deps: &Deps,
    session_id: &str,
    at: i64,
    released: &[QueuedMessage],
) -> Result<bool, HarnessError> {
    let stopped = deps.cancels.stopped_since(session_id, Some(at));
    if let Some(asked_at) = stopped {
        hold_again(deps, released.to_vec()).await;
        hold_session(deps, session_id, asked_at).await?;
        // Held again as it was: for a limit the Stop has ended the wait for.
        if released
            .iter()
            .any(|row| row.held_for == Some(HeldFor::Limit))
            && !crate::limit_wait::queue::still_waits(deps, session_id).await
        {
            keep_after_limit(deps, session_id).await?;
        }
    }
    Ok(stopped.is_some())
}

/// [`ext_turn::resume_locked`], unless a Stop came since `at`, or comes meanwhile.
async fn resume_foreign(
    deps: &Deps,
    record: ext_turn::ExtTurnRecord,
    by: Release<'_>,
    at: i64,
) -> Result<usize, HarnessError> {
    let session_id = record.session_id.clone();
    if stopped_since(deps, &session_id, at) {
        return Ok(0);
    }
    let resumed = ext_turn::resume_locked(deps, record, by, at).await?;
    held_by_a_stop(deps, &session_id, at, &[]).await?;
    Ok(resumed)
}

/// `harness::resume_queued`: release the held messages. A running turn reads
/// them as it reads any queued message; an idle session starts a turn.
pub async fn resume(
    deps: &Deps,
    req: ResumeQueuedRequest,
) -> Result<ResumeQueuedResponse, HarnessError> {
    // Before anything is awaited, as a send's: a stop that comes later is
    // about the turn this starts.
    let asked_at = deps.cancels.tick(None);
    let resumed = resume_at(deps, &req.session_id, Release::Resume, asked_at).await?;
    Ok(ResumeQueuedResponse { resumed })
}

/// [`resume`], asked for at `asked_at`, of the messages `by` takes.
pub(crate) async fn resume_at(
    deps: &Deps,
    session_id: &str,
    by: Release<'_>,
    asked_at: i64,
) -> Result<usize, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = list_queued(&deps.iii, session_id, timeout).await?;
    if !rows.iter().any(|row| by.takes(row)) {
        return Ok(0);
    }
    crate::functions::delete_session_tree::ensure_live(deps, session_id).await?;
    if let Some(stored) = deps.session().await.stored(session_id).await? {
        crate::functions::send::ensure_writable(&stored.metadata, session_id)?;
    }
    if let Some(record) = ext_turn::get_record(deps, session_id).await? {
        let _guard = deps.locks.guard(session_id).await;
        let record = ext_turn::get_record(deps, session_id)
            .await?
            .unwrap_or(record);
        drop_taken(deps, session_id).await?;
        return resume_foreign(deps, record, by, asked_at).await;
    }
    // A chat that just came from another harness has no turn yet whose model and options
    // a new one could take over. What came along are notices, and they go with the
    // person's next message.
    let is_notice = |row: &QueuedMessage| row.channel == Some(DeliveryChannel::Notification);
    if rows.iter().filter(|row| by.takes(row)).all(is_notice)
        && crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout)
            .await?
            .is_none()
    {
        return Ok(0);
    }
    resume_iii(deps, session_id, by, asked_at).await
}

pub(crate) async fn resume_iii(
    deps: &Deps,
    session_id: &str,
    by: Release<'_>,
    asked_at: i64,
) -> Result<usize, HarnessError> {
    drop_delivered(deps, session_id).await?;
    let turn = last_turn(deps, session_id).await?;
    let mut released = Vec::new();
    if goes_on(&turn) {
        // Without the session lock: a step holds it as long as its functions
        // run. As `try_enqueue` does, look again afterwards: a turn that is
        // not over by then reads the queue once more when it ends.
        let at = deps.cancels.later_than(asked_at, turn.stopped_at);
        released = release(deps, session_id, by, at).await?;
        if held_by_a_stop(deps, session_id, asked_at, &released).await? {
            return Ok(0);
        }
        if matches!(last_turn(deps, session_id).await, Ok(turn) if goes_on(&turn)) {
            return Ok(released.len());
        }
    }
    let _guard = deps.locks.guard(session_id).await;
    let answered = answer(deps, session_id, by, asked_at, &mut released).await;
    if answered.is_err() {
        hold_again(deps, released).await;
    }
    answered
}

/// Whether a turn of iii's own loop runs in `session_id`, or is about to.
pub(crate) async fn runs(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    Ok(goes_on(&last_turn(deps, session_id).await?))
}

async fn last_turn(deps: &Deps, session_id: &str) -> Result<TurnRecord, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    turn.ok_or_else(|| {
        HarnessError::InvalidRequest(format!("session {session_id} has no turn to go on from"))
    })
}

/// A finished turn that still promises one seeds it, and that one reads the
/// queue.
fn goes_on(turn: &TurnRecord) -> bool {
    !turn.status.is_terminal() || turn.continues
}

/// Get the messages of an idle session an answer: those in `released` and
/// what `by` takes of those still held, which joins them. The caller holds the session
/// lock.
async fn answer(
    deps: &Deps,
    session_id: &str,
    by: Release<'_>,
    asked_at: i64,
    released: &mut Vec<QueuedMessage>,
) -> Result<usize, HarnessError> {
    let cfg = deps.cfg().await;
    let last = last_turn(deps, session_id).await?;
    let at = deps.cancels.later_than(asked_at, last.stopped_at);
    released.extend(release(deps, session_id, by, at).await?);
    if held_by_a_stop(deps, session_id, asked_at, released).await? {
        return Ok(0);
    }
    if goes_on(&last) {
        return Ok(released.len());
    }
    if released.is_empty() {
        // What was held had been carried out when the last run died. Something that came
        // since can still wait behind it.
        crate::turn_loop::alone::start_waiting(deps, session_id, by.is_a_persons()).await?;
        return Ok(0);
    }
    if crate::stands_alone::is_next(deps, session_id).await? {
        crate::turn_loop::alone::start_waiting(deps, session_id, by.is_a_persons()).await?;
        return Ok(released.len());
    }
    // All that waits, in the order of the queue: another Resume can be releasing the
    // first of them just now, and these must not go before it. "Send now" is about the one
    // message, wherever it stands. One turn reads up to what stands alone; its end goes on
    // with the rest.
    let rows = match by {
        Release::One(_) => released.clone(),
        _ => list_queued(&deps.iii, session_id, cfg.session_timeout_ms).await?,
    };
    let rows = crate::stands_alone::readable(rows);
    let (promise, written) = write_promised(deps, &last, at, &rows).await;
    let Some(mut promise) = promise else {
        let taken = written?;
        hold_again(deps, released.clone()).await;
        return Ok(taken);
    };
    if let Some(picks) = rows.first().and_then(|row| row.picks.as_ref()) {
        picks.apply(&mut promise.options);
    }
    // As at the end of any turn, when nobody just asked for it.
    let wants_an_answer_now = |row: &QueuedMessage| row.written_at.is_some() && !row.carry_on;
    // One that could not be written still waits: the turn's first step reads
    // the queue.
    let opening = Opening {
        written_at: Some(at),
        asked_now: by.is_a_persons() || rows.iter().any(wants_an_answer_now),
        ..Default::default()
    };
    let lineage = TurnLineage::continuing(&promise);
    let mut options = promise.options.clone();
    // Not what the turn before them was asked, but they.
    options.carry_on = rows.iter().any(|row| row.carry_on);
    options.news = false;
    seed_new(
        deps,
        &cfg,
        session_id,
        options,
        Some(&promise),
        opening,
        &lineage,
    )
    .await?;
    Ok(released.len())
}

/// Those of `rows` the chat does not have yet. A row can outlive its message's way into
/// the chat ([`drop_delivered`]), and then that message has its turn. Unreadable counts
/// as not there.
pub(crate) fn not_in_chat<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    rows: Vec<QueuedMessage>,
) -> BoxFuture<'a, Vec<QueuedMessage>> {
    Box::pin(async move {
        let session = deps.session().await;
        let mut fresh = Vec::new();
        for row in rows {
            if !matches!(session.entry(session_id, &row.entry_id).await, Ok(Some(_))) {
                fresh.push(row);
            }
        }
        fresh
    })
}

/// Whether the transcript has any of `rows`. Unreadable counts as yes, since
/// the turn that follows looks for itself.
async fn any_written(deps: &Deps, session_id: &str, rows: &[QueuedMessage]) -> bool {
    let session = deps.session().await;
    for row in rows {
        if !matches!(session.entry(session_id, &row.entry_id).await, Ok(None)) {
            return true;
        }
    }
    false
}
