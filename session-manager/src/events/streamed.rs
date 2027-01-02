//! `session::on-message-streamed`: what a write to a streaming reply changed.
//!
//! A streaming reply is written several times a second, and each
//! `session::on-message-updated` carries all of it: the bytes sent for one
//! reply grow with the square of its length. This event carries the
//! difference to the write before.
//!
//! The [`Emitter`](super::Emitter) works the difference out from the
//! `session::on-message-updated` events that pass through it, so nothing else
//! knows about it: not the write path, not the envelopes between instances.
//! A bridged instance does the same for its own observers, whatever version
//! its main has.

use std::collections::VecDeque;
use std::sync::Mutex;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{EmittableEvent, MessageUpdatedEvent, SessionEvent, WithSessionMetadata, change_id};
use crate::types::{AgentMessage, ContentBlock};

pub const ON_MESSAGE_STREAMED_FN: &str = "session::on-message-streamed";

/// Replies held at once. Only those streaming right now are; one whose writer
/// died stays until this many newer ones have come.
const MAX_HELD: usize = 64;

/// `session::on-message-streamed`: what changed in a reply that is still
/// streaming. The write that ends it calls `session::on-message-updated`
/// alone, with the whole message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MessageStreamedEvent {
    /// This change: session, entry and revision, `s_1/e_7:12`. The same when
    /// it is delivered again.
    pub event_id: String,
    pub session_id: String,
    pub entry_id: String,
    /// The message's revision with these changes.
    pub revision: u64,
    /// The revision `changes` apply to. A consumer that holds another one
    /// missed something: it reads the message (`session::get-message`).
    /// Absent when `changes` holds every block, whatever the consumer has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
    /// How many content blocks the message has now; blocks beyond are gone.
    pub blocks: usize,
    pub changes: Vec<BlockChange>,
    pub timestamp: i64,
}

/// One changed content block, by its place in the message's `content`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum BlockChange {
    /// The `text` of the text or thinking block at `index` goes on.
    Append {
        index: usize,
        /// How long the text was before, in UTF-16 units (a JavaScript
        /// string's `length`): where `append` belongs.
        at: usize,
        append: String,
    },
    /// The block at `index` is new, or not what it was.
    Set { index: usize, block: ContentBlock },
}

struct Held {
    session_id: String,
    entry_id: String,
    revision: u64,
    content: Vec<ContentBlock>,
}

/// The streaming replies as they were last sent, oldest first.
#[derive(Default)]
pub(super) struct Streams {
    held: Mutex<VecDeque<Held>>,
}

impl Streams {
    /// What `ev` changed in a streaming reply; `None` when it is no such
    /// write, or an older one than was already sent.
    pub(super) fn changed(
        &self,
        ev: &EmittableEvent,
    ) -> Option<WithSessionMetadata<MessageStreamedEvent>> {
        let event = match &ev.event {
            SessionEvent::MessageUpdated(event) => event,
            SessionEvent::Deleted(event) => {
                self.lock().retain(|h| h.session_id != event.session_id);
                return None;
            }
            _ => return None,
        };
        Some(WithSessionMetadata {
            event: self.next(event)?,
            session_metadata: ev.session_metadata.clone(),
        })
    }

    /// Nobody observes: hold nothing.
    pub(super) fn forget(&self) {
        self.lock().clear();
    }

    fn next(&self, event: &MessageUpdatedEvent) -> Option<MessageStreamedEvent> {
        let AgentMessage::Assistant {
            content, streaming, ..
        } = &event.message
        else {
            return None;
        };
        let mut held = self.lock();
        let at = held
            .iter()
            .position(|h| h.session_id == event.session_id && h.entry_id == event.entry_id);
        if !streaming {
            if let Some(at) = at {
                held.remove(at);
            }
            return None;
        }
        let (after, changes) = match at {
            Some(at) => {
                let last = &mut held[at];
                // Events of two writes can pass each other on their way here.
                if event.revision <= last.revision {
                    return None;
                }
                let after = last.revision;
                let changes = changes(&last.content, content);
                last.revision = event.revision;
                last.content.clone_from(content);
                (Some(after), changes)
            }
            None => {
                if held.len() == MAX_HELD {
                    held.pop_front();
                }
                held.push_back(Held {
                    session_id: event.session_id.clone(),
                    entry_id: event.entry_id.clone(),
                    revision: event.revision,
                    content: content.clone(),
                });
                (None, changes(&[], content))
            }
        };
        Some(MessageStreamedEvent {
            event_id: change_id(&event.session_id, &event.entry_id, event.revision),
            session_id: event.session_id.clone(),
            entry_id: event.entry_id.clone(),
            revision: event.revision,
            after,
            blocks: content.len(),
            changes,
            timestamp: event.timestamp,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Held>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn changes(before: &[ContentBlock], now: &[ContentBlock]) -> Vec<BlockChange> {
    now.iter()
        .enumerate()
        .filter_map(|(index, block)| match before.get(index) {
            Some(old) if old == block => None,
            Some(old) => Some(match appended(old, block) {
                Some((at, append)) => BlockChange::Append {
                    index,
                    at,
                    append: append.to_string(),
                },
                None => BlockChange::Set {
                    index,
                    block: block.clone(),
                },
            }),
            None => Some(BlockChange::Set {
                index,
                block: block.clone(),
            }),
        })
        .collect()
}

/// Where `now` goes on and with what, when all it does is add to `old`.
fn appended<'a>(old: &ContentBlock, now: &'a ContentBlock) -> Option<(usize, &'a str)> {
    let (old, text) = match (old, now) {
        (ContentBlock::Text { text: old }, ContentBlock::Text { text }) => (old, text),
        (
            ContentBlock::Thinking {
                text: old,
                signature: old_signature,
            },
            ContentBlock::Thinking { text, signature },
        ) if old_signature == signature => (old, text),
        _ => return None,
    };
    let append = text.strip_prefix(old.as_str())?;
    Some((old.encode_utf16().count(), append))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::recording::RecordingDeliverer;
    use crate::events::{Emitter, EventKind, ON_MESSAGE_UPDATED_FN, SessionDeletedEvent};
    use serde_json::{Value, json};

    fn write(entry_id: &str, revision: u64, content: Value, streaming: bool) -> EmittableEvent {
        EmittableEvent {
            event: SessionEvent::MessageUpdated(MessageUpdatedEvent {
                session_id: "s_1".into(),
                entry_id: entry_id.into(),
                message: serde_json::from_value(json!({
                    "role": "assistant", "content": content, "streaming": streaming,
                    "stop_reason": "end", "model": "m", "provider": "p", "timestamp": 1
                }))
                .unwrap(),
                revision,
                origin: None,
                timestamp: 9,
            }),
            session_metadata: json!({ "owner": "u_1" }).as_object().cloned(),
        }
    }

    fn text(text: &str) -> Value {
        json!([{ "type": "text", "text": text }])
    }

    /// What observers would be sent for `writes`, each without its fixed fields.
    fn sent(writes: &[EmittableEvent]) -> Vec<Value> {
        let streams = Streams::default();
        writes
            .iter()
            .filter_map(|ev| streams.changed(ev))
            .map(|ev| {
                json!({
                    "after": ev.event.after, "revision": ev.event.revision,
                    "blocks": ev.event.blocks, "changes": ev.event.changes,
                })
            })
            .collect()
    }

    /// What a consumer that starts with nothing ends up with.
    fn replay(writes: &[EmittableEvent]) -> Value {
        let streams = Streams::default();
        let mut content: Vec<Value> = Vec::new();
        let mut held = None;
        for piece in writes.iter().filter_map(|ev| streams.changed(ev)) {
            // As it arrives: through JSON.
            let piece: MessageStreamedEvent =
                serde_json::from_value(serde_json::to_value(&piece.event).unwrap()).unwrap();
            assert!(piece.after.is_none() || piece.after == held);
            held = Some(piece.revision);
            for change in piece.changes {
                match change {
                    BlockChange::Append { index, at, append } => {
                        let old = content[index]["text"].as_str().unwrap();
                        assert_eq!(old.encode_utf16().count(), at);
                        let text = old.to_string() + &append;
                        content[index]["text"] = json!(text);
                    }
                    BlockChange::Set { index, block } => {
                        let block = serde_json::to_value(block).unwrap();
                        if index == content.len() {
                            content.push(block);
                        } else {
                            content[index] = block;
                        }
                    }
                }
            }
            content.truncate(piece.blocks);
        }
        json!(content)
    }

    #[test]
    fn a_growing_reply_sends_its_new_text_alone() {
        assert_eq!(
            sent(&[
                write("e", 1, text("The "), true),
                write("e", 2, text("The tests "), true),
                write("e", 3, text("The tests pass"), true),
            ]),
            [
                json!({ "after": null, "revision": 1, "blocks": 1,
                    "changes": [{ "index": 0, "block": { "type": "text", "text": "The " } }] }),
                json!({ "after": 1, "revision": 2, "blocks": 1,
                    "changes": [{ "index": 0, "at": 4, "append": "tests " }] }),
                json!({ "after": 2, "revision": 3, "blocks": 1,
                    "changes": [{ "index": 0, "at": 10, "append": "pass" }] }),
            ]
        );
    }

    #[test]
    fn the_pieces_add_up_to_the_message() {
        let call = |arguments: Value| json!({ "type": "function_call", "id": "c", "function_id": "f::g", "arguments": arguments });
        let thinking = |text: &str, signature: Option<&str>| match signature {
            Some(s) => json!({ "type": "thinking", "text": text, "signature": s }),
            None => json!({ "type": "thinking", "text": text }),
        };
        let says = |text: &str| json!({ "type": "text", "text": text });
        let steps = [
            json!([]),
            json!([thinking("Let", None)]),
            json!([thinking("Let me", None)]),
            // The signature arrives with the end of the block.
            json!([thinking("Let me see", Some("sig")), says("Grüße 👋")]),
            json!([thinking("Let me see", Some("sig")), says("Grüße 👋🏽 an")]),
            json!([
                thinking("Let me see", Some("sig")),
                says("Grüße 👋🏽 an"),
                call(json!({}))
            ]),
            json!([
                thinking("Let me see", Some("sig")),
                says("Grüße 👋🏽 an"),
                call(json!({ "a": 1 }))
            ]),
            // A regeneration starts over with less.
            json!([says("Once")]),
            json!([says("Once more")]),
        ];
        let writes: Vec<_> = steps
            .iter()
            .enumerate()
            .map(|(i, content)| write("e", i as u64 + 1, content.clone(), true))
            .collect();
        for end in 1..=writes.len() {
            assert_eq!(replay(&writes[..end]), steps[end - 1], "after write {end}");
        }
    }

    /// The console puts replies together from the same file
    /// (`ade/web/src/lib/sessions/streamed.test.ts`).
    #[test]
    fn the_pieces_are_those_the_console_is_tested_with() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../tests/golden/streamed-replies.json")).unwrap();
        for case in cases {
            let streams = Streams::default();
            let pieces: Vec<Value> = case["writes"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, content)| {
                    let write = write("e", i as u64 + 1, content.clone(), true);
                    let mut piece =
                        serde_json::to_value(streams.changed(&write).unwrap().event).unwrap();
                    assert_eq!(piece["event_id"], format!("s_1/e:{}", i + 1));
                    for fixed in ["event_id", "session_id", "entry_id", "timestamp"] {
                        piece.as_object_mut().unwrap().remove(fixed);
                    }
                    piece
                })
                .collect();
            assert_eq!(json!(pieces), case["pieces"], "{}", case["name"]);
        }
    }

    /// What this event is for: 30,000 characters, written 48 at a time, were
    /// 9 MB as whole messages. Each piece has about 295 bytes around its text.
    #[test]
    fn a_long_reply_stays_within_eight_times_its_size() {
        let streams = Streams::default();
        let reply = "The tests pass. ".repeat(1_875);
        let bytes: usize = (1..=reply.len() / 48)
            .map(|n| write("e", n as u64, text(&reply[..n * 48]), true))
            .map(|write| streams.changed(&write).unwrap().event)
            .map(|piece| MessageStreamedEvent {
                // As long as real ones are.
                event_id: change_id(
                    &format!("s_{}", "0".repeat(32)),
                    &format!("e_{}", "0".repeat(32)),
                    piece.revision,
                ),
                session_id: format!("s_{}", "0".repeat(32)),
                entry_id: format!("e_{}", "0".repeat(32)),
                timestamp: 1_700_000_000_000,
                ..piece
            })
            .map(|piece| serde_json::to_string(&piece).unwrap().len())
            .sum();
        assert!(bytes < 8 * reply.len(), "{bytes} bytes");
    }

    #[test]
    fn a_write_that_was_overtaken_is_not_sent() {
        let sent = sent(&[
            write("e", 1, text("a"), true),
            write("e", 3, text("abc"), true),
            write("e", 2, text("ab"), true),
            write("e", 4, text("abcd"), true),
        ]);
        let revisions: Vec<_> = sent
            .iter()
            .map(|e| (e["after"].as_u64(), e["revision"].as_u64()))
            .collect();
        assert_eq!(
            revisions,
            [(None, Some(1)), (Some(1), Some(3)), (Some(3), Some(4))]
        );
        assert_eq!(sent[1]["changes"][0]["append"], "bc");
    }

    /// Whoever missed a piece holds another revision than the next one names.
    #[test]
    fn a_lost_piece_shows_in_the_next_one() {
        let sent = sent(&[
            write("e", 1, text("a"), true),
            write("e", 2, text("ab"), true),
            write("e", 3, text("abc"), true),
        ]);
        let held = &sent[0]["revision"];
        assert_ne!(&sent[2]["after"], held);
        assert_eq!(sent[2]["changes"][0]["at"], 2);
    }

    #[test]
    fn a_write_without_a_change_still_moves_the_revision() {
        let sent = sent(&[
            write("e", 1, text("a"), true),
            write("e", 2, text("a"), true),
            write("e", 3, text("ab"), true),
        ]);
        assert_eq!(sent[1]["changes"], json!([]));
        assert_eq!(sent[2]["after"], 2);
    }

    #[test]
    fn the_end_a_deleted_chat_and_other_messages_send_and_hold_nothing() {
        let streams = Streams::default();
        assert!(streams.changed(&write("e", 1, text("a"), true)).is_some());
        assert!(streams.changed(&write("e", 2, text("ab"), false)).is_none());
        assert!(streams.lock().is_empty());

        assert!(streams.changed(&write("e", 3, text("a"), true)).is_some());
        let deleted = EmittableEvent {
            event: SessionEvent::Deleted(SessionDeletedEvent {
                session_id: "s_1".into(),
                timestamp: 1,
            }),
            session_metadata: None,
        };
        assert!(streams.changed(&deleted).is_none());
        assert!(streams.lock().is_empty());

        let result = EmittableEvent {
            event: SessionEvent::MessageUpdated(MessageUpdatedEvent {
                session_id: "s_1".into(),
                entry_id: "r".into(),
                message: AgentMessage::User {
                    content: vec![],
                    timestamp: 1,
                },
                revision: 1,
                origin: None,
                timestamp: 1,
            }),
            session_metadata: None,
        };
        assert!(streams.changed(&result).is_none());
        assert!(streams.lock().is_empty());
    }

    #[test]
    fn replies_that_never_end_are_not_held_forever() {
        let streams = Streams::default();
        for n in 0..=MAX_HELD {
            streams.changed(&write(&format!("e{n}"), 1, text("a"), true));
        }
        assert_eq!(streams.lock().len(), MAX_HELD);
        // The oldest starts anew: with everything, so nothing is missing.
        let again = streams.changed(&write("e0", 2, text("ab"), true)).unwrap();
        assert_eq!(again.event.after, None);
    }

    #[tokio::test]
    async fn an_emitter_sends_the_piece_with_the_metadata_to_filter_on() {
        let deliverer = RecordingDeliverer::observing(&[ON_MESSAGE_STREAMED_FN]);
        let emitter = Emitter::new(deliverer.clone());
        assert!(emitter.wants(EventKind::MessageUpdated));
        assert!(!emitter.wants(EventKind::MessageAdded));
        emitter
            .emit_all(&[
                write("e", 1, text("a"), true),
                write("e", 2, text("ab"), true),
                write("e", 3, text("ab."), false),
            ])
            .await;
        let seen = deliverer.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen.iter().all(|(id, _)| id == ON_MESSAGE_STREAMED_FN));
        assert_eq!(seen[1].1["session_metadata"]["owner"], "u_1");
        assert_eq!(
            seen[1].1["changes"],
            json!([{ "index": 0, "at": 1, "append": "b" }])
        );
    }

    #[tokio::test]
    async fn whole_messages_go_out_as_before() {
        let deliverer = RecordingDeliverer::observing(&[ON_MESSAGE_UPDATED_FN]);
        let emitter = Emitter::new(deliverer.clone());
        emitter
            .emit_all(&[
                write("e", 1, text("a"), true),
                write("e", 2, text("ab"), true),
            ])
            .await;
        assert_eq!(
            deliverer.functions(),
            [ON_MESSAGE_UPDATED_FN, ON_MESSAGE_UPDATED_FN]
        );
        assert_eq!(
            deliverer.seen.lock().unwrap()[1].1["message"]["content"],
            text("ab")
        );
    }

    /// An observer that comes in the middle, or comes back, starts with
    /// everything and not with a piece it can't place.
    #[tokio::test]
    async fn the_first_piece_an_observer_gets_is_the_whole_content() {
        let streams = Streams::default();
        streams.changed(&write("e", 1, text("a"), true));
        streams.forget();
        let next = streams.changed(&write("e", 2, text("ab"), true)).unwrap();
        assert_eq!(next.event.after, None);
        assert_eq!(next.event.changes.len(), 1);
    }
}
