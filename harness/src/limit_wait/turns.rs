//! Where the turns meet a chat's wait for its usage limit: a turn starts, a
//! turn ends, a chat goes. None of it fails a turn.

use std::sync::atomic::Ordering;

use serde_json::json;

use super::check::CheckRequest;
use super::{Ended, How, Limit, Trier, WaitState, check, control, decide, queue, store};
use crate::child_report::ChildTurn;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::{ExtTurnRecord, TURN_START_TIMEOUT_MS};
use crate::state::QueuedMessage;
use crate::types::content::ContentBlock;
use crate::types::event::StopReason;
use crate::types::message::{AgentMessage, AssistantMessage};
use crate::types::turn::{TurnFailure, TurnRecord, TurnStatus};

/// Read which chats have a record, before any turn can start or end. A read
/// that goes on failing is only logged: the loop reads them again. Answers the
/// messages it paused, for [`crate::held_queue::announce`].
pub async fn recover(deps: &Deps) -> Vec<QueuedMessage> {
    let read = || async { store::all(deps).await };
    let what = "read the chats that wait for a usage limit";
    if let Err(error) = crate::needs_you::at_boot(what, read).await {
        deps.limit_waits.unread.store(true, Ordering::SeqCst);
        tracing::warn!(%error, "could not read the chats that wait for a usage limit");
    }
    queue::recover(deps).await.unwrap_or_else(|error| {
        tracing::warn!(%error, "could not look for messages held for a usage limit that is over");
        Vec::new()
    })
}

/// A turn is about to start on the chat. Says so on its record, if it has one.
/// An error only for [`Trier::Harness`], whose turn must not start then: the
/// chat stopped waiting at this very moment, or nobody can tell.
pub(crate) async fn starting(deps: &Deps, session_id: &str, by: Trier) -> Result<(), HarnessError> {
    if by == Trier::Person && !deps.limit_waits.has(session_id) {
        return Ok(());
    }
    let now = AgentMessage::now_ms();
    let marked = store::update(deps, session_id, |wait| {
        let due = wait.is_some_and(|wait| decide::is_due(wait, now));
        if by == Trier::Harness && !due {
            return Err(HarnessError::rejected(
                "limit_changed",
                "The conversation no longer waits for its usage limit.",
                json!({ "session_id": session_id }),
            ));
        }
        Ok(wait.cloned().map(|mut wait| {
            wait.shown.trying = Some(by);
            wait.shown.last_tried_at_ms = Some(now);
            wait.asked_meanwhile = false;
            wait
        }))
    })
    .await;
    match marked {
        Err(error) if by == Trier::Person => {
            tracing::warn!(session_id, %error, "could not note a try of a usage limit");
            Ok(())
        }
        marked => marked.map(|_| ()),
    }
}

/// The turn a person's try began ([`starting`]) was taken back before anybody heard of it.
pub(crate) async fn never_started(deps: &Deps, session_id: &str) {
    if !deps.limit_waits.has(session_id) {
        return;
    }
    let undone = store::update(deps, session_id, |wait| {
        Ok(wait.cloned().map(|mut wait| {
            wait.shown.trying = None;
            wait
        }))
    })
    .await;
    if let Err(error) = undone {
        tracing::warn!(session_id, %error, "a usage limit still says that somebody tries it");
    }
}

/// A turn of iii's own loop ends as `record` says. Before its queue is read,
/// which waits along or goes on, and before its cancel signal is cleared: a
/// stop the record does not carry yet counts. Says whether the chat waits now.
pub(crate) async fn turn_ended(deps: &Deps, record: &TurnRecord) -> bool {
    let stopped =
        record.abort || record.stopped_at.is_some() || deps.cancels.is_fired(&record.turn_id);
    let how = how(record.status, stopped, record.failure.as_ref(), false);
    let asked = record.options.carry_on;
    let concerns =
        asked || matches!(how, How::Limit(_)) || deps.limit_waits.has(&record.session_id);
    let waits = settle(
        deps,
        Ended {
            session_id: record.session_id.clone(),
            turn_id: record.turn_id.clone(),
            harness: None,
            provider: record.options.provider.clone(),
            model: Some(record.options.model.clone()),
            account: record.account.as_ref().map(|account| account.id.clone()),
            can_carry_on: concerns && !consults(deps, &record.session_id).await,
            asked_by_send: asked,
            by_news: record.options.news,
            asked_at: record.options.carry_on_at,
            parent: crate::child_report::report_parent(record).map(str::to_string),
            why: record.result_error.clone(),
            worked: false,
            stopped,
            known_since: None,
            how,
        },
        record.created_at,
        record.updated_at,
        record.status == TurnStatus::Completed && !stopped,
    )
    .await;
    if record.status == TurnStatus::Completed {
        let ran = CheckRequest {
            provider: record.options.provider.clone(),
            model: Some(record.options.model.clone()),
            account: record.account.as_ref().map(|account| account.id.clone()),
            ..Default::default()
        };
        control::room_again(deps, &record.session_id, ran, record.created_at).await;
    }
    // A stop that came while the turn was ending found neither a turn to
    // cancel nor, before the write above, a wait to end.
    let since = record.written_at.max(Some(record.created_at));
    let asked = deps.cancels.stopped_since(&record.session_id, since);
    if asked.is_none() {
        return waits;
    }
    if let Err(error) = control::stopped(deps, &record.session_id, None).await {
        // Nobody is left to tell: that Stop has its answer already.
        tracing::warn!(session_id = %record.session_id, %error, "could not stop a chat's wait for its usage limit");
        return waits;
    }
    false
}

/// Whether the chat may answer news by itself once a limit is over: not after somebody
/// said that it shouldn't wait. Unreadable, it goes by what the provider says now.
pub(crate) async fn may_wait(deps: &Deps, session_id: &str) -> bool {
    if !deps.limit_waits.has(session_id) {
        return true;
    }
    let wait = store::get(deps, session_id).await;
    wait.is_ok_and(|wait| wait.is_none_or(|wait| !wait.person_said_no))
}

/// A side chat that consults another harness's conversation goes by what that
/// conversation holds and allows at the moment, so a person starts it, never
/// the harness. Unreadable, it counts as one.
pub(crate) async fn consults(deps: &Deps, session_id: &str) -> bool {
    !matches!(
        crate::side_chat::consult::record(deps, session_id).await,
        Ok(None)
    )
}

/// [`turn_ended`] for a turn another harness ran, once its record says so.
pub(crate) async fn foreign_turn_ended(deps: &Deps, record: &ExtTurnRecord) {
    let session_id = record.session_id.as_str();
    if record.status == TurnStatus::Completed && asked_a_model(deps, record).await {
        let ran = CheckRequest {
            harness: Some(record.harness.clone()),
            provider: record.provider.clone(),
            model: record.model.clone(),
            account: record.account.as_ref().map(|account| account.id.clone()),
            ..Default::default()
        };
        control::room_again(deps, session_id, ran, record.started_at).await;
    }
    let notice = record.error_notice.as_deref();
    let not_started = notice == Some("harness_start_failed");
    let failure = record.failure.as_ref();
    let mut how = how(record.status, record.stopping, failure, not_started);
    // Once its worker took the turn, a failure is only what the agent made of
    // it, and may call an expired sign-in passing too.
    let taken = notice.is_none() && record.undelivered_entry_id.is_none();
    // A worker that is away says so at once. One that never answered may have
    // started its agent all the same.
    let ended_at = record.ended_at.unwrap_or_else(AgentMessage::now_ms);
    let unanswered = not_started && ended_at - record.started_at >= TURN_START_TIMEOUT_MS as i64;
    // Nor one that was there and refused: asked every minute, it would say so every minute.
    let asked = unanswered || record.refused;
    how = match how {
        How::Unreached | How::Unclear | How::Unexplained if !taken && !asked => How::Unreached,
        How::Unreached => How::Unclear,
        how => how,
    };
    let known = deps.limit_waits.has(session_id);
    if !known && !record.carry_on && !matches!(how, How::Limit(_)) {
        return;
    }
    if record.status == TurnStatus::Failed
        && !record.stopping
        // Unreadable, it counts as a `/compact` only where that starts no wait:
        // a chat that waits already goes by how the turn ended.
        && compacted(deps, record).await.unwrap_or(!known)
        && !tried_by_harness(deps, session_id).await
    {
        // One the harness's worker never took is what a retry would hand over
        // now, not the answer that waits.
        how = match record.undelivered_entry_id {
            Some(_) => How::Over,
            None => How::Compact,
        };
    }
    settle(
        deps,
        Ended {
            session_id: record.session_id.clone(),
            turn_id: record.turn_id.clone(),
            harness: Some(record.harness.clone()),
            provider: record.provider.clone(),
            model: record.model.clone(),
            account: record.account.as_ref().map(|account| account.id.clone()),
            can_carry_on: record.retry,
            asked_by_send: record.carry_on,
            by_news: record.news,
            asked_at: record.carry_on_at,
            parent: record.parent_session_id.clone(),
            why: record.reason.clone(),
            worked: false,
            stopped: record.stopping,
            known_since: None,
            how,
        },
        record.started_at,
        ended_at,
        record.status == TurnStatus::Completed,
    )
    .await;
}

/// The provider, or an agent, wants a new sign-in.
const SIGN_IN_CODES: [&str; 2] = ["llm.auth_expired", "router/provider_auth_expired"];

/// Any error of the provider's or an agent's that nobody has told apart: a prompt that
/// is too long as well as a server that is down.
const UNEXPLAINED_CODE: &str = "llm.generation_failed";

/// Whether `code` alone says that a new sign-in is needed.
pub(crate) fn is_sign_in(code: &str) -> bool {
    SIGN_IN_CODES.contains(&code)
}

fn how(status: TurnStatus, stopped: bool, failure: Option<&TurnFailure>, not_started: bool) -> How {
    if status != TurnStatus::Failed || stopped {
        return How::Over;
    }
    match failure {
        Some(failure) if failure.code == crate::accounts::USAGE_LIMIT_CODE => {
            let details = failure.details.as_ref();
            How::Limit(Limit {
                window: details.and_then(|details| details.window.clone()),
                resets_at_ms: details
                    .and_then(|details| details.resets_at_ms)
                    .and_then(|at| i64::try_from(at).ok()),
            })
        }
        // The router is gone (the engine's own answer, which nobody marks as
        // passing), or the queue, or the worker that holds the accounts:
        // nothing was sent.
        Some(failure)
            if failure.code.eq_ignore_ascii_case("function_not_found")
                || failure.code == crate::turn_loop::ENQUEUE_FAILED_CODE
                || failure.code == crate::accounts::ACCOUNTS_UNAVAILABLE_CODE =>
        {
            How::Unreached
        }
        Some(failure)
            if is_sign_in(&failure.code)
                || (failure.details.as_ref()).is_some_and(|details| details.signed_out) =>
        {
            How::SignedOut
        }
        // A provider that is busy or answered too late may have been asked,
        // and paid.
        Some(failure) if failure.retryable && failure.code == UNEXPLAINED_CODE => How::Unexplained,
        Some(failure) if failure.retryable => How::Unclear,
        None if not_started => How::Unreached,
        _ => How::Over,
    }
}

/// Whether an agent's completed turn says that its provider answers. Not one of a
/// command (`/name`, `!`), which the agent may have answered by itself.
async fn asked_a_model(deps: &Deps, record: &ExtTurnRecord) -> bool {
    if !deps.limit_waits.any() {
        return false;
    }
    let Some(entry_id) = record.user_entry_id.as_deref() else {
        return true;
    };
    let session = deps.session().await;
    let message = session.sent_message(&record.session_id, entry_id).await;
    // Without words it is a picture, or a notification.
    message.ok().flatten().is_some_and(|(message, _)| {
        let words = crate::functions::send::message_preview(&message);
        words.is_none_or(|words| !words.starts_with(['/', '!']))
    })
}

/// Whether the turn's message was `/compact`; `None` when it can't be read.
async fn compacted(deps: &Deps, record: &ExtTurnRecord) -> Option<bool> {
    let Some(entry_id) = record.user_entry_id.as_deref() else {
        return Some(false);
    };
    let session = deps.session().await;
    match session.sent_message(&record.session_id, entry_id).await {
        Ok(message) => Some(
            message
                .as_ref()
                .is_some_and(|(message, _)| crate::compaction::parse_message(message).is_some()),
        ),
        Err(error) => {
            tracing::warn!(session_id = %record.session_id, %error, "could not read the message a failed turn started with");
            None
        }
    }
}

/// A turn the harness started runs the answer again, whatever message the
/// turn before it had.
async fn tried_by_harness(deps: &Deps, session_id: &str) -> bool {
    let wait = store::get(deps, session_id).await.ok().flatten();
    wait.is_some_and(|wait| wait.shown.trying == Some(Trier::Harness))
}

/// Whether the turn, started at `since`, wrote anything but why it failed. Then it got
/// through, and its failure is one of its own, however passing: run again and again, it
/// would do its work again and again. `None` when the conversation can't be
/// read: nobody can tell.
async fn wrote(deps: &Deps, ended: &Ended, since: i64) -> Option<bool> {
    let session = deps.session().await;
    let entries = match session.messages(&ended.session_id, false).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(session_id = %ended.session_id, %error, "could not read what a turn at a usage limit wrote");
            return None;
        }
    };
    Some(entries.iter().rev().any(|entry| {
        let origin = entry.origin.as_ref();
        let own = origin.is_some_and(|origin| origin["turn_id"] == ended.turn_id.as_str());
        match &entry.message {
            Some(AgentMessage::Assistant(reply)) => {
                (own || reply.timestamp >= since)
                    && reply.has_content()
                    && !only_says_why(reply, ended.why.as_deref())
            }
            _ => false,
        }
    }))
}

/// An agent's worker writes why it failed as its answer's text.
fn only_says_why(reply: &AssistantMessage, why: Option<&str>) -> bool {
    let whys = [why, reply.error_message.as_deref()];
    let is_why = |text: &str| whys.iter().flatten().any(|why| why.trim() == text.trim());
    reply.stop_reason == StopReason::Error
        && reply.content.iter().all(|block| match block {
            ContentBlock::Text { text } => text.trim().is_empty() || is_why(text),
            _ => false,
        })
}

/// `since` and `until`: when the turn started and ended, which can be long ago
/// for one that ended as the harness went down. `got_through`: it ended with an
/// answer. Says whether the chat waits now.
async fn settle(deps: &Deps, mut ended: Ended, since: i64, until: i64, got_through: bool) -> bool {
    let session_id = ended.session_id.clone();
    let known = deps.limit_waits.has(&session_id);
    if !matches!(ended.how, How::Limit(_)) && !ended.asked_by_send && !known {
        return false;
    }
    if ended.why.as_deref() == Some(crate::accounts::KNOWN_LIMIT_MESSAGE) {
        let ran = CheckRequest {
            harness: ended.harness.clone(),
            provider: ended.provider.clone(),
            model: ended.model.clone(),
            account: ended.account.clone(),
            ..Default::default()
        };
        let known = check::known(deps, &session_id, ran).await;
        ended.known_since = known.map(|wait| wait.met_at_ms());
    }
    let now = AgentMessage::now_ms();
    let passing = matches!(
        ended.how,
        How::Unreached | How::Unclear | How::Unexplained | How::SignedOut
    );
    let long = known && until - since >= decide::WORKED_MS;
    let met_again = matches!(ended.how, How::Limit(_)) && long;
    // Unknown counts against going on: a passing failure is the end then, and a
    // limit met again one more refusal, not a new limit.
    if passing && wrote(deps, &ended, since).await != Some(false) {
        ended.how = How::Over;
    } else if met_again && wrote(deps, &ended, since).await == Some(true) {
        ended.worked = true;
    }
    let carry_on = deps.cfg().await.limits.carry_on;
    let mut waited = false;
    let settled = store::update_for_sure(deps, &session_id, |wait| {
        // A harness that went down before the turn's end was through tells of it
        // again: it is noted already, with what the person has said since.
        let noted = wait.filter(|wait| {
            wait.shown.turn_id == ended.turn_id
                && wait.shown.trying.is_none()
                && ended.how != How::Over
        });
        // What the person wrote after their Stop is not held for the limit. What came
        // during a last try is, also when only this second time comes to it.
        let gave_up = noted.is_some_and(|wait| wait.shown.state == WaitState::GaveUp);
        waited = !ended.stopped
            && (gave_up || wait.is_some_and(|wait| wait.shown.state == WaitState::Waiting));
        Ok(match noted {
            Some(wait) => Some(wait.clone()),
            None => decide::next(wait, &ended, carry_on, now),
        })
    })
    .await;
    let waits = match settled {
        Ok(wait) => queue::after_turn(deps, &session_id, wait.as_ref(), waited, got_through).await,
        Err(error) => {
            tracing::warn!(%session_id, %error, "could not keep what a chat does at its usage limit");
            false
        }
    };
    // Switched on meanwhile, before there was a record it could have changed.
    if !carry_on && deps.cfg().await.limits.carry_on {
        if let Err(error) = control::setting_changed(deps, true).await {
            tracing::warn!(%session_id, %error, "could not have a chat wait for its usage limit");
        }
        if !waits
            && deps.limit_waits.has(&session_id)
            && queue::still_waits(deps, &session_id).await
        {
            return queue::hold(deps, &session_id).await;
        }
    }
    waits
}

/// The end of the chat's last turn, for a harness that died before it noted it.
/// The caller holds the session lock.
pub(super) async fn missed_end(deps: &Deps, last: &ChildTurn) -> Result<(), HarnessError> {
    match last {
        // iii's loop notes an end before the turn is over. Should it be missed
        // all the same, nothing is left to read the queue: the person says so.
        ChildTurn::Iii(record) => {
            if record.status == TurnStatus::Completed {
                queue::pause(deps, &record.session_id).await;
            }
            turn_ended(deps, record).await;
            Ok(())
        }
        ChildTurn::Foreign(record) => {
            foreign_turn_ended(deps, record).await;
            if record.status != TurnStatus::Completed {
                return Ok(());
            }
            // Nor did it start the message that was to follow.
            let started = Box::pin(crate::functions::ext_turn::start_waiting(deps, record)).await;
            if started.is_err() {
                // Nobody looks again: the wait is over.
                queue::hold(deps, &record.session_id).await;
            }
            started
        }
    }
}

/// Whether the chat still waits, so its failure is not told to the
/// conversation that started it as a sub-agent: it hears the end, or that the
/// chat no longer waits ([`crate::child_report::tell_held_end`]). That it waits,
/// it hears from [`super::tell`].
pub(crate) async fn holds_report(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    if !deps.limit_waits.has(session_id) {
        return Ok(false);
    }
    let wait = store::get(deps, session_id).await?;
    Ok(wait.is_some_and(|wait| wait.shown.state == WaitState::Waiting))
}

/// The chat is deleted, or its last turn's record is: nothing of it may start.
pub(crate) async fn forget(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    if deps.limit_waits.has(session_id) {
        store::update(deps, session_id, |_| Ok(None)).await?;
        queue::pause(deps, session_id).await;
    }
    Ok(())
}
