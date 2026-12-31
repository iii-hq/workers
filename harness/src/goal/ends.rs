//! Every way a goal stops going on: paused with a reason, or over.

use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::json;

use super::record::{Goal, GoalStatus, GoalWhy, sentence};
use super::store::{self, Step, mirror, update};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::turn::{TurnRecord, TurnStatus};

/// When a pause that could not be written is tried again. A goal that nobody
/// drives and that still says it runs would be a lie.
const PAUSE_AGAIN_S: [u64; 5] = [0, 1, 2, 4, 8];

/// Why a goal whose next turn could not start is paused.
pub(super) fn not_started(error: &HarnessError) -> String {
    let error = crate::description::one_line(&error.to_string(), 300);
    format!("The goal is paused: its next turn could not start ({error}).")
}

/// Why a turn that failed, or was cancelled and not by a stop, pauses its goal.
pub(super) fn failure(record: &TurnRecord) -> (GoalWhy, String) {
    if record.status == TurnStatus::Cancelled {
        let message = "The goal is paused because its turn was cancelled.";
        return (GoalWhy::TurnFailed, message.into());
    }
    let failure = record.failure.as_ref();
    let code = failure.map_or("", |failure| failure.code.as_str());
    let limited = failure
        .and_then(|failure| failure.details.as_ref())
        .is_some_and(|details| details.usage_limit);
    if limited || code == crate::accounts::USAGE_LIMIT_CODE {
        let message = "The goal is paused: the account reached its usage limit.";
        return (GoalWhy::UsageLimit, message.into());
    }
    if code == crate::turn_loop::BUDGET_EXCEEDED_CODE {
        let message = "The goal is paused: this chat's budget is used up.";
        return (GoalWhy::Budget, message.into());
    }
    let error = record.result_error.as_deref().unwrap_or("no reason given");
    let error = sentence(&crate::description::one_line(error, 300));
    let message = format!("The goal is paused because the turn failed: {error}");
    (GoalWhy::TurnFailed, message)
}

/// Pause the goal if it still runs, and say why. Tried again for a while: a
/// goal that nobody drives must not go on saying that it runs.
pub(super) async fn pause(deps: &Deps, goal: &Goal, why: GoalWhy, message: String) {
    pause_with(deps, goal, None, why, message).await;
}

/// The turn failed, and the goal with it. The goal keeps which one that was:
/// only running that one again lets it go on ([`super::after_retry`]).
pub(super) async fn pause_failed(deps: &Deps, goal: &Goal, record: &TurnRecord) {
    let (why, message) = failure(record);
    pause_with(deps, goal, Some(&record.turn_id), why, message).await;
}

async fn pause_with(
    deps: &Deps,
    goal: &Goal,
    failed_turn: Option<&str>,
    why: GoalWhy,
    message: String,
) {
    for delay in PAUSE_AGAIN_S {
        tokio::time::sleep(Duration::from_secs(delay)).await;
        let done = update(deps, &goal.session_id, |now| match now {
            Some(now) if now.id == goal.id && now.run == goal.run && now.is_live() => {
                let paused = now.because(GoalStatus::Paused, why, message.clone());
                Step::put(Goal {
                    ended_turn: failed_turn.map(str::to_string).or(paused.ended_turn),
                    ..paused
                })
            }
            _ => Step::Keep,
        });
        match done.await {
            Ok(done) => {
                if let Some(paused) = done.written() {
                    say(deps, &paused).await;
                    mirror(deps, &paused.session_id).await;
                }
                return;
            }
            Err(error) => {
                tracing::warn!(session_id = %goal.session_id, %error, "could not pause a goal");
            }
        }
    }
}

/// `harness::stop` of the chat, asked for at `asked_at`: its goal is over.
/// `turn_id`: only when the turn that runs is the goal's own, and follows that
/// one. A person's message that runs meanwhile is not what was stopped.
/// Answers whether it ended one. A goal set or resumed since stays.
///
/// Call it before looking for the turn to stop: a goal's next turn is written
/// first and looks for the goal then.
pub(crate) async fn stop(
    deps: &Deps,
    session_id: &str,
    asked_at: i64,
    turn_id: Option<&str>,
) -> bool {
    let is_about = |goal: &Goal| {
        goal.status != GoalStatus::Met
            && turn_id.is_none_or(|turn_id| {
                goal.followed_turn.as_deref() == Some(turn_id)
                    && goal.ended_turn.as_deref() == Some(turn_id)
            })
            && goal.asked_at < deps.cancels.later_than(asked_at, Some(goal.asked_at))
    };
    let done = update(deps, session_id, |now| match now {
        Some(now) if is_about(now) => Step::Remove,
        _ => Step::Keep,
    })
    .await;
    let ended = match done {
        Ok(done) if done.changed => done.before,
        Ok(_) => return false,
        Err(error) => {
            // The job that would go on looks for the stop itself.
            tracing::warn!(session_id, %error, "a stop could not end the chat's goal");
            return false;
        }
    };
    if let Some(goal) = ended {
        let message = "The goal ended because the chat was stopped.";
        let goal = is_over(&goal, GoalWhy::Stopped, message);
        let deps = deps.clone();
        // The stop itself doesn't wait for this.
        tokio::spawn(async move {
            say(&deps, &goal).await;
            mirror(&deps, &goal.session_id).await;
        });
    }
    true
}

/// `goal` as its end is told: the record itself is gone.
fn is_over(goal: &Goal, why: GoalWhy, message: &str) -> Goal {
    Goal {
        revision: goal.revision + 1,
        ..goal.because(GoalStatus::Ended, why, message)
    }
}

/// The message `entry_id` is taken out of the queue, or changed there: the
/// goal it set is over. Before the queue is written: a goal must not go on
/// without its message.
pub(crate) async fn message_withdrawn(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
) -> Result<(), HarnessError> {
    let done = update(deps, session_id, |now| match now {
        Some(now) if now.message_id.as_deref() == Some(entry_id) => Step::Remove,
        _ => Step::Keep,
    })
    .await?;
    if let Some(goal) = done.before.as_ref().filter(|_| done.changed) {
        let message = "The goal ended because its message was taken back.";
        say(deps, &is_over(goal, GoalWhy::Cleared, message)).await;
        mirror(deps, session_id).await;
    }
    Ok(())
}

/// End the chat's goal, whatever its state. The caller says so ([`say`]).
pub(super) async fn clear(deps: &Deps, session_id: &str) -> Result<Option<Goal>, HarnessError> {
    let message = "The goal was cleared.";
    end(deps, session_id, GoalWhy::Cleared, message, |_| true).await
}

/// `/clear` ends the chat's goal with the session. One whose message is not in
/// the chat yet (`is_written`, by entry id) was set behind that `/clear`, for
/// the session that starts now, and stays. The caller says so ([`say`]) behind
/// the line it draws.
pub(crate) async fn end_with_session(
    deps: &Deps,
    session_id: &str,
    is_written: impl Fn(&str) -> bool + Send,
) -> Result<Option<Goal>, HarnessError> {
    let message = "The goal ended with the fresh session.";
    let is_old = move |goal: &Goal| goal.message_id.as_deref().is_none_or(&is_written);
    end(deps, session_id, GoalWhy::FreshSession, message, is_old).await
}

async fn end(
    deps: &Deps,
    session_id: &str,
    why: GoalWhy,
    message: &str,
    is_about: impl Fn(&Goal) -> bool + Send,
) -> Result<Option<Goal>, HarnessError> {
    let done = update(deps, session_id, move |now| match now {
        Some(now) if is_about(now) => Step::Remove,
        _ => Step::Keep,
    })
    .await?;
    let Some(goal) = done.before.filter(|_| done.changed) else {
        return Ok(None);
    };
    mirror(deps, session_id).await;
    Ok(Some(is_over(&goal, why, message)))
}

/// Write the goal's new state into the chat, once per state: the model never
/// reads it. Best effort: the metadata says the same.
pub(crate) async fn say(deps: &Deps, goal: &Goal) {
    let message = match &goal.message {
        Some(message) => message.clone(),
        None => format!(
            "The goal goes on, at turn {} of {}.",
            goal.turn, goal.max_turns
        ),
    };
    let notice = json!({
        "reason": "goal", "message": message,
        "goal": { "id": goal.id, "status": goal.status, "why": goal.why },
    });
    let entry_id = format!("e_{}_state_{}", goal.id, goal.revision);
    let session = deps.session().await;
    let written = session.append_custom(&goal.session_id, "notice", notice, &entry_id, None);
    if let Err(error) = written.await {
        tracing::warn!(session_id = %goal.session_id, %error, "the chat does not say what became of its goal");
    }
}

/// Another run of the harness drove the goal, and this one has not looked
/// through the goals from before it yet.
pub(super) fn is_from_before_restart(deps: &Deps, goal: &Goal) -> bool {
    goal.process != *deps.goals.process && !deps.goals.recovered.load(Ordering::Acquire)
}

pub(super) async fn pause_after_restart(deps: &Deps, goal: &Goal) {
    let message = "The goal is paused because the harness restarted. Resume it to go on.";
    pause(deps, goal, GoalWhy::Restart, message.into()).await;
}

/// At boot: every goal an earlier run of the harness drove is paused, and
/// says so. None starts by itself. With more than one harness on an engine, a
/// new one pauses the goals of the others too.
pub async fn recover_at_boot(deps: &Deps) {
    let mut wait = Duration::from_secs(1);
    let goals = loop {
        match store::all(deps).await {
            Ok(goals) => break goals,
            Err(error) => {
                tracing::warn!(%error, "could not read the goals from before the restart; trying again");
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(Duration::from_secs(60));
            }
        }
    };
    for goal in goals {
        if goal.is_live() && goal.process != *deps.goals.process {
            pause_after_restart(deps, &goal).await;
        }
    }
    deps.goals.recovered.store(true, Ordering::Release);
}
