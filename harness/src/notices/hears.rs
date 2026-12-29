//! What the rest of the harness, `cron` and `session-manager` tell the notices:
//! in the background, so that no turn and no card ever waits for a notice.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, RegisterFunction, Source};
use serde_json::{Map, Value, json};

use super::decide::{Event, Run};
use super::{Kind, limit};
use crate::deps::Deps;
use crate::functions::ext_turn::ExtTurnRecord;
use crate::observed::{Delivered, delivered_event};
use crate::types::message::AgentMessage;
use crate::types::turn::{TurnFailure, TurnRecord, TurnStatus};

/// The observer target of [`RUN_FN`].
pub const ON_RUN_ID: &str = "harness::notices::on-run";
/// Called by `cron` when a schedule's run starts or ends.
const RUN_FN: &str = "cron::on-run";
/// A `cron` that has this one says how a run ended.
const RUNS_FN: &str = "cron::runs::list";
/// The observer target of [`SWITCHED_FN`].
pub const ON_SWITCHED_ID: &str = "harness::notices::on-switched";
/// Called by `notifications` when the person or an agent switched something.
const SWITCHED_FN: &str = "notifications::on-settings-changed";
/// The session metadata key of a schedule's own conversation.
const SCHEDULE_KEY: &str = "cron_schedule";
const ARCHIVED_KEY: &str = "archived_at";
const PARENT_KEY: &str = "parent_session_id";

/// Something heard, before anything was looked up for it.
#[derive(Debug, Clone)]
pub(super) enum Heard {
    Event(Event),
    /// The Needs-you index changed: compare everything with it.
    Waits,
    /// The state was just read.
    Restarted,
    Ended(Ending),
}

/// A turn that ended for good.
#[derive(Debug, Clone)]
pub(super) struct Ending {
    session_id: String,
    turn_id: String,
    kind: Kind,
    at: i64,
    /// The message another harness's turn started with: `/compact` is one there.
    message: Option<String>,
}

/// What a turn's end is worth. `None`: the person stopped it.
fn kind_of(status: TurnStatus, failure: Option<&TurnFailure>) -> Option<Kind> {
    match status {
        TurnStatus::Completed => Some(Kind::Done),
        TurnStatus::Failed if limit::stands_at_one(failure) => Some(Kind::Limit),
        TurnStatus::Failed => Some(Kind::Failed),
        _ => None,
    }
}

/// A turn of iii's own agent ended, and nothing follows it right away. Called
/// where a turn ends: a failure whatever may start another turn later, a turn
/// that is done only when nothing will.
pub(crate) fn turn_ended(deps: &Deps, record: &TurnRecord) {
    let sub_agent = record.parent.is_some() || record.display_parent_session_id.is_some();
    if let Some(kind) = kind_of(record.status, record.failure.as_ref()).filter(|_| !sub_agent) {
        ended(deps, &record.session_id, &record.turn_id, kind, None);
    }
}

/// [`turn_ended`] for a turn another harness ran.
pub(crate) fn foreign_turn_ended(deps: &Deps, record: &ExtTurnRecord) {
    let no_news = record.parent_session_id.is_some() || record.stopping;
    if let Some(kind) = kind_of(record.status, record.failure.as_ref()).filter(|_| !no_news) {
        let message = record.user_entry_id.clone();
        ended(deps, &record.session_id, &record.turn_id, kind, message);
    }
}

fn ended(deps: &Deps, session_id: &str, turn_id: &str, kind: Kind, message: Option<String>) {
    super::hear(
        deps,
        Heard::Ended(Ending {
            session_id: session_id.to_owned(),
            turn_id: turn_id.to_owned(),
            kind,
            at: AgentMessage::now_ms(),
            message,
        }),
    );
}

/// A turn began in the conversation.
pub(crate) fn turn_started(deps: &Deps, session_id: &str) {
    let (chat, at) = (session_id.to_owned(), AgentMessage::now_ms());
    super::hear(deps, Heard::Event(Event::Started { chat, at }));
}

/// The person wrote in the conversation: they know how it ended.
pub(crate) fn person_wrote(deps: &Deps, session_id: &str) {
    let (chat, at) = (session_id.to_owned(), AgentMessage::now_ms());
    super::hear(deps, Heard::Event(Event::Wrote { chat, at }));
}

pub(crate) fn chat_deleted(deps: &Deps, session_id: &str) {
    let chat = session_id.to_owned();
    super::hear(deps, Heard::Event(Event::Deleted { chat }));
}

/// What waits on the person changed.
pub(crate) fn waits_changed(deps: &Deps) {
    super::hear(deps, Heard::Waits);
}

/// The end of a turn with what `session-manager` says of its conversation.
/// `None`: no notice. A conversation that cannot be read is told of as any
/// other.
pub(super) async fn look_up(deps: &Deps, ending: Ending) -> Option<Event> {
    let Ending {
        session_id: chat,
        turn_id,
        kind,
        at,
        message,
    } = ending;
    let session = deps.session().await;
    let metadata = match session.stored(&chat).await {
        Ok(Some(stored)) => stored.metadata,
        Ok(None) => return None,
        Err(error) => {
            tracing::warn!(session_id = %chat, %error, "notices: could not read the conversation of a turn that ended");
            Map::new()
        }
    };
    let text = |key: &str| metadata.get(key).and_then(Value::as_str);
    // A side chat is a part of its conversation, as a sub-agent is.
    if text(PARENT_KEY).is_some_and(|parent| !parent.trim().is_empty())
        || crate::side_chat::side_chat_parent(&metadata).is_some()
    {
        return None;
    }
    if kind == Kind::Limit && limit::carries_on(deps, &chat, &turn_id).await {
        return None;
    }
    if kind == Kind::Done
        && let Some(entry_id) = &message
        && let Ok(Some(message)) = session.message(&chat, entry_id).await
        && crate::compaction::parse_message(&message).is_some()
    {
        return None;
    }
    let schedule = match text(SCHEDULE_KEY) {
        Some(id) if !deps.function_known_absent(RUNS_FN).await => Some(id.to_owned()),
        _ => None,
    };
    let aside = metadata.get(ARCHIVED_KEY).is_some_and(|at| !at.is_null())
        || crate::snooze::is_asleep(&metadata, at);
    Some(Event::Ended {
        chat,
        kind,
        at,
        aside,
        schedule,
    })
}

/// `cron::on-run`'s event: the run began or ended. A fire that was skipped or
/// missed says nothing of the run that may be going on.
fn run_of(function_id: &str, event: &Value) -> Option<(String, Run)> {
    if function_id != RUN_FN {
        // Somebody pointed another function's observer here.
        return None;
    }
    let schedule = event["schedule_id"].as_str()?.to_owned();
    let run = &event["run"];
    let run = match run["status"].as_str()? {
        "running" => Run::Running,
        "ok" => Run::Over {
            quiet: run["quiet"] == json!(true),
        },
        "failed" | "blocked" | "interrupted" => Run::Over { quiet: false },
        _ => return None,
    };
    Some((schedule, run))
}

/// Observe the ends of schedules' runs. The observer stays pending until a
/// `cron` that has them is there.
pub(super) fn register(deps: &Arc<Deps>) {
    let target = deps.clone();
    deps.iii.register_function(
        ON_RUN_ID,
        RegisterFunction::new_async(move |delivered: Delivered<Value>| {
            let deps = target.clone();
            async move {
                // Only the engine's delivery: a direct call could say that a
                // run was quiet.
                let function_id = delivered.function_id.clone();
                let run = crate::needs_you::approvals::is_activation()
                    .then(|| delivered_event(delivered))
                    .flatten()
                    .and_then(|event| run_of(&function_id, &event));
                let heard = run.is_some();
                if let Some((schedule, run)) = run {
                    super::hear(&deps, Heard::Event(Event::Run { schedule, run }));
                }
                Ok::<_, Error>(json!({ "ok": heard }))
            }
        })
        .description(
            "Internal: hold the notice of a schedule's conversation until its run ends, and \
             drop it when the run was quiet (the observer target of cron::on-run).",
        )
        .metadata(json!({ "internal": true })),
    );
    let iii = deps.iii.clone();
    let _observer = crate::observers::keep(move || {
        iii.observe(
            Source::function(RUN_FN).capture([Capture::Output]),
            ON_RUN_ID,
        )
    });
    register_switched(deps);
}

/// Observe what is switched on and off. What it became is asked for then, so
/// nothing in the event is read.
fn register_switched(deps: &Arc<Deps>) {
    let target = deps.clone();
    deps.iii.register_function(
        ON_SWITCHED_ID,
        RegisterFunction::new_async(move |delivered: Delivered<Value>| {
            let deps = target.clone();
            async move {
                let heard = delivered.function_id == SWITCHED_FN
                    && crate::needs_you::approvals::is_activation();
                if heard {
                    super::hear(&deps, Heard::Event(Event::Switched));
                }
                Ok::<_, Error>(json!({ "ok": heard }))
            }
        })
        .description(
            "Internal: take back the notices of what was switched off, and tell of what waits \
             where it was switched on (the observer target of notifications::on-settings-changed).",
        )
        .metadata(json!({ "internal": true })),
    );
    let iii = deps.iii.clone();
    let _observer = crate::observers::keep(move || {
        iii.observe(
            Source::function(SWITCHED_FN).capture([Capture::Output]),
            ON_SWITCHED_ID,
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(code: &str) -> TurnFailure {
        TurnFailure {
            code: code.into(),
            retryable: false,
            details: None,
        }
    }

    #[test]
    fn n1_n3_what_the_end_of_a_turn_is_worth() {
        let limit = failure(crate::accounts::USAGE_LIMIT_CODE);
        let other = failure("harness.turn_internal");
        assert_eq!(kind_of(TurnStatus::Completed, None), Some(Kind::Done));
        assert_eq!(kind_of(TurnStatus::Failed, None), Some(Kind::Failed));
        assert_eq!(
            kind_of(TurnStatus::Failed, Some(&other)),
            Some(Kind::Failed)
        );
        assert_eq!(kind_of(TurnStatus::Failed, Some(&limit)), Some(Kind::Limit));
        assert_eq!(kind_of(TurnStatus::Cancelled, None), None);
        assert_eq!(kind_of(TurnStatus::Running, None), None);
    }

    #[test]
    fn n4_what_cron_says_of_a_run() {
        let said = |run: Value| run_of(RUN_FN, &json!({ "schedule_id": "s", "run": run }));
        let over = |quiet| Some(("s".to_owned(), Run::Over { quiet }));
        assert_eq!(
            said(json!({ "status": "running" })),
            Some(("s".to_owned(), Run::Running))
        );
        assert_eq!(said(json!({ "status": "ok", "quiet": true })), over(true));
        assert_eq!(said(json!({ "status": "ok" })), over(false));
        for status in ["failed", "blocked", "interrupted"] {
            // Never quiet, whatever stands there.
            assert_eq!(
                said(json!({ "status": status, "quiet": true })),
                over(false)
            );
        }
        for status in ["skipped", "missed", "something new"] {
            assert_eq!(said(json!({ "status": status })), None);
        }
        assert_eq!(run_of(RUN_FN, &json!({})), None);
        // Another function's event, whatever stands in it.
        let quiet = json!({ "schedule_id": "s", "run": { "status": "ok", "quiet": true } });
        assert_eq!(run_of("anything::else", &quiet), None);
    }
}
