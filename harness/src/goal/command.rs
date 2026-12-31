//! `/goal` in a chat: who may, and what each word does.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::ends::{clear, pause, say};
use super::record::{Goal, GoalStatus, GoalWhy};
use super::store::{Done, Step, mirror, read, update};
use super::turns::{HOW_TO_END, start_resumed};
use super::{Command, refused};
use crate::clients::session::StoredSession;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::send::{self, DeliveryChannel, SendRequest, SendResponse};
use crate::stack::boxed;
use crate::types::message::AgentMessage;

/// Carry out a `/goal` in a chat of iii's own loop. `stored`: the chat, none
/// when this message starts it. `asked_at`: when a person typed it in a client
/// of theirs, none for everybody else. Boxed here and not by the send, whose
/// stack it would be built on first.
pub(crate) fn handle(
    deps: &Deps,
    req: SendRequest,
    command: Command,
    stored: Option<StoredSession>,
    asked_at: Option<i64>,
) -> BoxFuture<'_, Result<SendResponse, HarnessError>> {
    Box::pin(carry_out(deps, req, command, stored, asked_at))
}

async fn carry_out(
    deps: &Deps,
    req: SendRequest,
    command: Command,
    stored: Option<StoredSession>,
    asked_at: Option<i64>,
) -> Result<SendResponse, HarnessError> {
    let session_id = req.session_id.clone();
    let Some(asked_at) = asked_at else {
        let message = "Only a person can use /goal, by typing it in this chat.";
        return Err(refused(session_id.as_deref(), "not_a_person", message));
    };
    refuse_chat(session_id.as_deref(), stored.as_ref(), &req)?;
    if let Command::Set(objective) = command {
        return boxed(|| set(deps, req, objective, stored.is_some(), asked_at)).await;
    }
    let (Some(session_id), Some(_)) = (session_id, stored) else {
        return Err(no_goal(req.session_id.as_deref()));
    };
    crate::functions::delete_session_tree::ensure_live(deps, &session_id).await?;
    if command != Command::Show
        && let Some(first) = repeated(deps, &req).await?
    {
        return Ok(first);
    }
    let goal = match command {
        Command::Clear => clear(deps, &session_id).await?,
        Command::Pause => pause_goal(deps, &session_id).await?,
        Command::Resume => resume(deps, &session_id, asked_at).await?,
        Command::Show | Command::Set(_) => read(deps, &session_id).await?,
    };
    let Some(goal) = goal else {
        return Err(no_goal(Some(&session_id)));
    };
    if command == Command::Clear {
        say(deps, &goal).await;
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    // No turn starts with the answer: it names the chat's last one.
    let turn_id = crate::state::get_turn_unhydrated(&deps.iii, &session_id, timeout)
        .await?
        .map_or_else(|| goal.id.clone(), |turn| turn.turn_id);
    if command != Command::Show {
        send::remember_command(deps, &req, &session_id, &turn_id, &goal.id).await;
    }
    Ok(answer(&session_id, turn_id, Some(&goal)))
}

/// Chats that have no goal of their own.
fn refuse_chat(
    session_id: Option<&str>,
    stored: Option<&StoredSession>,
    req: &SendRequest,
) -> Result<(), HarnessError> {
    let asked = req
        .session
        .as_ref()
        .and_then(|session| session.metadata.as_ref())
        .and_then(Value::as_object);
    let Some(metadata) = stored.map(|stored| &stored.metadata).or(asked) else {
        return Ok(());
    };
    let names = |key: &str| {
        metadata
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
    };
    if send::is_read_only(metadata) {
        let message = "This chat is read-only, so it can't have a goal.";
        return Err(refused(session_id, "read_only", message));
    }
    if names("parent_session_id") {
        let message =
            "This chat belongs to a sub-agent. Set the goal in the chat that started it instead.";
        return Err(refused(session_id, "sub_agent", message));
    }
    if names(crate::side_chat::SIDE_CHAT_OF) {
        let message = "A side chat can't have a goal. Set it in the main chat instead.";
        return Err(refused(session_id, "side_chat", message));
    }
    Ok(())
}

fn no_goal(session_id: Option<&str>) -> HarnessError {
    let message = "This chat has no goal. Set one with /goal and what to reach.";
    refused(session_id, "no_goal", message)
}

/// What a send that repeats an earlier one is answered: nothing is done twice.
async fn repeated(deps: &Deps, req: &SendRequest) -> Result<Option<SendResponse>, HarnessError> {
    let Some(key) = &req.idempotency_key else {
        return Ok(None);
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some(first) = crate::state::get_idem(&deps.iii, key, timeout).await? else {
        return Ok(None);
    };
    send::validate_idempotency_session(&first, req.session_id.as_deref())?;
    let goal = read(deps, &first.session_id).await?;
    Ok(Some(SendResponse {
        deduplicated: Some(true),
        ..answer(&first.session_id, first.turn_id, goal.as_ref())
    }))
}

fn answer(session_id: &str, turn_id: String, goal: Option<&Goal>) -> SendResponse {
    SendResponse {
        session_id: session_id.to_string(),
        turn_id,
        accepted: true,
        merged: None,
        queued: None,
        deduplicated: None,
        reasoning: None,
        compaction: None,
        cleared: None,
        goal: goal.map(|goal| Box::new(goal.view())),
    }
}

/// The goal a message sets: the same for a retry of that message.
fn id_of(session_id: &str, req: &SendRequest) -> String {
    let Some(key) = &req.idempotency_key else {
        return format!("goal_{}", uuid::Uuid::new_v4().simple());
    };
    let digest = Sha256::digest(format!("{session_id}\n{key}"));
    let hex: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("goal_{hex}")
}

/// `/goal <text>`: the text goes to the agent as the person's message, and
/// its turn is the goal's first.
async fn set(
    deps: &Deps,
    mut req: SendRequest,
    objective: String,
    exists: bool,
    asked_at: i64,
) -> Result<SendResponse, HarnessError> {
    if let Some(first) = repeated(deps, &req).await? {
        return Ok(first);
    }
    let session_id = req
        .session_id
        .get_or_insert_with(crate::ids::new_session_id)
        .clone();
    if exists {
        crate::functions::delete_session_tree::ensure_live(deps, &session_id).await?;
        if crate::ask_store::open_count(deps, &session_id).await? > 0 {
            let message =
                "This chat waits for your answer. Answer or dismiss it first, then set the goal.";
            return Err(refused(Some(&session_id), "open_card", message));
        }
    }
    let goal = Goal {
        id: id_of(&session_id, &req),
        session_id: session_id.clone(),
        objective: objective.clone(),
        message_id: req
            .idempotency_key
            .as_deref()
            .map(crate::ids::idem_user_entry_id),
        status: GoalStatus::Active,
        turn: 1,
        max_turns: turns_at_once(deps).await,
        started_at: AgentMessage::now_ms(),
        asked_at,
        set_at: asked_at,
        checks: 0,
        last_check: None,
        same_reason: 0,
        failed_checks: 0,
        cost_micros: 0,
        why: None,
        message: None,
        question_at: None,
        revision: 0,
        run: 1,
        ended_turn: None,
        followed_turn: None,
        process: deps.goals.process.to_string(),
    };
    // Held when the message starts its turn now, so that the notes are in
    // before the first step reads them. A running turn keeps the lock, and the
    // message joins it.
    let idle = lock_idle(deps, &session_id).await?;
    // Before the message: its turn could end before the goal is written.
    let done = update(deps, &session_id, |now| match now {
        Some(now) if now.id == goal.id => Step::Keep,
        _ => Step::put(goal.clone()),
    })
    .await?;
    send::put_words(&mut req.message, objective);
    let channel = DeliveryChannel::Direct;
    let started = match boxed(|| {
        send::start_with_delivery_lock(deps, req, idle.is_some(), channel, Some(asked_at))
    })
    .await
    {
        Ok(started) => started,
        Err(error) => {
            drop(idle);
            take_back(deps, &session_id, &goal, done).await;
            return Err(error);
        }
    };
    if done.changed {
        tell_set(deps, &session_id, &goal, idle.is_some()).await;
        mirror(deps, &session_id).await;
    }
    drop(idle);
    let now = read(deps, &session_id).await?;
    Ok(SendResponse {
        merged: started.merged.then_some(true),
        queued: started.queued.then_some(true),
        deduplicated: started.deduplicated.then_some(true),
        reasoning: started.reasoning,
        ..answer(&session_id, started.turn_id, now.as_ref())
    })
}

/// The session's lock, while no turn of it runs and no `/clear` is in its
/// queue: the message goes behind that one, and what starts it takes the lock.
async fn lock_idle(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<crate::locks::LockGuard>, HarnessError> {
    let Some(guard) = deps.locks.try_guard(session_id) else {
        return Ok(None);
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let last = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    let idle = last.is_none_or(|last| last.status.is_terminal() && !last.continues)
        && !crate::stands_alone::is_among(deps, session_id).await;
    Ok(idle.then_some(guard))
}

/// Tell the chat and the agent about a new goal, behind its message. The
/// agent's note only while the caller holds the session's lock (`is_idle`): in
/// a running turn it could land between a call and its result, and the message
/// of the goal's next turn says the same.
async fn tell_set(deps: &Deps, session_id: &str, goal: &Goal, is_idle: bool) {
    let session = deps.session().await;
    let shown = json!({
        "reason": "goal",
        "message": format!(
            "Goal set. The agent goes on by itself until a model says it is met, for {} turns at most.",
            goal.max_turns
        ),
        "goal": { "id": goal.id, "status": goal.status },
    });
    let entry_id = format!("e_{}_set", goal.id);
    if let Err(error) = session
        .append_custom(session_id, "notice", shown, &entry_id, None)
        .await
    {
        tracing::warn!(session_id, %error, "the chat does not say that it has a goal");
    }
    if !is_idle {
        return;
    }
    let text = format!(
        "NOTE: the person set the message that comes with this note as a goal. Work on it until it is met. When a turn of yours ends, a model checks whether it is, and while something is missing the next turn starts by itself. {HOW_TO_END}"
    );
    let told = json!({ "role": "user", "timestamp": AgentMessage::now_ms(),
        "content": [{ "type": "text", "text": text }] });
    let told = crate::window::notice_data("goal", &told);
    let entry_id = format!("e_{}_told", goal.id);
    if let Err(error) = session
        .append_custom(
            session_id,
            crate::window::MODEL_NOTICE,
            told,
            &entry_id,
            None,
        )
        .await
    {
        tracing::warn!(session_id, %error, "the agent was not told how its goal is checked");
    }
}

/// The message could not be sent, so its goal never began. One it replaced
/// is back, paused: nobody drove it meanwhile.
async fn take_back(deps: &Deps, session_id: &str, goal: &Goal, done: Done) {
    if !done.changed {
        return;
    }
    let message = "The goal is paused because a new one could not start.";
    let was_live = done.before.as_ref().is_some_and(Goal::is_live);
    let back = done.before.map(|before| match before.is_live() {
        true => before.because(GoalStatus::Paused, GoalWhy::NotStarted, message),
        false => before,
    });
    let taken = update(deps, session_id, |now| match (now, &back) {
        (Some(now), Some(back)) if now.id == goal.id => Step::put(back.clone()),
        (Some(now), None) if now.id == goal.id => Step::Remove,
        _ => Step::Keep,
    })
    .await;
    match taken {
        Ok(taken) => {
            if let Some(back) = taken.written().filter(|_| was_live) {
                say(deps, &back).await;
            }
            mirror(deps, session_id).await;
        }
        Err(error) => {
            tracing::warn!(session_id, %error, "a goal whose message was not sent is still there");
            let message = "The goal is paused because its message could not be sent.";
            pause(deps, goal, GoalWhy::NotStarted, message.into()).await;
        }
    }
}

/// `/goal pause`. A running turn goes to its end, and nothing follows it.
async fn pause_goal(deps: &Deps, session_id: &str) -> Result<Option<Goal>, HarnessError> {
    let done = update(deps, session_id, |now| match now {
        Some(now) if now.is_live() => {
            let message = "The goal is paused because you paused it.";
            Step::put(now.because(GoalStatus::Paused, GoalWhy::Person, message))
        }
        _ => Step::Keep,
    })
    .await?;
    tell_change(deps, done).await
}

async fn tell_change(deps: &Deps, done: Done) -> Result<Option<Goal>, HarnessError> {
    if let Some(goal) = done.after.as_ref().filter(|_| done.changed) {
        say(deps, goal).await;
        mirror(deps, &goal.session_id).await;
    }
    Ok(done.after)
}

/// How many turns a goal runs before it asks the person (`goal_max_turns`).
async fn turns_at_once(deps: &Deps) -> u32 {
    deps.cfg().await.goal_max_turns.max(1)
}

/// The goal as a person lets it go on: its counters of trouble start over,
/// and one that used its turns up gets `more`.
fn resumed(goal: &Goal, asked_at: i64, process: &str, more: u32) -> Goal {
    Goal {
        max_turns: match goal.turn >= goal.max_turns {
            true => goal.turn.saturating_add(more),
            false => goal.max_turns,
        },
        asked_at,
        same_reason: 0,
        failed_checks: 0,
        run: goal.run + 1,
        process: process.to_string(),
        ..goal.active()
    }
}

/// `/goal resume`. While a turn runs, its end goes on from there; else the
/// next turn starts, in the background.
async fn resume(
    deps: &Deps,
    session_id: &str,
    asked_at: i64,
) -> Result<Option<Goal>, HarnessError> {
    // One that says it runs, and that nobody here looks after: another
    // harness may have died with it. Resume is how a person gets it going.
    let looked_after = deps.goals.working.contains(session_id);
    let more = turns_at_once(deps).await;
    let done = update(deps, session_id, |now| match now {
        Some(now) if now.status == GoalStatus::Met => Step::Keep,
        Some(now) if now.status == GoalStatus::Active && looked_after => Step::Keep,
        // The turn itself is parked: only the permission lets it go on.
        Some(now) if now.is_live() && now.why == Some(GoalWhy::Permission) => Step::Keep,
        Some(now) => {
            // Later than every stop the goal has seen, as its message was.
            let asked_at = deps.cancels.later_than(asked_at, Some(now.asked_at));
            Step::put(resumed(now, asked_at, &deps.goals.process, more))
        }
        None => Step::Keep,
    })
    .await?;
    if let Some(goal) = done.after.clone().filter(|_| done.changed) {
        start_resumed(deps, goal);
    }
    tell_change(deps, done).await
}

/// The turn `failed_turn` runs again: a goal that paused because of it goes on
/// with that, and one that is about to pause doesn't. One that paused earlier
/// stays as it is, whoever started the turn since.
///
/// `asked_at`: a tick from before the new turn was started, so that a stop
/// pressed meanwhile is later and ends the goal.
pub(crate) async fn after_retry(deps: &Deps, session_id: &str, failed_turn: &str, asked_at: i64) {
    let more = turns_at_once(deps).await;
    let done = update(deps, session_id, |now| match now {
        Some(now)
            if now.status == GoalStatus::Paused
                && now.ended_turn.as_deref() == Some(failed_turn)
                && matches!(
                    now.why,
                    Some(GoalWhy::UsageLimit | GoalWhy::Budget | GoalWhy::TurnFailed)
                )
                || now.status == GoalStatus::Active =>
        {
            let asked_at = deps.cancels.later_than(asked_at, Some(now.asked_at));
            Step::put(resumed(now, asked_at, &deps.goals.process, more))
        }
        _ => Step::Keep,
    })
    .await;
    let told = match done {
        // It never said that it paused.
        Ok(done) if done.before.as_ref().is_some_and(Goal::is_live) => Ok(()),
        Ok(done) => tell_change(deps, done).await.map(|_| ()),
        Err(error) => Err(error),
    };
    if let Err(error) = told {
        tracing::warn!(session_id, %error, "a goal stays paused after its turn was run again");
    }
}
