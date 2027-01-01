//! A turn goes on after the worker started again. A Claude Code over the
//! stream ends with its worker: what it wrote until then is read, and then it
//! goes on, once for each turn. A second restart in the same one ends it: the
//! turn may be what stops the worker.

use super::way::Way;
use crate::cli::mirror::read_at;
use crate::cli::sess::{Sess, Steer, Turn, Want};
use crate::cli::turns::retry_message;
use crate::cli::worker::Worker;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

/// Room for a prompt with 4 MiB of base64 and the lines after it.
const LAST: u64 = 8 * 1024 * 1024;

/// The message Claude Code got for the running turn. Saved, so a worker that
/// starts again knows what to go on with.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Began {
    pub turn: String,
    /// The Chat's entry of the message, if it has one.
    pub entry: Option<String>,
    pub message: Value,
    /// The prompt and paths to send again if its line never arrived.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prepared: Option<crate::cli::attachments::MessageText>,
    pub want: Want,
    /// It was a command: `continue` would not run it again.
    pub command: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) cards: Vec<super::after::Card>,
    #[serde(skip)]
    pub(super) between: bool,
    /// The ids it was sent under and that no line read so far carries.
    pub lines: Vec<String>,
    /// The turn went on after a restart already.
    pub again: bool,
    /// The worker stopped before the message was sent.
    #[serde(default)]
    pub unsent: bool,
    /// The transcript is read again up to where the worker before this one
    /// ended: what stopped the turn there does not end it.
    #[serde(skip)]
    pub reads: bool,
    #[serde(skip)]
    pub left: Option<Left>,
}

/// Where the worker before this one stood.
#[derive(Debug, Clone, Default)]
pub struct Left {
    /// How far it had read the transcript, and the time of its last line.
    pub read_to: u64,
    pub time: Option<String>,
    /// The messages sent into the turn that no line had shown.
    pub steers: Vec<Steer>,
}

impl Worker {
    pub(crate) fn continuing(&self, id: &str, turn: Option<&str>) -> bool {
        self.with(id, |s| {
            s.began
                .as_ref()
                .is_some_and(|b| b.again && Some(b.turn.as_str()) == turn)
        }) == Some(true)
    }

    /// Whether the worker stops with the message of `turn` not sent: the next
    /// one begins the turn. Only over the stream, where Claude Code ends too.
    pub(crate) fn left_unsent(
        self: &Arc<Self>,
        id: &str,
        turn: &str,
        entry: Option<&str>,
        message: &Value,
    ) -> bool {
        self.leaves(id, |s| {
            let runs = s.turn.as_ref().filter(|t| t.id == turn && !t.stopping);
            runs.map(|_| (turn.to_string(), entry.map(str::to_string), message.clone()))
        })
    }

    /// The worker stops: notes each turn whose message is still to be sent, also
    /// while its Claude Code starts.
    pub(crate) fn leave_all_unsent(self: &Arc<Self>) {
        let ids: Vec<String> = self.world().sessions.keys().cloned().collect();
        for id in ids {
            self.leave_unsent(&id);
        }
    }

    /// [`Self::left_unsent`] for whatever turn runs in the conversation.
    pub(crate) fn leave_unsent(self: &Arc<Self>, id: &str) -> bool {
        self.leaves(id, |s| {
            let turn = s.turn.as_ref().filter(|t| !t.stopping)?;
            // Its trust card has its answer.
            let trusted = s.owes_unsent.is_some() && turn.want.is_none() && s.asks.is_empty();
            let mut noted = s.began.iter();
            let sent = noted.any(|b| b.turn == turn.id && !b.unsent);
            if sent || !(turn.to_be_read() || trusted) {
                return None;
            }
            let own = s.unsent.clone().filter(|_| turn.untyped || trusted);
            let message = own.unwrap_or_else(retry_message);
            Some((turn.id.clone(), turn.entry.clone(), message))
        })
    }

    /// Notes what `find` says is not sent, in one step: sent in between, it
    /// would be sent again.
    fn leaves(
        self: &Arc<Self>,
        id: &str,
        find: impl FnOnce(&Sess) -> Option<(String, Option<String>, Value)>,
    ) -> bool {
        if !self.links.closed() {
            return false;
        }
        let by_setting = self.config.connection;
        let left = self.with(id, |s| {
            // One that never started has the way of the setting.
            let way = if s.started { s.way } else { by_setting };
            if way != Way::Stream {
                return false;
            }
            let Some((turn, entry, message)) = find(s) else {
                return false;
            };
            s.way = way;
            note(s, &turn, entry.as_deref(), &message, true);
            true
        });
        if left == Some(true) {
            self.save_state();
        }
        left == Some(true)
    }

    /// [`Sess::began`] as it is saved. A turn being stopped does not go on, nor
    /// one Claude Code began by itself.
    pub(crate) fn began_now(&self, s: &Sess) -> Option<Began> {
        let mut began = s.began.clone()?;
        if began.prepared.is_some() {
            super::pictures::omit_data(&mut began.message);
        }
        if began.between
            || !s.asks.is_empty()
            || began.cards.iter().any(|card| card.answered.is_none())
        {
            return None;
        }
        // Even a turn opened by a notice can send the message held for trust,
        // or follow the call its card answered. Other notices have no Began.
        let goes_on = |turn: &Turn| turn.id == began.turn && !turn.stopping;
        // With no turn yet, the worker has just started.
        if !s.turn.as_ref().is_none_or(goes_on) {
            return None;
        }
        began.lines = self.links.said.waiting(&began.turn);
        Some(began)
    }

    /// Goes on with `turn_id`, which ran over the stream as the worker before
    /// this one stopped, or ends it when its answer was complete. False when
    /// it is not to go on.
    pub(crate) async fn go_on_after_restart(self: &Arc<Self>, id: &str, turn_id: &str) -> bool {
        let began = self.with(id, |s| {
            let way = s.way;
            let began = s.began.as_mut();
            let began = began.filter(|b| way == Way::Stream && b.turn == turn_id)?;
            let left = began.left.take();
            began.reads = true;
            let began = began.clone();
            // Read again from there, as live: the start skipped it.
            if let Some(left) = left {
                s.offset = left.read_to;
                s.partial.clear();
                s.tail_bytes = None;
                s.floor.clone_from(&left.time);
                s.last_ts = left.time;
                s.steers = left.steers;
            }
            Some(began)
        });
        let Some(began) = began.flatten() else {
            return false;
        };
        self.read_all(id).await;
        self.with(id, |s| {
            if let Some(began) = &mut s.began {
                began.reads = false;
            }
        });
        if !self.turn_runs(id, turn_id) {
            return true;
        }
        self.give_up_steers(id, "Claude Code ended with the worker")
            .await;
        let last = self.jsonl_path(id).map(|file| last_of(&file));
        let last = last.unwrap_or_default();
        // Else what stands there last is about a message before it.
        let waiting = self.links.said.waiting(turn_id);
        // Older workers could save "unsent" together with a queued UUID.
        // A matching user line still counts, including one read just above.
        let arrived = if began.lines.is_empty() {
            !began.unsent
        } else {
            waiting.len() < began.lines.len() || received(&last, &began.lines)
        };
        if arrived && answered(&last) {
            self.end_left_turn(id, turn_id, "completed", json!({}));
            return true;
        }
        if began.again || began.command {
            if !arrived && began.message != retry_message() {
                // "Try again" sends the message, not `continue`.
                self.with(id, |s| {
                    s.unsent = Some(began.message.clone());
                    if let Some(turn) = s.turn.as_mut().filter(|t| t.id == turn_id) {
                        turn.untyped = true;
                    }
                });
            }
            return false;
        }
        if let Some(reason) = super::after::refusal(&began.cards, &last, crate::cli::util::now_ms())
        {
            self.with(id, |s| s.failure = None);
            self.end_left_turn(id, turn_id, "failed", json!({ "reason": reason }));
            return true;
        }
        // Even an unsent message may have been waiting for folder trust.
        let mut want = if arrived { Want::default() } else { began.want };
        want.skip_permissions = Some(false);
        let (message, entry) = match arrived {
            true => (retry_message(), None),
            false => (began.message, began.entry),
        };
        self.with(id, |s| {
            // What was read again may have said one: it goes on all the same.
            s.failure = None;
            if let Some(began) = &mut s.began {
                began.again = true;
                if arrived {
                    began.prepared = None;
                }
            }
            if let Some(turn) = s.turn.as_mut().filter(|t| t.id == turn_id) {
                turn.prompt_seen = false;
                turn.untyped = !arrived;
                turn.entry.clone_from(&entry);
                turn.want = Some(want.clone());
            }
            if !arrived {
                s.unsent = Some(message.clone());
            }
        });
        // On disk before it runs, or it might run a third time.
        if let Err(error) = self.save_now().await {
            tracing::warn!(session = %id, %error, "the turn does not go on: that it does could not be saved");
            return false;
        }
        tracing::info!(session = %id, turn = %turn_id, arrived, "the worker started again: the turn goes on");
        let (me, id, turn) = (self.clone(), id.to_string(), turn_id.to_string());
        tokio::spawn(async move {
            me.run_turn(&id, &turn, &message, entry, want, None).await;
        });
        true
    }
}

pub(super) fn note(s: &mut Sess, turn: &str, entry: Option<&str>, message: &Value, unsent: bool) {
    let previous = s.began.as_ref().filter(|b| b.turn == turn);
    let again = previous.is_some_and(|b| b.again);
    let prepared = previous
        .filter(|b| &b.message == message)
        .and_then(|b| b.prepared.clone());
    let command = s.turn.as_ref().is_some_and(|t| t.slash)
        || crate::cli::delegated::message_words(message)
            .trim_start()
            .starts_with('/');
    s.began = Some(Began {
        turn: turn.into(),
        entry: entry.map(str::to_string),
        message: message.clone(),
        prepared,
        want: s
            .turn
            .as_ref()
            .and_then(|t| t.want.clone())
            .or_else(|| s.owes_unsent.clone())
            .unwrap_or_default(),
        command,
        again,
        unsent,
        ..Began::default()
    });
}

pub(super) fn last_of(file: &Path) -> String {
    let size = std::fs::metadata(file).map_or(0, |about| about.len());
    let length = size.min(LAST);
    let bytes = read_at(file, size - length, length).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn received(last: &str, sent: &[String]) -> bool {
    last.lines().rev().any(|line| {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        // One it read in the middle of a turn stands there as an attachment.
        let id = match entry["type"].as_str() {
            Some("user") => &entry["uuid"],
            Some("attachment") => &entry["attachment"]["source_uuid"],
            _ => return false,
        };
        id.as_str()
            .is_some_and(|id| sent.iter().any(|own| own == id))
    })
}

/// Whether the transcript that ends with `last` ends with a complete answer.
/// Over the stream no line of its own says so.
fn answered(last: &str) -> bool {
    let lines = last.lines().rev();
    let mut entries = lines.filter_map(|line| serde_json::from_str::<Value>(line).ok());
    let entry = entries.find(|entry| {
        matches!(entry["type"].as_str(), Some("assistant" | "user"))
            && entry["isSidechain"] != true
            && entry["isMeta"] != true
    });
    entry.is_some_and(|entry| {
        let stopped = entry["message"]["stop_reason"].as_str();
        // A resumed Claude Code writes an answer of its own in between.
        entry["type"] == "assistant"
            && entry["isApiErrorMessage"] != true
            && entry["message"]["model"] != "<synthetic>"
            && matches!(stopped, Some("end_turn" | "stop_sequence"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_trust_answer_keeps_the_unsent_messages_options() {
        let mut s = Sess::new("c1", "/");
        s.turn = Some(Turn::new("answer", 0));
        s.owes_unsent = Some(Want {
            model: Some("rye".into()),
            effort: Some("high".into()),
            auto_compact: Some(crate::cli::window::AutoCompact {
                tokens: Some(200_000),
                default: false,
            }),
            ..Want::default()
        });
        note(&mut s, "answer", None, &json!({}), true);
        let want = s.began.unwrap().want;
        assert_eq!(want.model.as_deref(), Some("rye"));
        assert_eq!(want.effort.as_deref(), Some("high"));
        assert_eq!(want.auto_compact.unwrap().tokens, Some(200_000));
    }

    // Prevents: a message sent twice that Claude Code had read in the middle of
    // a turn, and one lost that only waited in its queue.
    #[test]
    fn a_message_arrived_as_a_prompt_or_in_the_middle_of_a_turn() {
        let sent = ["m1".to_string()];
        for (line, arrived) in [
            (json!({ "type": "user", "uuid": "m1" }), true),
            (
                json!({ "type": "attachment", "uuid": "a1",
                    "attachment": { "type": "queued_command", "source_uuid": "m1" } }),
                true,
            ),
            (json!({ "type": "user", "uuid": "m2" }), false),
            (
                json!({ "type": "queue-operation", "operation": "remove", "commandUuid": "m1" }),
                false,
            ),
        ] {
            assert_eq!(received(&format!("{line}\n"), &sent), arrived, "{line}");
        }
    }

    #[test]
    fn only_a_whole_answer_ends_a_turn() {
        let line = |kind: &str, stop: Value, more: Value| {
            let mut line = json!({ "type": kind, "message": { "stop_reason": stop } });
            for (name, value) in more.as_object().into_iter().flatten() {
                line[name] = value.clone();
            }
            line.to_string()
        };
        let none = || json!({});
        let whole = line("assistant", json!("end_turn"), none());
        let prompt = line("user", Value::Null, none());
        let side = line("user", Value::Null, json!({ "isSidechain": true }));
        let title = json!({ "type": "ai-title" }).to_string();
        for (lines, expected) in [
            (vec![&prompt, &whole], true),
            (vec![&whole, &side, &title], true),
            (vec![&whole, &prompt], false),
            (vec![&prompt], false),
            (vec![], false),
        ] {
            let last: Vec<&str> = lines.into_iter().map(String::as_str).collect();
            assert_eq!(answered(&last.join("\n")), expected, "{last:?}");
        }
        for (stop, more) in [
            (json!("tool_use"), none()),
            (Value::Null, none()),
            (json!("stop_sequence"), json!({ "isApiErrorMessage": true })),
        ] {
            assert!(!answered(&line("assistant", stop, more)));
        }
        let own = json!({ "type": "assistant", "message": {
            "model": "<synthetic>", "stop_reason": "stop_sequence",
        } });
        assert!(!answered(&own.to_string()));
    }
}
