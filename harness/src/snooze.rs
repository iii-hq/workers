//! A snoozed conversation comes back by itself when it needs the person:
//! something waits on them, its turn failed and none follows, or they write in
//! it. `session-manager` keeps the snooze; what needs the person only the
//! harness knows.

use std::time::Duration;

use serde_json::Value;

use crate::clients::session::UNSNOOZE;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

/// The session metadata key of a snooze (`session::snooze`).
const SNOOZED_KEY: &str = "snoozed";

/// The pauses before a wake that failed is tried again; then it is given up.
/// A session-manager that restarts is back within them.
#[cfg(not(test))]
const AGAIN_AFTER: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(10),
    Duration::from_secs(60),
];
#[cfg(test)]
const AGAIN_AFTER: [Duration; 3] = [Duration::from_millis(10); 3];

/// Whether the session itself is asleep at `now` (epoch ms), as
/// `session-manager` counts it: marked, and its `until` is ahead or absent. A
/// sub-agent or a side chat is never marked; it sleeps with its main
/// conversation.
pub(crate) fn is_asleep(metadata: &serde_json::Map<String, Value>, now: i64) -> bool {
    let Some(snoozed) = metadata.get(SNOOZED_KEY) else {
        return false;
    };
    snoozed["at"].is_i64() && snoozed["until"].as_i64().is_none_or(|until| until > now)
}

/// A turn of the session has just failed, and no queued message follows it at
/// once: its conversation wakes, also when it was one of its side chats. An
/// observer that may start a turn later holds nothing back. Called where a turn
/// ends, not where its status is written: that is written again whenever
/// somebody asks, and an old failure ends no later snooze.
pub(crate) fn turn_failed(deps: &Deps, session_id: &str) {
    end(deps, session_id, Some(AgentMessage::now_ms()), true);
}

/// End the snooze of a main conversation. With `since` (epoch ms) one that
/// began later stays: a question that was open when the person said "later"
/// does not bring it back.
pub(crate) fn wake(deps: &Deps, session_id: &str, since: Option<i64>) {
    end(deps, session_id, since, false);
}

/// In the background: nobody waits for it, and a session-manager without snooze
/// has none to end. One that is away for a moment is asked again.
fn end(deps: &Deps, session_id: &str, since: Option<i64>, of_a_turn: bool) {
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    let asked_at = AgentMessage::now_ms();
    tokio::spawn(async move {
        let mut failed = None;
        for again in std::iter::once(None).chain(AGAIN_AFTER.map(Some)) {
            let mut since = since;
            if let Some(pause) = again {
                tokio::time::sleep(pause).await;
                // The person may have put it to sleep since.
                since = since.or(Some(asked_at));
            }
            if deps.function_known_absent(UNSNOOZE).await {
                continue;
            }
            match ask(&deps, &session_id, since, of_a_turn).await {
                Ok(()) => return,
                Err(error) if is_final(&error) => {
                    tracing::debug!(%session_id, %error, "there is no snooze to end");
                    return;
                }
                Err(error) => failed = Some(error),
            }
        }
        if let Some(error) = failed {
            tracing::warn!(%session_id, %error, "a snoozed conversation may still be asleep though it needs the person");
        }
    });
}

async fn ask(
    deps: &Deps,
    session_id: &str,
    since: Option<i64>,
    of_a_turn: bool,
) -> Result<(), HarnessError> {
    let session = deps.session().await;
    if !of_a_turn {
        return session.unsnooze(session_id, since).await;
    }
    let Some(stored) = session.stored(session_id).await? else {
        return Ok(());
    };
    let text = |key: &str| {
        let value = stored.metadata.get(key).and_then(Value::as_str);
        value.filter(|value| !value.is_empty())
    };
    // A sub-agent's failure is its parent's to deal with.
    if text("parent_session_id").is_some() {
        return Ok(());
    }
    let conversation = text(crate::side_chat::SIDE_CHAT_OF).unwrap_or(session_id);
    session.unsnooze(conversation, since).await
}

/// Whether session-manager answered, and would answer the same again.
pub(crate) fn is_final(error: &HarnessError) -> bool {
    let error = error.to_string();
    ["session/not_found", "session/invalid_request"]
        .iter()
        .any(|code| error.contains(code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn asleep_until_its_time_or_without_one_for_good() {
        let asleep =
            |snoozed: Value| is_asleep(json!({ "snoozed": snoozed }).as_object().unwrap(), 10);
        assert!(asleep(json!({ "at": 1, "until": 11 })));
        assert!(!asleep(json!({ "at": 1, "until": 10 })));
        assert!(asleep(json!({ "at": 1 })));
        for other in [json!(null), json!(true), json!({ "until": 11 })] {
            assert!(!asleep(other));
        }
        assert!(!is_asleep(&serde_json::Map::new(), 10));
    }

    #[test]
    fn only_an_answer_that_stays_the_same_is_final() {
        let error = |message: &str| {
            HarnessError::Dependency(format!("session::unsnooze: remote error (E): {message}"))
        };
        assert!(is_final(&error(
            "session/not_found: session s does not exist"
        )));
        assert!(is_final(&error("session/invalid_request: a sub-agent")));
        assert!(!is_final(&error("session/storage: disk full")));
        assert!(!is_final(&error("invocation timed out")));
    }
}
