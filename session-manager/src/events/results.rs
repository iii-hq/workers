//! `session::on-result-brief`: a tool result was stored or changed, a long one
//! as its brief.
//!
//! `session::on-message-added` carries a result whole to every window that
//! shows the session, though most show it as one closed row. This event is
//! the same news with what such a row needs, in the shape of an item of
//! `session::messages-tail`. An observer takes the results of the functions
//! it names from here and leaves those out of the other two.
//!
//! The [`Emitter`](super::Emitter) makes it from the events that pass through
//! it, as it does `session::on-message-streamed`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{EmittableEvent, SessionEvent, WithSessionMetadata, change_id};
use crate::brief::{self, ResultBrief};
use crate::pagination::elide_message;
use crate::types::{AgentMessage, JsonMap};

pub const ON_RESULT_BRIEF_FN: &str = "session::on-result-brief";

/// `session::on-result-brief`: a function result was appended, or its content
/// changed. Whole when it is short or failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResultBriefEvent {
    /// This change: session, entry and revision, `s_1/e_7:0`. The same when it
    /// is delivered again.
    pub event_id: String,
    pub session_id: String,
    pub entry_id: String,
    /// The entry before it, on an appended result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// The `function_result` message; with `elided`, `content` is empty and
    /// `details` is null.
    pub message: AgentMessage,
    /// True when `brief` stands in for the message's content and details:
    /// `session::messages-range` returns the whole entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elided: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<ResultBrief>,
    /// The message's revision, on a changed result; an appended one has 0.
    /// Consumers keep the highest.
    pub revision: u64,
    /// Writer-supplied correlation (e.g. `{ turn_id }`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<JsonMap>,
    pub timestamp: i64,
}

/// The event for `ev`, when it is about a function result.
pub(super) fn of(ev: &EmittableEvent) -> Option<WithSessionMetadata<ResultBriefEvent>> {
    let (session_id, entry_id, parent_id, message, revision, origin, timestamp) = match &ev.event {
        SessionEvent::MessageAdded(e) => (
            &e.session_id,
            &e.entry_id,
            e.parent_id.clone(),
            e.message.as_ref()?,
            0,
            &e.origin,
            e.timestamp,
        ),
        SessionEvent::MessageUpdated(e) => (
            &e.session_id,
            &e.entry_id,
            None,
            &e.message,
            e.revision,
            &e.origin,
            e.timestamp,
        ),
        _ => return None,
    };
    if !matches!(message, AgentMessage::FunctionResult { .. }) {
        return None;
    }
    let brief = brief::of(message);
    let mut message = message.clone();
    if brief.is_some() {
        elide_message(&mut message);
    }
    Some(WithSessionMetadata {
        event: ResultBriefEvent {
            event_id: change_id(session_id, entry_id, revision),
            session_id: session_id.clone(),
            entry_id: entry_id.clone(),
            parent_id,
            message,
            elided: brief.is_some().then_some(true),
            brief,
            revision,
            origin: origin.clone(),
            timestamp,
        },
        session_metadata: ev.session_metadata.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::recording::RecordingDeliverer;
    use crate::events::{
        Emitter, EventKind, MessageAddedEvent, MessageUpdatedEvent, ON_MESSAGE_ADDED_FN,
    };
    use serde_json::{Value, json};

    fn result(text: &str, is_error: bool) -> AgentMessage {
        serde_json::from_value(json!({
            "role": "function_result", "function_call_id": "c1", "function_id": "shell::exec",
            "content": [{ "type": "text", "text": text }], "details": { "exit_code": 0 },
            "is_error": is_error, "timestamp": 1
        }))
        .unwrap()
    }

    fn added(message: Option<AgentMessage>) -> EmittableEvent {
        EmittableEvent {
            event: SessionEvent::MessageAdded(MessageAddedEvent {
                session_id: "s_1".into(),
                entry_id: "e_1".into(),
                parent_id: Some("e_0".into()),
                message,
                custom: None,
                origin: json!({ "turn_id": "t_1" }).as_object().cloned(),
                sender: None,
                timestamp: 9,
            }),
            session_metadata: json!({ "owner": "u_1" }).as_object().cloned(),
        }
    }

    fn updated(message: AgentMessage) -> EmittableEvent {
        EmittableEvent {
            event: SessionEvent::MessageUpdated(MessageUpdatedEvent {
                session_id: "s_1".into(),
                entry_id: "e_1".into(),
                message,
                revision: 3,
                origin: None,
                timestamp: 9,
            }),
            session_metadata: None,
        }
    }

    fn long() -> String {
        format!("Compiling\n{}Finished", "a line\n".repeat(1_000))
    }

    #[test]
    fn a_long_result_comes_as_its_brief() {
        let event = of(&added(Some(result(&long(), false)))).expect("an event");
        let sent = serde_json::to_value(&event).unwrap();
        assert_eq!(sent["event_id"], "s_1/e_1:0");
        assert_eq!(sent["parent_id"], "e_0");
        assert_eq!(sent["revision"], 0);
        assert_eq!(sent["origin"]["turn_id"], "t_1");
        assert_eq!(sent["session_metadata"]["owner"], "u_1");
        // What an observer filters on, and what pairs it with its call.
        assert_eq!(sent["message"]["function_id"], "shell::exec");
        assert_eq!(sent["message"]["function_call_id"], "c1");
        assert_eq!(sent["message"]["content"], json!([]));
        assert_eq!(sent["message"]["details"], Value::Null);
        assert_eq!(sent["elided"], true);
        assert_eq!(
            sent["brief"]["content"][0]["text"],
            "Compiling\n…\nFinished"
        );
        assert_eq!(sent["brief"]["details"]["exit_code"], 0);
        assert!(sent.to_string().len() < 620, "{sent}");

        // As a changed one: the revision says which is newer.
        let sent = serde_json::to_value(of(&updated(result(&long(), false)))).unwrap();
        assert_eq!(sent["event_id"], "s_1/e_1:3");
        assert_eq!(sent["revision"], 3);
        assert!(sent.get("parent_id").is_none());
        assert_eq!(sent["elided"], true);
    }

    #[test]
    fn a_short_or_failed_result_comes_whole() {
        for message in [result("ok", false), result(&long(), true)] {
            for ev in [added(Some(message.clone())), updated(message.clone())] {
                let event = of(&ev).expect("an event").event;
                assert_eq!(event.message, message);
                assert!(event.elided.is_none() && event.brief.is_none());
            }
        }
    }

    #[test]
    fn nothing_else_is_a_result() {
        let user = serde_json::from_value(json!({
            "role": "user", "content": [{ "type": "text", "text": long() }], "timestamp": 1
        }))
        .unwrap();
        assert!(of(&added(Some(user))).is_none());
        assert!(of(&added(None)).is_none());
    }

    /// The whole copy goes to who observes that, and the brief beside it.
    #[tokio::test]
    async fn it_is_sent_only_while_observed_and_changes_nothing_else() {
        let ev = added(Some(result(&long(), false)));
        for observed in [
            vec![ON_MESSAGE_ADDED_FN],
            vec![ON_RESULT_BRIEF_FN],
            vec![ON_MESSAGE_ADDED_FN, ON_RESULT_BRIEF_FN],
        ] {
            let deliverer = RecordingDeliverer::observing(&observed);
            let emitter = Emitter::new(deliverer.clone());
            assert!(emitter.wants(EventKind::MessageAdded));
            assert_eq!(
                emitter.wants(EventKind::MessageUpdated),
                observed.contains(&ON_RESULT_BRIEF_FN)
            );
            emitter.emit_all(std::slice::from_ref(&ev)).await;
            let mut called = deliverer.functions();
            called.sort();
            assert_eq!(called, observed);
            for (id, payload) in deliverer.seen.lock().unwrap().iter() {
                if id == ON_MESSAGE_ADDED_FN {
                    assert_eq!(payload, &ev.payload());
                }
            }
        }
    }
}
