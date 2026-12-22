//! A side chat spoken aloud: `harness::send` with `options.voice` says that
//! the message was said and that its reply will be read aloud.
//!
//! What the model is told goes into notices at the end of the conversation,
//! never into the system prompt: a side chat reads the prompt cache of the
//! conversation it was forked from.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::session::LoadedEntry;
use crate::types::turn::{TurnOptions, TurnRecord};
use crate::window::Window;

/// Turn metadata (`options.metadata`): the turn answers words said aloud,
/// `{ entry_id?, heard? }`.
pub const VOICE_KEY: &str = "side_chat_voice";
pub const VOICE_NOTICE_KIND: &str = "side-chat-voice";
pub const VOICE_CUT_NOTICE_KIND: &str = "side-chat-voice-cut";

pub const VOICE_NOTICE: &str = "The person is talking with you by voice: their messages are \
     written down from speech, so a name may be misheard, and words may be somebody else's in \
     the room, or your own, heard from the speaker. Before anything that is hard to undo \
     (deleting, overwriting, publishing, paying, writing to somebody), say in one sentence what \
     you are about to do and ask whether that is right, even when it seems clear. Your replies \
     are read aloud to them. Answer briefly, in at most three short sentences of plain prose: no lists, tables, \
     headings or code blocks. Name the file and line you mean in brackets, like \
     (src/sync.ts:42): the screen shows it and the voice skips it.";
/// Told once when the next message was typed.
pub const TYPED_NOTICE: &str = "The person is typing again: your replies are read on the \
     screen, so answer as you usually would.";

/// Most of `heard` the model is told, in characters: its end says where.
const HEARD_CHARS: usize = 600;

/// The message was said aloud, and its reply will be read aloud.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SpokenMessage {
    /// The person cut the last reply short: the end of what they heard of
    /// it, empty when they heard nothing. Omit when they heard it all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard: Option<String>,
}

/// Mark a turn's options as answering words said aloud. `entry_id` is the
/// message's, when the send fixed it.
pub fn mark(options: &mut TurnOptions, voice: &SpokenMessage, entry_id: Option<&str>) {
    let mut mark = json!({});
    if let Some(entry_id) = entry_id {
        mark["entry_id"] = json!(entry_id);
    }
    if let Some(heard) = &voice.heard {
        mark["heard"] = json!(tail(heard));
    }
    set(options, mark);
}

/// A message said aloud joins a running turn.
pub fn adopt(running: &mut TurnOptions, incoming: &TurnOptions) -> bool {
    match marked(incoming) {
        Some(mark) if marked(running) != Some(mark) => {
            set(running, mark.clone());
            true
        }
        _ => false,
    }
}

fn set(options: &mut TurnOptions, mark: Value) {
    let metadata = options.metadata.get_or_insert_with(|| json!({}));
    if !metadata.is_object() {
        *metadata = Value::Object(Map::new());
    }
    metadata[VOICE_KEY] = mark;
}

fn marked(options: &TurnOptions) -> Option<&Value> {
    options
        .metadata
        .as_ref()?
        .get(VOICE_KEY)
        .filter(|mark| mark.is_object())
}

/// How a reply should be written, told when it changes: the notice still in
/// the window keeps saying it.
pub fn notice(record: &TurnRecord, entries: &[LoadedEntry], window: &Window) -> Option<String> {
    let told = crate::window::latest_notice_text(entries, window, VOICE_NOTICE_KIND);
    let text = match marked(&record.options) {
        Some(_) => VOICE_NOTICE,
        // Nobody spoke here, or a compaction took the notice with it.
        None if told != Some(VOICE_NOTICE) || !typed(record) => return None,
        None => TYPED_NOTICE,
    };
    (told != Some(text)).then(|| text.to_string())
}

/// A person wrote the turn's message: not the harness, which asks for the
/// summary and delivers notifications.
fn typed(record: &TurnRecord) -> bool {
    let metadata = record.options.metadata.as_ref();
    let summary = metadata.and_then(|m| m.get(super::SUMMARY_TURN_KEY));
    let preview = record.message_preview.as_deref().unwrap_or_default();
    summary != Some(&json!(true)) && !preview.starts_with("[notification]")
}

/// How far the person heard the reply they cut, told once, right after the
/// message that cut it.
pub fn cut_notice(record: &TurnRecord, step: u64, entries: &[LoadedEntry]) -> Option<String> {
    let mark = marked(&record.options)?;
    let heard = mark.get("heard")?.as_str()?;
    let after = match mark.get("entry_id").and_then(Value::as_str) {
        // Not in the transcript yet: a later step tells it.
        Some(id) => entries.iter().position(|entry| entry.entry_id == id)?,
        None if step == 0 => entries.len(),
        None => return None,
    };
    let told = entries.iter().skip(after).any(|entry| {
        entry.custom.as_ref().is_some_and(|custom| {
            custom.data.get("kind").and_then(Value::as_str) == Some(VOICE_CUT_NOTICE_KIND)
        })
    });
    if told {
        return None;
    }
    Some(if heard.is_empty() {
        "The person cut in before your last reply was read aloud: they heard none of it.".into()
    } else {
        format!(
            "The person cut in while your last reply was read aloud. The last words they heard \
             were: \"{heard}\". They do not know the rest."
        )
    })
}

/// The end of `text` in one line, in whole words.
fn tail(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let skip = line.chars().count().saturating_sub(HEARD_CHARS);
    if skip == 0 {
        return line;
    }
    let end: String = line.chars().skip(skip).collect();
    match end.split_once(' ') {
        Some((_, words)) => format!("… {words}"),
        None => end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(mark: Option<Value>) -> TurnRecord {
        let mut record = super::super::tests::main_record();
        let mut metadata = json!({ "fs_scope": { "root": "/w" } });
        if let Some(mark) = mark {
            metadata[VOICE_KEY] = mark;
        }
        record.options.metadata = Some(metadata);
        record
    }

    fn entry(id: &str, notice: Option<(&str, &str)>) -> LoadedEntry {
        serde_json::from_value(match notice {
            Some((kind, text)) => json!({ "entry_id": id, "custom": {
                "custom_type": crate::window::MODEL_NOTICE,
                "data": { "kind": kind, "text": text } } }),
            None => json!({ "entry_id": id, "message": {
                "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 } }),
        })
        .unwrap()
    }

    /// Every entry of the log is in the window.
    fn window(entries: &[LoadedEntry]) -> Window {
        Window {
            candidate: entries
                .iter()
                .map(|entry| {
                    let message = serde_json::from_value(json!({
                        "role": "user", "content": [], "timestamp": 1 }))
                    .unwrap();
                    (entry.entry_id.clone(), message)
                })
                .collect(),
            new_order: None,
        }
    }

    #[test]
    fn a_spoken_side_chat_is_told_once_and_told_when_it_is_typed_again() {
        let spoken = turn(Some(json!({})));
        let typed = turn(None);
        let mut log = vec![entry("e_1", None)];
        let told = notice(&spoken, &log, &window(&log)).unwrap();
        assert!(told.contains("read aloud") && told.contains("(src/sync.ts:42)"));
        assert!(
            told.contains("somebody else's") && told.contains("hard to undo"),
            "what a microphone hears is not always the person: {told}"
        );
        assert_eq!(notice(&typed, &log, &window(&log)), None, "nobody spoke");

        log.push(entry("n_1", Some((VOICE_NOTICE_KIND, VOICE_NOTICE))));
        assert_eq!(notice(&spoken, &log, &window(&log)), None);
        assert_eq!(
            notice(&typed, &log, &window(&log)).as_deref(),
            Some(TYPED_NOTICE)
        );
        let mut summary = turn(None);
        summary.options.metadata.as_mut().unwrap()[super::super::SUMMARY_TURN_KEY] = json!(true);
        assert_eq!(notice(&summary, &log, &window(&log)), None);
        let mut notified = turn(None);
        notified.message_preview = Some("[notification] child ended".into());
        assert_eq!(notice(&notified, &log, &window(&log)), None);
        log.push(entry("n_2", Some((VOICE_NOTICE_KIND, TYPED_NOTICE))));
        assert_eq!(notice(&typed, &log, &window(&log)), None);
        assert!(notice(&spoken, &log, &window(&log)).is_some());

        // A compaction that took the notice away: it is told again.
        let log = &log[..2];
        assert!(notice(&spoken, log, &window(&log[..1])).is_some());
        assert_eq!(notice(&typed, log, &window(&log[..1])), None);
    }

    #[test]
    fn a_cut_says_what_was_heard_once_after_its_message() {
        let cut = turn(Some(
            json!({ "entry_id": "e_2", "heard": "The wait doubles" }),
        ));
        let mut log = vec![
            entry("e_1", None),
            entry("n_0", Some((VOICE_CUT_NOTICE_KIND, "an earlier cut"))),
        ];
        assert_eq!(cut_notice(&cut, 0, &log), None, "not landed yet");
        log.push(entry("e_2", None));
        assert!(
            cut_notice(&cut, 3, &log)
                .unwrap()
                .contains("\"The wait doubles\"")
        );
        log.push(entry("n_1", Some((VOICE_CUT_NOTICE_KIND, "this cut"))));
        log.push(entry("e_3", None));
        assert_eq!(cut_notice(&cut, 4, &log), None, "told, whatever came after");

        let unheard = turn(Some(json!({ "heard": "" })));
        assert!(
            cut_notice(&unheard, 0, &log)
                .unwrap()
                .contains("none of it")
        );
        assert_eq!(cut_notice(&unheard, 1, &log), None);
        assert_eq!(cut_notice(&turn(Some(json!({}))), 0, &log), None);
        assert_eq!(cut_notice(&turn(None), 0, &log), None);
    }

    #[test]
    fn words_said_into_a_running_turn_mark_it() {
        let spoken = |heard: Option<&str>| {
            let mut options = turn(None).options;
            let voice = SpokenMessage {
                heard: heard.map(str::to_string),
            };
            mark(&mut options, &voice, Some("e_2"));
            options
        };
        let mut running = turn(Some(json!({ "heard": "old" }))).options;
        assert!(adopt(&mut running, &spoken(None)));
        let metadata = running.metadata.clone().unwrap();
        assert_eq!(metadata[VOICE_KEY], json!({ "entry_id": "e_2" }));
        assert_eq!(metadata["fs_scope"]["root"], "/w", "the rest stays");
        assert!(!adopt(&mut running, &spoken(None)));
        assert!(
            !adopt(&mut running, &turn(None).options),
            "typed: no change"
        );
    }

    #[test]
    fn what_was_heard_is_one_line_and_keeps_its_end() {
        assert_eq!(tail("  one\n two  "), "one two");
        let long = tail(&"word ".repeat(300));
        assert!(long.starts_with("… word") && long.ends_with("word"));
        assert!(long.chars().count() <= HEARD_CHARS + 2);
    }
}
