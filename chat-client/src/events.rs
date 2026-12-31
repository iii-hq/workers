//! `chat-client::on-event`: what a page of this machine observes.
//!
//! Args `{ types? }` narrow by the event's `type`. The messages in it are
//! already opened, so it is private and its payload stays out of the traces
//! ([`crate::disable_trace_payloads`]).

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, Match, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::chat::Status;
use crate::saved::LaterView;
use crate::view::{MessageView, PersonRef, PersonView};

pub const ON_EVENT: &str = "chat-client::on-event";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEvent {
    /// Where this machine stands changed.
    Status { status: Box<Status> },
    /// Conversations, unread counts, people or waiting machines changed: read them again.
    Lists,
    /// These messages are new or changed; `gone` are no longer there.
    Messages {
        conversation: String,
        messages: Vec<MessageView>,
        gone: Vec<String>,
    },
    /// Too many messages at once: read the conversation again.
    Reload { conversation: String },
    /// A machine asks to read this person's chat (`waiting`), or reads it from now on, let in from elsewhere.
    Machine { name: String, waiting: bool },
    /// The team's emoji are others: read them again.
    Emoji,
    /// What this person keeps for themselves is another under these keys: what is starred, saved or begun. Without keys:
    /// under many of them. The lists change with `star:`, `section:`, `level:` and `draft:`, and their counts with
    /// `remind:`, `activity_seen` and `prefs`; read only that of the conversations again.
    Personal { keys: Vec<String> },
    /// Somebody is writing.
    Typing {
        conversation: String,
        thread: Option<String>,
        person: PersonRef,
    },
    /// Somebody speaks into this machine for a message (`chat-client::voice::begin`).
    Voice {
        id: String,
        /// Rises with each event of a recording. The engine may bring them in another order: one that is lower than
        /// the last came late, and says what is over.
        seq: u64,
        /// What was heard so far. Empty when nobody listens.
        words: String,
        seconds: u32,
        /// How loud it is now, 0 to 100.
        level: u8,
    },
    /// What agents wrote there for the person to send is another: read `chat-client::held::list` again.
    Held {
        conversation: String,
        thread: Option<String>,
    },
    /// These came or went, or say something else of themselves: put them in the place of those with the same names.
    /// Nothing else changed.
    People { people: Vec<PersonView> },
    /// A message came just now that the person wants to be told of, and it is none of their quiet hours.
    Arrived {
        conversation: String,
        /// The conversation, as a notification names it.
        title: String,
        message: Box<MessageView>,
        /// The person wants to hear it, too.
        sound: bool,
    },
    /// The time of a reminder has come, and it is none of the person's quiet hours. It stands in Later until they are
    /// done with it.
    Reminded {
        item: Box<LaterView>,
        /// The person wants to hear it, too.
        sound: bool,
    },
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct EventArgs {
    /// Of `status`, `lists`, `messages`, `reload`, `machine`, `emoji`, `personal`, `typing`, `voice`, `held`, `people`, `arrived`, `reminded`. Left out: every one.
    #[serde(default)]
    types: Option<Vec<String>>,
}

fn wants(args: &Value, event: &Value) -> bool {
    match args.get("types").and_then(Value::as_array) {
        None => true,
        Some(types) => types.iter().any(|t| *t == event["type"]),
    }
}

pub fn register(iii: &IIIClient) {
    iii.on_observation_match_for(
        ON_EVENT,
        Match::predicate(|observer, call| wants(observer.args_value(), &call.input)),
    );
    let format = serde_json::to_value(schemars::schema_for!(ChatEvent)).unwrap_or(Value::Null);
    iii.register_function(
        ON_EVENT,
        RegisterFunction::new(Ok::<Value, Error>)
            .description("What is new in the team's chat on this machine. Observe it with args { types? }: status, lists, messages, reload, machine, emoji, personal, typing, voice, held, people, arrived, reminded. The event is in `input`.")
            .request_format(format.clone())
            .response_format(format)
            .args_format::<EventArgs>()
            .metadata(json!({ "title": "Something happened in the chat", "trace_hidden": true }))
            .private(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_choose_by_type() {
        let event = json!(ChatEvent::Lists);
        assert!(wants(&json!({}), &event));
        assert!(wants(&Value::Null, &event));
        assert!(wants(&json!({ "types": ["lists", "typing"] }), &event));
        assert!(!wants(&json!({ "types": ["typing"] }), &event));
    }
}
