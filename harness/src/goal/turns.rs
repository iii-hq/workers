//! What a goal does between two turns: the check, then the next turn, or the
//! wait for the person.

use std::time::Duration;

use serde_json::json;

use super::ORIGIN_KEY;
use super::check::{check, reply, scope};
use super::ends::{
    is_from_before_restart, not_started, pause, pause_after_restart, pause_failed, say, stop,
};
use super::record::{Goal, GoalStatus, GoalWhy, WAITS_FOR_ANSWER, head, sentence};
use super::store::{Step, mirror, read, update};
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::{III, wanted_harness};
use crate::functions::send::{self, Delivery, DeliveryChannel, TurnLineage};
use crate::stack::boxed;
use crate::types::content::ContentBlock;
use crate::types::message::{AgentMessage, UserMessage, UserRoleTag};
use crate::types::turn::{TurnRecord, TurnStatus};

/// How much of the objective every next turn is told again.
const REMINDED_CHARS: usize = 2_000;
/// How long after a check that got no answer the same turn is checked again.
const CHECK_AGAIN: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 5 });
/// How long a message on its way is waited for before the goal pauses.
const ARRIVING_LOOKS: u32 = 100;
const ARRIVING_EVERY: Duration = Duration::from_millis(100);

/// After a turn's end is stored: the chat's goal goes on, in a job of its
/// own. `terminal`: nothing the chat observes will start another turn, or that
/// could not be read. A turn that another one follows anyway is not looked at:
/// that one's end is.
///
/// A chat without a goal costs one state read here, and nothing else.
pub(crate) fn after_turn(deps: &Deps, record: &TurnRecord, terminal: bool) {
    // A stopped turn is told also when another follows it: the goal is over.
    if !record.status.is_terminal() || (record.continues && record.status != TurnStatus::Cancelled)
    {
        return;
    }
    let (deps, record) = (deps.clone(), record.clone());
    tokio::spawn(async move { turn_ended(&deps, &record, terminal).await });
}

/// [`after_turn`]'s job, awaited.
pub(super) async fn turn_ended(deps: &Deps, record: &TurnRecord, terminal: bool) {
    let session_id = record.session_id.as_str();
    let goal = match read_surely(deps, session_id).await {
        Ok(Some(goal)) => goal,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not look for a goal after a turn");
            return;
        }
    };
    if record.status == TurnStatus::Cancelled
        && let Some(stopped_at) = record.stopped_at
    {
        stop(deps, session_id, stopped_at, None).await;
        return;
    }
    if !goal.is_live() || !goal.is_worked_on_by(record) {
        return;
    }
    if is_from_before_restart(deps, &goal) {
        return pause_after_restart(deps, &goal).await;
    }
    match is_unread(deps, &goal).await {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            return pause(deps, &goal, GoalWhy::NotStarted, not_started(&error)).await;
        }
    }
    // A turn that somebody else started brings no answer.
    if goal.still_asks(record.written_at) {
        return;
    }
    if record.status != TurnStatus::Completed {
        return pause_failed(deps, &goal, record).await;
    }
    let _working = deps.goals.working.enter(session_id);
    let went_on = async {
        // What it observes reports into the chat, and that starts a turn.
        if !terminal && is_observing(deps, record).await? {
            return Ok(());
        }
        go_on_after(deps, &goal, record).await
    };
    if let Err(error) = went_on.await {
        pause(deps, &goal, GoalWhy::NotStarted, not_started(&error)).await;
    }
}

/// Whether the message that set the goal still waits in the queue, held behind a
/// `/clear` or a Stop: no turn has worked on it then, whenever that one started.
async fn is_unread(deps: &Deps, goal: &Goal) -> Result<bool, HarnessError> {
    let Some(message_id) = goal.message_id.as_deref().filter(|_| goal.turn == 1) else {
        return Ok(false);
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = crate::state::list_queued(&deps.iii, &goal.session_id, timeout).await?;
    Ok(rows.iter().any(|row| row.entry_id == message_id))
}

/// Whether something the chat observes will still report into it. Unreadable
/// is an error here: a goal that waits for nothing would stand for ever.
async fn is_observing(deps: &Deps, last: &TurnRecord) -> Result<bool, HarnessError> {
    let observers = crate::bindings::active_observers(deps, last).await;
    let observers = observers
        .ok_or_else(|| HarnessError::State("could not read what the chat observes".into()))?;
    Ok(!observers.is_empty())
}

/// Once more after a moment: missing the record leaves a goal standing.
async fn read_surely(deps: &Deps, session_id: &str) -> Result<Option<Goal>, HarnessError> {
    match read(deps, session_id).await {
        Err(_) => {
            tokio::time::sleep(CHECK_AGAIN).await;
            read(deps, session_id).await
        }
        read => read,
    }
}

/// The turn completed, and nothing continues it.
async fn go_on_after(deps: &Deps, goal: &Goal, record: &TurnRecord) -> Result<(), HarnessError> {
    let session_id = record.session_id.as_str();
    // What the person writes from here on can answer what the agent asked.
    let ended_at = deps.cancels.tick(None);
    // One job per turn: a redelivered step and another harness come here too.
    let turn_id = record.turn_id.as_str();
    let claimed = update(deps, session_id, |now| match now {
        Some(now)
            if now.id == goal.id && now.is_live() && now.ended_turn.as_deref() != Some(turn_id) =>
        {
            Step::put(Goal {
                ended_turn: Some(turn_id.to_string()),
                ..now.clone()
            })
        }
        _ => Step::Keep,
    })
    .await?;
    let Some(mut goal) = claimed.written() else {
        return Ok(());
    };
    if crate::ask_store::open_count(deps, session_id).await? > 0 {
        return wait_for_answer(deps, &goal, turn_id).await;
    }
    if goal.status == GoalStatus::Waiting {
        match run_again(deps, &goal).await? {
            Some(running) => goal = running,
            None => return Ok(()),
        }
    }
    let text = reply(record);
    let scope = scope(deps, session_id).await;
    loop {
        let checked = check(deps, &goal, &text, &scope).await;
        let asks = checked.as_ref().is_ok_and(|checked| checked.asks);
        if asks && last_written_at(deps, session_id).await > Some(ended_at) {
            // Answered while it was checked: the end of that turn counts.
            return Ok(());
        }
        let now_ms = AgentMessage::now_ms();
        let done = update(deps, session_id, |now| match now {
            Some(now) if goal.is_still(now) => {
                let next = now.after_check(&checked, now_ms);
                let asks = next.status == GoalStatus::Waiting;
                Step::put(Goal {
                    question_at: asks.then_some(ended_at),
                    ..next
                })
            }
            _ => Step::Keep,
        })
        .await?;
        // Stopped, paused, replaced, or a newer turn ended meanwhile.
        let Some(next) = done.written() else {
            return Ok(());
        };
        goal = next;
        if goal.status != GoalStatus::Active {
            say(deps, &goal).await;
        }
        mirror(deps, session_id).await;
        if goal.status != GoalStatus::Active {
            return Ok(());
        }
        if checked.is_ok() {
            break;
        }
        // The same turn again: another one could work past a goal that is met.
        tokio::time::sleep(CHECK_AGAIN).await;
    }
    start_next(deps, &goal, Some(turn_id)).await
}

/// When the person wrote what the chat's last turn took in, if they did and
/// it can be read.
async fn last_written_at(deps: &Deps, session_id: &str) -> Option<i64> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let last = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await;
    last.ok()??.written_at
}

/// Where the look before a next turn ended.
enum Look {
    /// The turn started, or it isn't this job's to start any more.
    Over,
    /// Somebody's message is on its way into the chat, or the last turn's end
    /// into the world: that goes first.
    Arriving,
}

/// Start the goal's next turn, unless something else goes on in the chat.
/// `after`: the finished turn it follows, none when a person let it go on.
///
/// Exactly one follows, because all of it happens under the chat's lock, and
/// the count of turns moves from `goal.turn` to the next in one swap: of two
/// that try, in this process or another, one finds it moved.
pub(super) async fn start_next(
    deps: &Deps,
    goal: &Goal,
    after: Option<&str>,
) -> Result<(), HarnessError> {
    let cfg = deps.cfg().await;
    for _ in 0..ARRIVING_LOOKS {
        let looked = {
            let _guard = deps.locks.guard(&goal.session_id).await;
            Box::pin(start_locked(deps, &cfg, goal, after)).await?
        };
        if let Look::Over = looked {
            mirror(deps, &goal.session_id).await;
            return Ok(());
        }
        tokio::time::sleep(ARRIVING_EVERY).await;
    }
    let message =
        "The goal is paused: messages still wait in this chat, or its last turn did not finish.";
    pause(deps, goal, GoalWhy::MessagesWait, message.into()).await;
    Ok(())
}

/// [`start_next`] under the session's lock.
async fn start_locked(
    deps: &Deps,
    cfg: &WorkerConfig,
    goal: &Goal,
    after: Option<&str>,
) -> Result<Look, HarnessError> {
    let session_id = goal.session_id.as_str();
    let timeout = cfg.session_timeout_ms;
    let Some(last) = crate::state::get_turn(&deps.iii, session_id, timeout).await? else {
        return Err(HarnessError::State(
            "the chat has no turn to go on from".into(),
        ));
    };
    let ended = last.status.is_terminal() && !last.continues;
    if !ended || after.is_some_and(|turn_id| turn_id != last.turn_id) {
        // Its end is looked at in its turn.
        return Ok(Look::Over);
    }
    if last.owes_completion
        || deps.arriving.contains(session_id)
        || waits_in_queue(deps, session_id, timeout).await?
    {
        return Ok(Look::Arriving);
    }
    // Said in this process before the stop is written anywhere.
    let stopped = |goal: &Goal| deps.cancels.stopped_since(session_id, Some(goal.asked_at));
    if let Some(stopped_at) = stopped(goal) {
        stop(deps, session_id, stopped_at, None).await;
        return Ok(Look::Over);
    }
    if after.is_none() && is_observing(deps, &last).await? {
        return Ok(Look::Over);
    }
    if crate::ask_store::open_count(deps, session_id).await? > 0 {
        wait_for_answer(deps, goal, &last.turn_id).await?;
        return Ok(Look::Over);
    }
    let Some(stored) = deps.session().await.stored(session_id).await? else {
        return Ok(Look::Over);
    };
    send::ensure_writable(&stored.metadata, session_id)?;
    if wanted_harness(None, Some(session_id), Some(&stored))? != III {
        return Err(HarnessError::InvalidRequest(
            "another harness runs the chat now".into(),
        ));
    }
    let picked = crate::functions::resume::Picked::default();
    let options = send::next_turn_options(deps, cfg, &last, &picked).await?;
    let counted = update(deps, session_id, |now| match now {
        Some(now) if goal.is_still(now) => Step::put(Goal {
            turn: now.turn + 1,
            // Also when a person let it go on before a job took that end.
            ended_turn: Some(last.turn_id.clone()),
            followed_turn: Some(last.turn_id.clone()),
            ..now.clone()
        }),
        _ => Step::Keep,
    })
    .await?;
    let Some(goal) = counted.written() else {
        return Ok(Look::Over);
    };
    let message = AgentMessage::User(UserMessage {
        role: UserRoleTag::User,
        content: vec![ContentBlock::text(next_message(&goal))],
        timestamp: AgentMessage::now_ms(),
    });
    let origin = json!({ ORIGIN_KEY: {
        "id": goal.id, "turn": goal.turn, "max_turns": goal.max_turns,
    } });
    let entry_id = format!("e_{}_turn_{}", goal.id, goal.turn);
    let delivery = Delivery {
        channel: DeliveryChannel::Notification,
        continuation_entry_id: None,
        message: &message,
        entry_id: Some(&entry_id),
        origin: Some(&origin),
        lineage: &TurnLineage::default(),
        caller_holds_session_lock: true,
        skills_explicit: false,
        // No person's: it must not count as their word after a stop.
        written_at: None,
        keyed: false,
        // After a restart the goal itself is paused.
        hold_on_restart: false,
        after_turn: false,
        inherits_prompt: true,
        budget_ledger: None,
        voice: None,
        spoken: false,
    };
    let (started, _) = boxed(|| send::deliver(deps, cfg, session_id, options, delivery)).await?;
    // A stop ends the goal first and looks for a running turn then; here the
    // turn is written first and the goal looked at then. So one of the two
    // sees the other, however close they come.
    let gone = matches!(read(deps, session_id).await, Ok(None));
    if gone || stopped(&goal).is_some() {
        abort(deps, session_id, &started.turn_id, timeout).await?;
    }
    Ok(Look::Over)
}

/// [`start_next`] of a goal a person let go on, in the background.
pub(super) fn start_resumed(deps: &Deps, goal: Goal) {
    let deps = deps.clone();
    tokio::spawn(async move {
        let _working = deps.goals.working.enter(&goal.session_id);
        if let Err(error) = start_next(&deps, &goal, None).await {
            pause(&deps, &goal, GoalWhy::NotStarted, not_started(&error)).await;
        }
    });
}

/// Whether a message for the model waits in the chat's queue.
async fn waits_in_queue(deps: &Deps, session_id: &str, timeout: u64) -> Result<bool, HarnessError> {
    let rows = crate::state::list_queued(&deps.iii, session_id, timeout).await?;
    let silent = |message: &AgentMessage| matches!(message, AgentMessage::Custom(_));
    Ok(rows.iter().any(|row| !silent(&row.message)))
}

/// Stop the turn just started, before its first step can run: that needs the
/// lock the caller holds.
async fn abort(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    timeout: u64,
) -> Result<(), HarnessError> {
    let stored = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    let Some(mut turn) = stored.filter(|turn| turn.turn_id == turn_id) else {
        return Ok(());
    };
    if turn.status.is_terminal() {
        return Ok(());
    }
    let asked_at = deps.cancels.tick(turn.written_at);
    deps.cancels.stop(turn_id, asked_at);
    turn.abort = true;
    turn.stopped_at = turn.stopped_at.max(Some(asked_at));
    turn.updated_at = AgentMessage::now_ms();
    crate::state::put_turn(&deps.iii, &turn, timeout).await
}

/// What the agent reads at the start of a turn the goal starts.
fn next_message(goal: &Goal) -> String {
    let found = match &goal.last_check {
        Some(check) => format!(
            "The goal is not met yet. The last check said: {}",
            sentence(&check.reason)
        ),
        None => "The goal is not met yet.".to_string(),
    };
    format!(
        "{found}\n\nGo on until it is met:\n{}\n\nThis is turn {} of {}. {HOW_TO_END}",
        head(&goal.objective, REMINDED_CHARS),
        goal.turn,
        goal.max_turns,
    )
}

/// How the agent has to end a turn, so that a check can tell.
pub(super) const HOW_TO_END: &str = "The check reads only the end of your last reply. So end the turn by showing there what proves that the goal is met, such as the output of a command, or by saying plainly what is still missing. Ask the person only what they alone can decide, and then end with that question.";

/// The goal waits for the person: `goal` as read before. `after`: the ended
/// turn it waits behind, none while that turn is only parked.
async fn wait(
    deps: &Deps,
    goal: &Goal,
    why: GoalWhy,
    after: Option<&str>,
) -> Result<(), HarnessError> {
    let message = match why {
        GoalWhy::Permission => "The goal waits for your permission.",
        _ => WAITS_FOR_ANSWER,
    };
    let done = update(deps, &goal.session_id, |now| match now {
        Some(now)
            if goal.is_still(now)
                && ((now.status, now.why) != (GoalStatus::Waiting, Some(why))
                    || now.question_at.is_some()) =>
        {
            let ended_turn = after.map(str::to_string).or(now.ended_turn.clone());
            Step::put(Goal {
                ended_turn,
                question_at: None,
                ..now.because(GoalStatus::Waiting, why, message)
            })
        }
        _ => Step::Keep,
    })
    .await?;
    if let Some(waiting) = done.written() {
        say(deps, &waiting).await;
        mirror(deps, &waiting.session_id).await;
    }
    Ok(())
}

/// [`wait`] for the chat's open cards after its last turn, `turn_id`. The last
/// card can close just before that is written.
async fn wait_for_answer(deps: &Deps, goal: &Goal, turn_id: &str) -> Result<(), HarnessError> {
    wait(deps, goal, GoalWhy::Question, Some(turn_id)).await?;
    pause_unanswered(deps, &goal.session_id).await
}

/// A card of the chat closed without an answer, so no turn follows it. A goal
/// that waited for it pauses: whether to go on without is the person's to say.
pub(crate) fn unanswered(deps: &Deps, session_id: &str) {
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move {
        if let Err(error) = pause_unanswered(&deps, &session_id).await {
            tracing::warn!(session_id, %error, "a goal still waits for an answer that won't come");
        }
    });
}

async fn pause_unanswered(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let waiting = read(deps, session_id)
        .await?
        // A question in a reply is on no card.
        .filter(|goal| goal.status == GoalStatus::Waiting && goal.why == Some(GoalWhy::Question))
        .filter(|goal| goal.question_at.is_none());
    let Some(goal) = waiting else {
        return Ok(());
    };
    if crate::ask_store::open_count(deps, session_id).await? > 0 {
        return Ok(());
    }
    // An answer starts its turn before its card closes: that turn's end counts.
    let timeout = deps.cfg().await.session_timeout_ms;
    let last = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    let is_last = |last: &TurnRecord| {
        last.status.is_terminal() && goal.ended_turn.as_deref() == Some(last.turn_id.as_str())
    };
    if last.as_ref().is_some_and(is_last) {
        let message =
            "The goal is paused: its question was closed without an answer. Resume it to go on.";
        pause(deps, &goal, GoalWhy::Question, message.into()).await;
    }
    Ok(())
}

/// The person answered: a goal that waited runs again. The goal as it runs,
/// also when somebody else wrote that first; `None` when it moved on.
async fn run_again(deps: &Deps, goal: &Goal) -> Result<Option<Goal>, HarnessError> {
    let done = update(deps, &goal.session_id, |now| match now {
        Some(now) if goal.is_still(now) => Step::put(now.active()),
        _ => Step::Keep,
    })
    .await?;
    let running = done
        .after
        .filter(|now| done.changed || goal.active().is_still(now));
    if let Some(goal) = running.as_ref().filter(|_| done.changed) {
        say(deps, goal).await;
        mirror(deps, &goal.session_id).await;
    }
    Ok(running)
}

/// The turn is parked on a permission: its goal waits, and says so.
pub(crate) fn parked(deps: &Deps, record: &TurnRecord) {
    if !record.calls.values().any(|call| call.held_by.is_some()) {
        return;
    }
    let (deps, record) = (deps.clone(), record.clone());
    tokio::spawn(async move {
        let waits = async {
            match read(&deps, &record.session_id).await? {
                Some(goal)
                    if goal.status == GoalStatus::Active
                        && goal.is_worked_on_by(&record)
                        // Said too late: that turn ended already.
                        && goal.ended_turn.as_ref() != Some(&record.turn_id) =>
                {
                    match is_unread(&deps, &goal).await? {
                        true => Ok(()),
                        false => wait(&deps, &goal, GoalWhy::Permission, None).await,
                    }
                }
                _ => Ok::<_, HarnessError>(()),
            }
        };
        if let Err(error) = waits.await {
            tracing::debug!(session_id = %record.session_id, %error, "a goal does not say that it waits");
        }
    });
}

/// The person answered a card or a permission of the chat: a goal that waited
/// for it runs again. Only what it shows: the turn's end is what drives it.
pub(crate) fn goes_on(deps: &Deps, session_id: &str) {
    runs_unless_it_asks(deps, session_id, None);
}

/// [`goes_on`] for a message the person wrote at `written_at`, which can answer
/// a question the agent asked in its reply.
pub(crate) fn person_wrote(deps: &Deps, session_id: &str, written_at: i64) {
    runs_unless_it_asks(deps, session_id, Some(written_at));
}

fn runs_unless_it_asks(deps: &Deps, session_id: &str, written_at: Option<i64>) {
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move {
        let runs = async {
            match read(&deps, &session_id).await? {
                // A message answers no card, and a card no question in a reply.
                Some(goal)
                    if goal.status == GoalStatus::Waiting
                        && goal.question_at.is_some() == written_at.is_some()
                        && !goal.still_asks(written_at) =>
                {
                    run_again(&deps, &goal).await.map(|_| ())
                }
                _ => Ok::<_, HarnessError>(()),
            }
        };
        if let Err(error) = runs.await {
            tracing::debug!(session_id, %error, "a goal still says that it waits");
        }
    });
}
