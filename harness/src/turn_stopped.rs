//! What the transcript says about a stopped run: the `stopped` notice every
//! stop leaves, and the entry that says which chat did it. A person's stop has
//! no such entry.

use serde_json::{Value, json};

use crate::calling_chat::Sender;
use crate::clients::SessionClient;

/// `{ "turn_id", "stopped_by": { kind, session_id, title } }`.
pub const TURN_STOPPED: &str = "turn_stopped";

/// The `stopped` notice of a run in `session_id`.
pub(crate) fn notice(session_id: &str, stopped_by: Option<&Sender>) -> Value {
    json!({ "reason": "stopped", "message": format!("stopped by {}.", who(session_id, stopped_by)) })
}

/// The `reason` of the run's completion event: `reason`, unless it blames the
/// user for another's stop.
pub(crate) fn reason(session_id: &str, stopped_by: Option<&Sender>, reason: &str) -> String {
    match stopped_by {
        Some(_) if reason == "cancelled by user" => {
            format!("cancelled by {}", who(session_id, stopped_by))
        }
        _ => reason.to_string(),
    }
}

/// Without a name: the entry has it, and it can change.
fn who(session_id: &str, stopped_by: Option<&Sender>) -> &'static str {
    match stopped_by {
        None => "user",
        Some(by) if by.session_id() == Some(session_id) => "this chat's agent",
        Some(_) => "another chat",
    }
}

/// ` by …`: who stopped the run in `session_id`, for the chat that waits for
/// it, which can look the other chat up. Nothing when no chat is known to have:
/// that is the person, a program, or a caller that could not be looked up.
pub(crate) fn child_stopped_by(session_id: &str, stopped_by: Option<&Sender>) -> String {
    match stopped_by.map(Sender::session_id) {
        None => String::new(),
        Some(Some(by)) if by == session_id => " by its own agent".into(),
        Some(Some(by)) => format!(" by another chat (session {by})"),
        Some(None) => " by someone else".into(),
    }
}

/// Write the entry of `turn_id`, once however often it is asked for: its id
/// is made from the turn. Best effort, as the notice is; the turn record keeps
/// the name either way.
pub(crate) async fn append(
    session: &SessionClient,
    session_id: &str,
    turn_id: &str,
    stopped_by: Option<&Sender>,
) {
    let Some(stopped_by) = stopped_by else {
        return;
    };
    let written = session
        .append_custom(
            session_id,
            TURN_STOPPED,
            json!({ "turn_id": turn_id, "stopped_by": stopped_by }),
            &format!("e_{turn_id}_stopped_by"),
            Some(&json!({ "turn_id": turn_id })),
        )
        .await;
    if let Err(error) = written {
        tracing::warn!(session_id, turn_id, %error, "could not write which chat stopped the turn");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_blames_the_user_only_for_a_stop_of_theirs() {
        let other = Sender::session("s_2", Some("Fix login bug".into()));
        let own = Sender::session("s_1", None);
        for (by, said) in [
            (None, "user"),
            (Some(&other), "another chat"),
            (Some(&own), "this chat's agent"),
        ] {
            let notice = notice("s_1", by);
            assert_eq!(notice["reason"], "stopped");
            assert_eq!(notice["message"], format!("stopped by {said}."));
            let ended = reason("s_1", by, "cancelled by user");
            assert_eq!(ended, format!("cancelled by {said}"));
            assert_eq!(reason("s_1", by, "cancelled"), "cancelled");
        }
    }
}
