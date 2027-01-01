//! The chat list needs the time before a quiet run, even on a first visit.
//! Only cron knows which answer was quiet. Leave the transcript and the
//! session's own clock alone.

use std::time::Duration;

use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};

pub(crate) async fn read(bus: &dyn Bus, session_id: &str, timeout: Duration) -> Option<Value> {
    let request = json!({ "session_id": session_id });
    let reply = bus
        .call(Outgoing::new("session::get", request, timeout))
        .await
        .ok()?;
    if reply.is_null() {
        return Some(Value::Null); // A new chat.
    }
    reply
        .get("meta")
        .filter(|meta| meta["session_id"] == session_id)
        .cloned()
}

/// The schedule a chat belongs to: its lasting one, or one made for a single run.
fn schedule_of(chat: &Value) -> Option<&str> {
    let metadata = &chat["metadata"];
    metadata["cron_schedule"]
        .as_str()
        .or_else(|| metadata["cron_schedule_run"].as_str())
}

fn mark(before: &Value, after: &Value, messages: &[Value]) -> Option<Value> {
    let schedule = schedule_of(after)?;
    if after["status"] != "done" || !after["status_reason"].is_null() {
        return None;
    }
    let through = after["updated_at"].as_i64()?;
    let created = after["created_at"].as_i64()?;
    let (previous, count, awaiting) = if before.is_null() {
        (created, 0, false)
    } else {
        if schedule_of(before) != Some(schedule)
            || before["created_at"] != created
            || before["status"] == "working"
            // This finish took the failure's place in the list. It stays unread,
            // so that somebody comes and sees it.
            || before["status"] == "error"
        {
            return None;
        }
        let updated = before["updated_at"].as_i64()?;
        let quiet = &before["metadata"]["quiet_turn"];
        let carried = quiet["through"] == updated && before["status"] == "done";
        let previous = if carried {
            quiet["previous"].as_i64()?
        } else {
            updated
        };
        let awaiting = (before["status"] == "done" && before["status_reason"] == "awaiting answer")
            || (carried && quiet["awaiting_answer"] == true);
        (previous, before["message_count"].as_u64()?, awaiting)
    };
    // The last user message was our prompt (answered checked that). If
    // someone wrote between the first read and the send, keep their place.
    let prompt = messages
        .iter()
        .rposition(|m| m["message"]["role"] == "user")?;
    let added = messages[prompt..]
        .iter()
        .filter(|m| m["message"].is_object())
        .count();
    if after["message_count"].as_u64()?.checked_sub(count)? != added as u64
        || previous < created
        || previous > through
    {
        return None;
    }
    let mut mark = json!({ "previous": previous, "through": through });
    if awaiting {
        mark["awaiting_answer"] = json!(true);
    }
    Some(mark)
}

pub(crate) async fn remember(
    bus: &dyn Bus,
    before: &Value,
    after: &Value,
    messages: &[Value],
    timeout: Duration,
) {
    if let Some(mark) = mark(before, after, messages) {
        let patch = json!({
            "session_id": after["session_id"],
            "set": { "quiet_turn": mark },
            "touch": false,
        });
        // A later message makes the mark stale, even if the patch lands last.
        let _ = bus
            .call(Outgoing::new("session::patch-meta", patch, timeout))
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_repeated_quiet_runs_keep_the_last_real_activity() {
        let messages = [
            json!({"message":{"role":"user"}}),
            json!({"message":{"role":"assistant"}}),
        ];
        let mut chat = json!({
            "created_at": 1, "updated_at": 5, "status": "done", "message_count": 2,
            "metadata": { "cron_schedule": "s" }
        });
        let first = mark(&Value::Null, &chat, &messages).unwrap();
        assert_eq!(first, json!({"previous":1, "through":5}));
        chat["metadata"]["quiet_turn"] = first;
        let mut next = chat.clone();
        next["updated_at"] = json!(10);
        next["message_count"] = json!(4);
        assert_eq!(mark(&chat, &next, &messages).unwrap()["previous"], 1);
        chat["status_reason"] = json!("awaiting answer");
        let question = mark(&chat, &next, &messages).unwrap();
        assert_eq!(question["awaiting_answer"], true);
        chat["status_reason"] = Value::Null;
        chat["metadata"]["quiet_turn"]["awaiting_answer"] = json!(true);
        assert_eq!(
            mark(&chat, &next, &messages).unwrap()["awaiting_answer"],
            true
        );
        chat["updated_at"] = json!(7);
        assert!(mark(&chat, &next, &messages).unwrap()["awaiting_answer"].is_null());
        assert_eq!(mark(&chat, &next, &messages).unwrap()["previous"], 7);
        next["message_count"] = json!(5);
        assert!(mark(&chat, &next, &messages).is_none());
    }

    #[test]
    fn a_quiet_run_does_not_hide_the_failure_before_it() {
        let messages = [
            json!({"message":{"role":"user"}}),
            json!({"message":{"role":"assistant"}}),
        ];
        let chat = |status: &str, at: i64, count: u64| {
            json!({
                "created_at": 1, "updated_at": at, "status": status, "message_count": count,
                "metadata": { "cron_schedule": "s", "quiet_turn": { "previous": 1, "through": 5 } }
            })
        };
        let (failed, next) = (chat("error", 10, 4), chat("done", 20, 6));
        assert_eq!(mark(&failed, &next, &messages), None);
        // The one after it is quiet again, and leaves that finish unread.
        let later = mark(&next, &chat("done", 30, 8), &messages).unwrap();
        assert_eq!(later, json!({"previous":20, "through":30}));
    }

    #[test]
    fn a_chat_made_for_one_quiet_run_is_marked_too() {
        let messages = [
            json!({"message":{"role":"user"}}),
            json!({"message":{"role":"assistant"}}),
        ];
        let chat = json!({
            "created_at": 1, "updated_at": 5, "status": "done", "message_count": 2,
            "metadata": { "cron_schedule_run": "s" }
        });
        let quiet = mark(&Value::Null, &chat, &messages).unwrap();
        assert_eq!(quiet, json!({"previous":1, "through":5}));
    }
}
