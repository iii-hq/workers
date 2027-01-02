//! What came of a side chat: `summarize` with `items` has the agent name, for
//! each conclusion, the message it was said in.
//!
//! The messages are numbered in a notice, so the prompt a person reads in the
//! side chat stays the fixed one; the numbers of the reply become entry ids.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{SUMMARIES_KEPT, SUMMARY_PROMPT};
use crate::clients::session::LoadedEntry;
use crate::types::attachment_names::words;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnRecord;

/// Turn metadata of a `summarize` turn with `items`: the entry ids of the
/// messages its notice numbers, from 1.
pub const SOURCES_KEY: &str = "side_chat_summary_sources";
/// Session metadata: `{ "<entry id of the reply>": { summary, items } }`, for
/// the replies in `side_chat_summaries`.
pub const SIDE_CHAT_SUMMARY_ITEMS: &str = "side_chat_summary_items";
pub const SUMMARY_NOTICE_KIND: &str = "side-chat-summary";

/// Messages numbered, the newest.
const SOURCES: usize = 40;
/// How much of each names it, in characters.
const SNIPPET_CHARS: usize = 120;

/// One conclusion of a side chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SideChatSummaryItem {
    pub text: String,
    /// The message of the side chat it was said in, the person's or the
    /// agent's. Absent when the agent did not say which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
}

/// A summary read into its lines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub summary: String,
    pub items: Vec<SideChatSummaryItem>,
}

/// What the person, another chat, iii's notification or the agent said, without its
/// other blocks.
fn text_of(entry: &LoadedEntry) -> Option<(&'static str, String)> {
    let (who, text) = match entry.message.as_ref()? {
        AgentMessage::User(message) => (
            if entry.is_notification() {
                "notification"
            } else if entry.is_from_a_chat() {
                "another chat"
            } else {
                "person"
            },
            words(&message.content),
        ),
        AgentMessage::Assistant(message) => ("you", ContentBlock::join_text(&message.content)),
        _ => return None,
    };
    (!text.trim().is_empty()).then_some((who, text))
}

/// The side chat's own entries: those after `fork`, its copy of the entry it
/// was forked at, or all of them when that is not there.
pub fn own<'a>(entries: &'a [LoadedEntry], fork: Option<&str>) -> &'a [LoadedEntry] {
    let from = fork
        .and_then(|id| entries.iter().position(|entry| entry.entry_id == id))
        .map_or(0, |at| at + 1);
    &entries[from..]
}

/// Something the person sent, a picture alone included: no notification, nothing
/// of another chat's, and no summary they asked for.
pub fn is_from_the_person(entry: &LoadedEntry) -> bool {
    matches!(entry.message, Some(AgentMessage::User(_)))
        && entry.origin.is_none()
        && !entry.is_from_a_chat()
        && text_of(entry).is_none_or(|(_, text)| text != SUMMARY_PROMPT)
}

/// The messages among the side chat's `own` entries, without the summaries
/// asked for before.
pub fn sources(own: &[LoadedEntry], summaries: &[&str]) -> Vec<String> {
    let said: Vec<String> = own
        .iter()
        .filter(|entry| !summaries.contains(&entry.entry_id.as_str()))
        .filter(|entry| text_of(entry).is_some_and(|(_, text)| text != SUMMARY_PROMPT))
        .map(|entry| entry.entry_id.clone())
        .collect();
    said[said.len().saturating_sub(SOURCES)..].to_vec()
}

fn sources_of(record: &TurnRecord) -> Option<Vec<String>> {
    let ids = record.options.metadata.as_ref()?.get(SOURCES_KEY)?;
    serde_json::from_value(ids.clone()).ok()
}

/// How to answer, and the numbered messages: on the first step of the turn,
/// once.
pub fn notice(record: &TurnRecord, step: u64, entries: &[LoadedEntry]) -> Option<String> {
    if step != 0 {
        return None;
    }
    let sources = sources_of(record)?;
    let prefix = crate::ids::notice_entry_prefix(&record.turn_id, 0);
    let told = entries.iter().any(|entry| {
        entry.entry_id.starts_with(&prefix)
            && entry.custom.as_ref().is_some_and(|custom| {
                custom.data.get("kind").and_then(Value::as_str) == Some(SUMMARY_NOTICE_KIND)
            })
    });
    if told {
        return None;
    }
    let mut text = String::from(
        "Write each conclusion on a line of its own, and end the line with the number of the \
         message it was said in, in square brackets, like [3]. If nothing was concluded, write \
         one line that says so and end it with [0]. The messages of this side conversation:",
    );
    for (at, id) in sources.iter().enumerate() {
        // One a compaction took out of the log keeps its number and is not
        // named: the numbers are positions in `sources`.
        if let Some((who, said)) = entries
            .iter()
            .find(|entry| &entry.entry_id == id)
            .and_then(text_of)
        {
            text.push_str(&format!("\n[{}] {who}: {}", at + 1, snippet(&said)));
        }
    }
    Some(text)
}

fn snippet(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cut: String = line.chars().take(SNIPPET_CHARS).collect();
    if cut.len() < line.len() {
        cut.push('…');
    }
    cut
}

/// The reply of a summary turn, read. `None` for a turn asked without items.
pub fn outcome(record: &TurnRecord, reply: &LoadedEntry) -> Option<Outcome> {
    let sources = sources_of(record)?;
    Some(read(&text_of(reply)?.1, &sources))
}

fn read(reply: &str, sources: &[String]) -> Outcome {
    let mut lines = Vec::new();
    let mut items = Vec::new();
    for line in reply.lines() {
        let line = line.trim().trim_start_matches(['-', '*', '•']).trim_start();
        let (text, number) = numbered(line);
        if text.is_empty() {
            continue;
        }
        lines.push(text.clone());
        // `[0]`: the line says that nothing was concluded.
        if number != Some(0) {
            items.push(SideChatSummaryItem {
                text,
                entry_id: number.and_then(|n| sources.get(n - 1).cloned()),
            });
        }
    }
    Outcome {
        summary: lines.join("\n"),
        items,
    }
}

/// A line without the number at its end, and the number; the first one of
/// `[3, 5]`.
fn numbered(line: &str) -> (String, Option<usize>) {
    let (body, stop) = match line.strip_suffix('.') {
        Some(body) => (body.trim_end(), "."),
        None => (line, ""),
    };
    let mark = body
        .strip_suffix(']')
        .and_then(|body| body.rsplit_once('['))
        .and_then(|(text, inner)| {
            let mut numbers = inner.split(',').map(|n| n.trim().parse::<usize>());
            let first = numbers.next()?.ok()?;
            numbers.all(|n| n.is_ok()).then_some((text, first))
        });
    match mark {
        Some((text, number)) => {
            let text = text.trim_end();
            let stop = if text.ends_with(['.', '!', '?']) {
                ""
            } else {
                stop
            };
            (format!("{text}{stop}"), Some(number))
        }
        None => (line.to_string(), None),
    }
}

/// `side_chat_summary_items` with `outcome` for the reply `entry_id`, and
/// without the replies `side_chat_summaries` no longer names.
pub fn stored(known: Option<&Value>, kept: &[String], entry_id: &str, outcome: &Outcome) -> Value {
    let mut stored: Map<String, Value> = known
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    stored.insert(entry_id.to_string(), json!(outcome));
    stored.retain(|id, _| kept.contains(id));
    debug_assert!(stored.len() <= SUMMARIES_KEPT);
    Value::Object(stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    fn item(text: &str, entry_id: Option<&str>) -> SideChatSummaryItem {
        SideChatSummaryItem {
            text: text.into(),
            entry_id: entry_id.map(str::to_string),
        }
    }

    #[test]
    fn the_messages_to_sum_up_name_their_files() {
        let entry: LoadedEntry = serde_json::from_value(json!({ "entry_id": "e_1", "message": { "role": "user", "timestamp": 1, "content": [
                { "type": "text", "text": "read @attachment(id=\"a_1\") first" },
                { "type": "file", "attachment_id": "a_1", "name": "plan.md", "mime": "text/markdown", "size": 1 }
            ] } }))
        .unwrap();
        assert_eq!(
            text_of(&entry),
            Some(("person", "read plan.md first".to_string()))
        );
    }

    #[test]
    fn what_another_chat_sent_is_not_what_the_person_said() {
        let entry: LoadedEntry = serde_json::from_value(json!({ "entry_id": "e_1",
            "sender": { "kind": "session", "session_id": "s_2", "title": "Release" },
            "message": { "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": "It is out" }] } }))
        .unwrap();
        assert_eq!(
            text_of(&entry),
            Some(("another chat", "It is out".to_string()))
        );
        assert!(!is_from_the_person(&entry));
    }

    #[test]
    fn a_notification_is_not_what_the_person_said() {
        let entry: LoadedEntry = serde_json::from_value(json!({ "entry_id": "e_1",
            "origin": { "notification": true, "binding": "sub_1" },
            "message": { "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": "The build failed" }] } }))
        .unwrap();
        assert_eq!(
            text_of(&entry),
            Some(("notification", "The build failed".to_string()))
        );
    }

    #[test]
    fn each_line_finds_the_message_it_was_said_in() {
        let read = read(
            "- Five tries stay. [1]\n\n* The wait stops at two minutes [2, 3].\nMira checks it.\nToo far. [9]",
            &ids(&["e_a", "e_b", "e_c"]),
        );
        assert_eq!(
            read.items,
            [
                item("Five tries stay.", Some("e_a")),
                item("The wait stops at two minutes.", Some("e_b")),
                item("Mira checks it.", None),
                item("Too far.", None),
            ]
        );
        assert_eq!(
            read.summary,
            "Five tries stay.\nThe wait stops at two minutes.\nMira checks it.\nToo far."
        );
    }

    #[test]
    fn nothing_concluded_has_a_summary_and_no_items() {
        let read = read("We only compared the two and decided nothing. [0]", &[]);
        assert_eq!(
            read.summary,
            "We only compared the two and decided nothing."
        );
        assert!(read.items.is_empty());
    }

    #[test]
    fn other_brackets_stay_in_the_line() {
        for line in ["Use retry[last].", "See [the notes]", "An array [1, x]"] {
            assert_eq!(numbered(line), (line.to_string(), None));
        }
    }

    #[test]
    fn stored_summaries_follow_the_replies_kept() {
        let one = read("Done. [1]", &ids(&["e_a"]));
        let known = json!({ "e_old": { "summary": "x", "items": [] }, "e_1": {} });
        let stored = stored(Some(&known), &ids(&["e_1", "e_2"]), "e_2", &one);
        assert_eq!(
            stored,
            json!({ "e_1": {}, "e_2": { "summary": "Done.",
                "items": [{ "text": "Done.", "entry_id": "e_a" }] } })
        );
    }
}
