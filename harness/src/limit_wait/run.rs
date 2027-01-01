//! The loop that carries waiting chats on.
//!
//! It sleeps until the first of them is due, or, with none waiting, until a
//! record changes. The clock on the wall counts: it looks at it at least once
//! a minute, so a computer that slept, or whose clock was set, is noticed. What
//! holds a due chat back wakes it when it is gone ([`super::LimitWaits::look_again`]);
//! what tells nobody, like a conversation taken out of the archive, is looked
//! at again every minute.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::decide::{self, LOOK_AGAIN_MS};
use super::{AskedBy, Trier, Wait, WaitState, account, control, queue, store, tell, turns};
use crate::accounts::{RetryRequest, retry_locked};
use crate::child_report::ChildTurn;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

/// Between two chats the same limit held, so they do not all start at once.
#[cfg(not(test))]
const SPACING: Duration = Duration::from_secs(3);
#[cfg(test)]
const SPACING: Duration = Duration::from_millis(100);
const LOOK_AGAIN: Duration = Duration::from_millis(LOOK_AGAIN_MS as u64);

/// Without these no turn of iii's own loop gets as far as the provider. After
/// a restart of everything they can come up later than the harness.
const TURN_NEEDS: [&str; 2] = ["router::chat", "context::assemble"];

/// What came of looking at a chat that was due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    /// It carries on.
    Started,
    /// It does not wait any more, or not for now: its record says so.
    Settled,
    /// Something holds it that passes: look again in a minute, or once told.
    Later,
}

/// A waiting chat beside its last turn.
enum Beside {
    /// The turn its record names, and the chat's metadata.
    Same(ChildTurn, Map<String, Value>),
    /// A turn runs: its end says what becomes of the wait.
    Runs,
    /// The harness went down between a later turn's end and noting it. Now it is noted.
    CaughtUp,
    /// The chat is gone, or nothing starts there any more, and neither is there a wait.
    Gone,
}

/// For the life of the worker, from when the harness is ready.
pub async fn run(deps: Arc<Deps>) {
    let waits = &deps.limit_waits;
    let mut later = HashMap::new();
    let mut left = true;
    loop {
        if left {
            left = !settle_left(&deps).await;
        }
        if waits.freed.swap(false, Ordering::SeqCst) {
            later.clear();
        }
        let follows = account::follow_rule(&deps).await;
        let next = pass(&deps, &mut later).await;
        // Before `holds` said so nobody woke the loop.
        if waits.holds.load(Ordering::SeqCst) && waits.freed.load(Ordering::SeqCst) {
            continue;
        }
        let again = (left || follows).then(|| AgentMessage::now_ms() + LOOK_AGAIN_MS);
        let next = next.into_iter().chain(again).min();
        sleep_until(&waits.changed, next, AgentMessage::now_ms).await;
    }
}

/// The tries that were under way when the harness went down, and are not any
/// more: without this a chat would say that it tries again until it is due, in
/// days for a week's limit, and one that does not wait until its next message.
/// False when some of them can't be told yet.
async fn settle_left(deps: &Deps) -> bool {
    let waits = match store::all(deps).await {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!(%error, "could not read which chats tried a usage limit as the harness went down");
            return false;
        }
    };
    let mut all = true;
    for wait in waits.iter().filter(|wait| wait.shown.trying.is_some()) {
        let session_id = &wait.shown.session_id;
        all &= settle_try(deps, session_id).await.unwrap_or_else(|error| {
            tracing::warn!(session_id, %error, "could not settle a try of a usage limit the harness went down in; looking again in a minute");
            false
        });
    }
    all
}

/// [`settle_left`] for one chat.
async fn settle_try(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    let Some(_guard) = deps.locks.try_guard(session_id) else {
        return Ok(false);
    };
    let Some(wait) = store::get(deps, session_id).await? else {
        return Ok(true);
    };
    match beside(deps, &wait).await? {
        Beside::Runs | Beside::Gone => {}
        // A record that could not be written is only logged there.
        Beside::CaughtUp => {
            let now = store::get(deps, session_id).await?;
            return Ok(now.is_none_or(|now| now.shown.trying.is_none()));
        }
        // It went down before the turn was there: nothing was tried.
        Beside::Same(..) => {
            store::update(deps, session_id, |now| {
                Ok(now.cloned().map(|mut now| {
                    now.shown.trying = None;
                    now
                }))
            })
            .await?;
        }
    }
    Ok(true)
}

/// What the chat's last turn says about its wait. Under the chat's lock.
async fn beside(deps: &Deps, wait: &Wait) -> Result<Beside, HarnessError> {
    let session_id = wait.shown.session_id.as_str();
    let Some(metadata) = deps.session().await.metadata_of(session_id).await? else {
        drop_wait(deps, session_id).await?;
        return Ok(Beside::Gone);
    };
    if crate::functions::send::is_read_only(&metadata) {
        drop_wait(deps, session_id).await?;
        // The failure of one that did not wait was told as the end at once.
        if wait.shown.state == WaitState::Waiting {
            crate::child_report::tell_held_end(deps, session_id, Some(wait.shown.turn_id.clone()));
        }
        return Ok(Beside::Gone);
    }
    let Some(last) = crate::child_report::read_child(deps, session_id, None).await? else {
        drop_wait(deps, session_id).await?;
        return Ok(Beside::Gone);
    };
    let (turn_id, runs) = match &last {
        ChildTurn::Iii(turn) => {
            let goes_on = turn.continues || turn.owes_completion;
            (&turn.turn_id, !turn.status.is_terminal() || goes_on)
        }
        ChildTurn::Foreign(turn) => (&turn.turn_id, turn.status == TurnStatus::Running),
    };
    if runs {
        return Ok(Beside::Runs);
    }
    if *turn_id != wait.shown.turn_id {
        let noted = turns::missed_end(deps, &last).await;
        // Nor could the conversation that started it as a sub-agent be told.
        crate::child_report::tell_held_end(deps, session_id, None);
        return noted.map(|()| Beside::CaughtUp);
    }
    Ok(Beside::Same(last, metadata))
}

/// Wait until `next` on the clock `now`, or until a record changes. Without a
/// `next`, only for a change.
async fn sleep_until(changed: &Notify, next: Option<i64>, now: impl Fn() -> i64) {
    let Some(next) = next else {
        changed.notified().await;
        return;
    };
    loop {
        let left = next.saturating_sub(now()).min(LOOK_AGAIN_MS);
        if left <= 0 {
            return;
        }
        let slice = Duration::from_millis(left as u64);
        if tokio::time::timeout(slice, changed.notified())
            .await
            .is_ok()
        {
            return;
        }
    }
}

/// Look at every chat that is due, the one that has waited longest first, and
/// answer when the next one is. `later` holds back, by session id, those that
/// could not start.
pub(super) async fn pass(deps: &Deps, later: &mut HashMap<String, Instant>) -> Option<i64> {
    let now = AgentMessage::now_ms();
    let waits = match store::all(deps).await {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!(%error, "could not read the chats that wait for a usage limit");
            // Any of them may be due, once the store is back.
            deps.limit_waits.holds.store(true, Ordering::SeqCst);
            return Some(now + LOOK_AGAIN_MS);
        }
    };
    later.retain(|_, until| *until > Instant::now());
    let mut next: Option<i64> = None;
    let mut started: Option<Instant> = None;
    for wait in &waits {
        let Some(mut at) = decide::look_at(wait, now) else {
            continue;
        };
        let session_id = &wait.shown.session_id;
        if let Some(until) = later.get(session_id) {
            let left = until.saturating_duration_since(Instant::now());
            at = at.max(now + left.as_millis() as i64);
        }
        if at <= now {
            if let Some(started) = started {
                tokio::time::sleep_until(started + SPACING).await;
            }
            match look(deps, session_id).await {
                Look::Started => started = Some(Instant::now()),
                Look::Settled => {}
                Look::Later => {
                    later.insert(session_id.clone(), Instant::now() + LOOK_AGAIN);
                    at = AgentMessage::now_ms() + LOOK_AGAIN_MS;
                }
            }
        }
        if at > now {
            next = Some(next.map_or(at, |next| next.min(at)));
        }
    }
    let holds = !later.is_empty();
    deps.limit_waits.holds.store(holds, Ordering::SeqCst);
    let again = Box::pin(tell::parents(deps, &waits)).await;
    next.into_iter().chain(again).min()
}

async fn look(deps: &Deps, session_id: &str) -> Look {
    match try_look(deps, session_id).await {
        Ok(look) => look,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not carry a chat on after its usage limit; looking again in a minute");
            Look::Later
        }
    }
}

/// Start the chat, or find out why not. Everything is read again under the
/// chat's lock, which every turn of it starts and ends under.
async fn try_look(deps: &Deps, session_id: &str) -> Result<Look, HarnessError> {
    // Asking the harnesses what they are can take seconds: not under the lock,
    // which a Stop waits for. What is wrong shows when the turn starts.
    let _ = crate::functions::harnesses::resolve_route(deps, None, Some(session_id)).await;
    // Held by a step that runs, maybe for long: the other chats don't wait for it.
    let Some(_guard) = deps.locks.try_guard(session_id) else {
        return Ok(Look::Later);
    };
    let now = AgentMessage::now_ms();
    let Some(wait) = store::get(deps, session_id).await? else {
        return Ok(Look::Settled);
    };
    if !decide::is_due(&wait, now) {
        return Ok(Look::Settled);
    }
    let (last, metadata) = match beside(deps, &wait).await? {
        Beside::Same(last, metadata) => (last, metadata),
        Beside::Runs | Beside::CaughtUp => return Ok(Look::Later),
        Beside::Gone => return Ok(Look::Settled),
    };
    let status = match &last {
        ChildTurn::Iii(turn) => turn.status,
        ChildTurn::Foreign(turn) => turn.status,
    };
    if status != TurnStatus::Failed {
        return drop_wait(deps, session_id).await;
    }
    if let Some(moved) = &wait.moved {
        let next = account::next_account(deps, &last).await?;
        if next.is_some_and(|next| next.id == moved.from) {
            // The rule's switch was undone: the chat waits on, for its own time.
            store::update(deps, session_id, |now| {
                Ok(now.cloned().map(|mut now| {
                    decide::move_back(&mut now);
                    now
                }))
            })
            .await?;
            return Ok(Look::Settled);
        }
    }
    if let Some(state) = ends_as(deps, &wait, &last, now).await? {
        return leave(deps, session_id, state).await;
    }
    if let ChildTurn::Iii(_) = &last {
        for needed in TURN_NEEDS {
            if deps.function_known_absent(needed).await {
                return Ok(Look::Later);
            }
        }
    }
    if waits_on_person(deps, session_id).await? || shelved(deps, &wait, metadata).await? {
        return Ok(Look::Later);
    }
    start(deps, session_id, &wait.shown.turn_id).await
}

/// Why a chat that is due must not start by itself any more, if so. An error
/// when that can't be told now.
async fn ends_as(
    deps: &Deps,
    wait: &Wait,
    last: &ChildTurn,
    now: i64,
) -> Result<Option<WaitState>, HarnessError> {
    if decide::is_late(wait, now) {
        return Ok(Some(WaitState::Late));
    }
    // The setting may have been switched in the configuration itself.
    let setting_off = wait.shown.by == AskedBy::Setting && !deps.cfg().await.limits.carry_on;
    if setting_off {
        return Ok(Some(WaitState::Off));
    }
    let next = account::next_account(deps, last).await?;
    if next.is_none() && wait.picked.is_some() {
        // The worker that holds the accounts is not back yet, most likely.
        return Err(HarnessError::Dependency(account::GONE.into()));
    }
    if let Some(next) = &next
        && wait.shown.reason.is_limit()
        && Some(&next.id) != wait.picked.as_ref()
        && account::by_rule(deps, last, next).await
    {
        // The rule switched since the last look at it: the chat goes along.
        account::move_to(deps, wait, &next.id).await?;
        return Ok(None);
    }
    // The person picked another account meanwhile, for the chat, its project or
    // everything. That limit is not its, and nothing starts by itself on what
    // they only just chose. What a send asked for goes on without them.
    let next = next.map(|account| account.id);
    let goes_on = next == wait.picked || wait.shown.by == AskedBy::Send;
    Ok((!goes_on).then_some(WaitState::Off))
}

/// A question or a permission is open in the chat, or a call held for approval. Not another
/// chat's message that the person has yet to let in: nothing here waits for that.
/// Yes until approval-gate has said once what it holds.
async fn waits_on_person(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    if !deps.needs_you.approvals_read() {
        return Ok(true);
    }
    let of_chat = crate::needs_you::ListRequest {
        root_session_id: None,
        session_id: Some(session_id.to_string()),
    };
    let holds = |item: &crate::needs_you::Item| item.kind != crate::needs_you::ItemKind::Message;
    Ok(deps.needs_you.list(&of_chat).items.iter().any(holds)
        || crate::ask_store::open_count(deps, session_id).await? > 0)
}

/// Whether the archive holds the chat back: its own, or that of a conversation above it.
/// A sub-agent that a person told to carry on itself goes by its own alone.
async fn shelved(
    deps: &Deps,
    wait: &Wait,
    metadata: Map<String, Value>,
) -> Result<bool, HarnessError> {
    if metadata.contains_key("spawned_by") && wait.shown.by == AskedBy::Person {
        return Ok(is_archived(&metadata));
    }
    archived(deps, &wait.shown.session_id, metadata).await
}

fn is_archived(metadata: &Map<String, Value>) -> bool {
    metadata.get("archived_at").is_some_and(Value::is_number)
}

/// Archived, itself or with a conversation above it, as session-manager counts it.
pub(super) async fn archived(
    deps: &Deps,
    session_id: &str,
    mut metadata: Map<String, Value>,
) -> Result<bool, HarnessError> {
    let session = deps.session().await;
    let mut seen = HashSet::from([session_id.to_string()]);
    loop {
        if is_archived(&metadata) {
            return Ok(true);
        }
        let above = ["parent_session_id", crate::side_chat::SIDE_CHAT_OF]
            .iter()
            .find_map(|key| metadata.get(*key).and_then(Value::as_str))
            .map(str::to_string);
        let Some(above) = above.filter(|id| seen.insert(id.clone())) else {
            return Ok(false);
        };
        let Some(next) = session.metadata_of(&above).await? else {
            return Ok(false);
        };
        metadata = next;
    }
}

/// Run the failed answer again, as `harness::retry` does. Seeding the turn
/// replaces the failed one, so a harness that goes down here starts it once.
async fn start(deps: &Deps, session_id: &str, turn_id: &str) -> Result<Look, HarnessError> {
    let request = RetryRequest {
        session_id: session_id.to_string(),
        report_to_parent: None,
    };
    let started = Box::pin(retry_locked(deps, &request, Trier::Harness)).await;
    let error = match started {
        Ok(started) => {
            // iii's loop says it at its first step, when its account is known.
            if let Ok(Some(ChildTurn::Foreign(turn))) =
                crate::child_report::read_child(deps, session_id, None).await
                && turn.turn_id == started.turn_id
                && turn.status == TurnStatus::Running
                && turn.error_notice.is_none()
            {
                account::tell_moved(deps, session_id, turn.account.as_ref(), &turn.turn_id).await;
            }
            tracing::info!(session_id, "a chat carries on after its usage limit");
            return Ok(Look::Started);
        }
        Err(error) => error,
    };
    match error.rejected_code().as_deref() {
        // Someone's press came first.
        Some("limit_changed") => Ok(Look::Settled),
        // The account, between the look at it and the start.
        Some("unsupported_by_harness" | account::ACCOUNT_CHANGED) => {
            leave(deps, session_id, WaitState::Off).await
        }
        // Its agent no longer holds the conversation to what it may do. That is
        // the person's to settle, and asking again every minute doesn't.
        Some(crate::functions::ext_turn::LIMITS_NOT_HELD) => {
            leave(deps, session_id, WaitState::Off).await
        }
        // A fresh session, whose harness went down before it ended the wait.
        Some("nothing_to_retry") => {
            let dropped = drop_wait(deps, session_id).await?;
            crate::child_report::tell_held_end(deps, session_id, Some(turn_id.to_string()));
            Ok(dropped)
        }
        _ => Err(error),
    }
}

async fn leave(deps: &Deps, session_id: &str, state: WaitState) -> Result<Look, HarnessError> {
    control::leave(deps, session_id, state, |wait| {
        wait.shown.state == WaitState::Waiting
    })
    .await?;
    Ok(Look::Settled)
}

async fn drop_wait(deps: &Deps, session_id: &str) -> Result<Look, HarnessError> {
    store::update(deps, session_id, |_| Ok(None)).await?;
    queue::give_up(deps, session_id).await;
    Ok(Look::Settled)
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
