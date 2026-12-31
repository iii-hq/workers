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
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::send::{UnqueueRequest, unqueue_within};
use crate::state::QueuedMessage;
use crate::types::turn::{FunctionPolicy, TurnOptions, TurnRecord, TurnStatus};
use crate::window::Window;

/// Turn metadata (`options.metadata`): the turn answers words said aloud,
/// `{ entry_id?, heard? }`.
pub const VOICE_KEY: &str = "side_chat_voice";
pub const VOICE_NOTICE_KIND: &str = "side-chat-voice";
pub const VOICE_CUT_NOTICE_KIND: &str = "side-chat-voice-cut";

/// The notice, with `$asking`: what comes before something hard to undo.
macro_rules! voice_notice {
    ($asking:literal) => {
        concat!(
            "The person is talking with you by voice: their messages are written down from speech, \
             so a name may be misheard, and words may be somebody else's in the room, or your own, \
             heard from the speaker. ",
            $asking,
            " Your replies are read aloud to them. Answer briefly, in at most three short sentences \
             of plain prose: no lists, tables, headings or code blocks. Name the file and line you \
             mean in brackets, like (src/sync.ts:42): the screen shows it and the voice skips it."
        )
    };
}

pub const VOICE_NOTICE: &str = voice_notice!(
    "Before anything that is hard to undo (deleting, overwriting, publishing, paying, writing to \
     somebody), say in one sentence what you are about to do and ask whether that is right, even \
     when it seems clear."
);
/// In a conversation with limits (chat-harnesses H48), whose cards do the
/// asking: a "yes" said aloud answers none.
pub const VOICE_NOTICE_LIMITS: &str = voice_notice!(
    "Don't ask aloud whether you may do something: call it, and what needs their yes waits for \
     their tap on a card, which nothing said aloud answers. Ask only when you aren't sure what \
     they said."
);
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
    /// Give the message back when something waits for the person's tap: it is
    /// refused (`waits_for_person`) when something already does, and leaves the
    /// queue (`harness::on-message-returned`) when something begins to before
    /// the agent read it. For words said aloud: a "yes" must not reach the
    /// agent after the person tapped No. In any conversation; what else is
    /// here counts in side chats alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub returnable: bool,
    /// The person may still be speaking: until `harness::side-chat::settle`
    /// names this message, its turn only reads, asks the person nothing, and
    /// `harness::side-chat::take-back` can take it back. Needs an
    /// `idempotency_key`; a side chat of another harness's conversation only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settles: bool,
}

impl SpokenMessage {
    /// What of it counts in a conversation that is no side chat: nothing,
    /// unless it can be given back.
    pub fn outside_side_chats(&self) -> Option<Self> {
        self.returnable.then(|| Self {
            returnable: true,
            ..Self::default()
        })
    }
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
    if voice.settles {
        mark["settles"] = json!(true);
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

/// A turn runs again: it still answers the words said aloud that `prev` did.
/// Where they cut a reply short was told then, and a mark that names no message
/// can't say so.
pub fn keep(options: &mut TurnOptions, prev: &TurnOptions) {
    let Some(mut mark) = marked(prev).cloned() else {
        return;
    };
    if mark.get("entry_id").is_none()
        && let Some(mark) = mark.as_object_mut()
    {
        mark.remove("heard");
    }
    set(options, mark);
}

/// The turn takes these messages out of its queue: whether one of them was
/// said aloud.
pub fn mark_delivered(options: &mut TurnOptions, rows: &[QueuedMessage]) -> bool {
    let Some((row, voice)) = rows
        .iter()
        .rev()
        .find_map(|row| Some((row, row.voice.as_ref()?)))
    else {
        return false;
    };
    mark(options, voice, Some(&row.entry_id));
    true
}

fn returnable(voice: Option<&SpokenMessage>) -> bool {
    voice.is_some_and(|voice| voice.returnable)
}

/// Refuse a message that would go past what waits for the person's tap.
pub fn refuse_waiting(
    deps: &Deps,
    session_id: &str,
    voice: Option<&SpokenMessage>,
) -> Result<(), HarnessError> {
    if !returnable(voice) || !deps.needs_you.waits(session_id) {
        return Ok(());
    }
    Err(HarnessError::rejected(
        "waits_for_person",
        "Something in this conversation waits for the person's tap: words said aloud are not \
         delivered past it.",
        json!({ "session_id": session_id }),
    ))
}

/// Whether a message waits in the queue until the agent reads it, also while
/// a turn waits for its functions: in the transcript it could not be given
/// back.
pub fn parks(voice: Option<&SpokenMessage>, status: TurnStatus) -> bool {
    returnable(voice) && !status.is_terminal()
}

/// How long [`give_back`] waits for a message somebody else has. Its callers
/// hold the session's lock or a card's, and the end of a turn that starts the
/// message can wait for a deletion that waits for the card.
const GIVE_BACK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Something waits for the person in the tree of `session_id`: the messages
/// to give back that no turn has read leave its queue.
pub async fn give_back(deps: &Deps, session_id: &str) {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = match crate::state::list_queued(&deps.iii, session_id, timeout).await {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not look for words to give back");
            return;
        }
    };
    for row in rows.iter().filter(|row| returnable(row.voice.as_ref())) {
        let request = UnqueueRequest {
            session_id: session_id.to_string(),
            entry_id: row.entry_id.clone(),
        };
        match unqueue_within(deps, request, GIVE_BACK_WAIT).await {
            Ok(answer) if answer.removed => {
                deps.events.emit_returned(session_id, &row.entry_id).await;
            }
            // Delivered already, or given back by another.
            Ok(_) => {}
            Err(error) => tracing::warn!(session_id, %error, "could not give words back"),
        }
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
        Some(_) => {
            let policy = record.options.functions.as_ref();
            match policy.is_some_and(FunctionPolicy::asks) {
                true => VOICE_NOTICE_LIMITS,
                false => VOICE_NOTICE,
            }
        }
        // Nobody spoke here, or a compaction took the notice with it.
        None if !matches!(told, Some(VOICE_NOTICE | VOICE_NOTICE_LIMITS)) || !typed(record) => {
            return None;
        }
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
    fn a_retry_answers_the_same_spoken_words_and_does_not_tell_the_cut_again() {
        let kept = |mark: Option<Value>| {
            let mut again = turn(None).options;
            keep(&mut again, &turn(mark).options);
            marked(&again).cloned()
        };
        let whole = json!({ "entry_id": "e_1", "heard": "so far", "settles": true });
        assert_eq!(kept(Some(whole.clone())), Some(whole));
        assert_eq!(kept(Some(json!({ "heard": "so far" }))), Some(json!({})));
        assert_eq!(kept(None), None, "it was typed");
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

    // Prevents: "shall I pay it?" said aloud, answered aloud, and then a card.
    #[test]
    fn where_cards_ask_the_voice_is_told_to_leave_it_to_them() {
        let policy = |lists: Value| serde_json::from_value(lists).unwrap();
        let mut spoken = turn(Some(json!({})));
        let log = vec![entry("e_1", None)];
        let notice = |record: &TurnRecord, log: &[LoadedEntry]| notice(record, log, &window(log));
        spoken.options.functions = Some(policy(json!({ "allow": [], "ask": ["*"] })));
        let told = notice(&spoken, &log).unwrap();
        assert!(told.contains("tap on a card") && !told.contains("ask whether that is right"));
        assert!(told.contains("read aloud") && told.contains("somebody else's"));

        let after = |text| {
            vec![
                entry("e_1", None),
                entry("n_1", Some((VOICE_NOTICE_KIND, text))),
            ]
        };
        assert_eq!(notice(&spoken, &after(&told)), None);
        assert_eq!(
            notice(&turn(None), &after(&told)).as_deref(),
            Some(TYPED_NOTICE)
        );
        // The limits came later: it is told the other way from then on.
        assert_eq!(notice(&spoken, &after(VOICE_NOTICE)), Some(told));
        // One that asks nothing has no cards.
        spoken.options.functions = Some(policy(json!({ "allow": ["*"] })));
        let told = notice(&spoken, &log).unwrap();
        assert_eq!(told, VOICE_NOTICE);
    }

    #[test]
    fn words_from_the_queue_mark_the_turn_that_takes_them() {
        let row = |entry_id: &str, voice: Option<Value>| -> QueuedMessage {
            let mut row = json!({ "id": entry_id, "session_id": "s", "entry_id": entry_id,
                "queued_at": 1, "message": { "role": "user", "timestamp": 1,
                    "content": [{ "type": "text", "text": "hi" }] } });
            if let Some(voice) = voice {
                row["voice"] = voice;
            }
            serde_json::from_value(row).unwrap()
        };
        let mut taken = turn(None).options;
        assert!(!mark_delivered(&mut taken, &[row("e_typed", None)]));
        assert_eq!(marked(&taken), None);
        let rows = [
            row("e_1", Some(json!({ "returnable": true }))),
            row("e_2", Some(json!({ "heard": "The wait doubles" }))),
            row("e_typed", None),
        ];
        assert!(mark_delivered(&mut taken, &rows));
        assert_eq!(
            marked(&taken),
            Some(&json!({ "entry_id": "e_2", "heard": "The wait doubles" }))
        );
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
                ..SpokenMessage::default()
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
