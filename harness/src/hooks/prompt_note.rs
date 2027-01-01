//! What a hook tells another harness's agent with a message
//! (`harness::hook::on-pre-prompt`). The harness asks once per turn, before it
//! hands the message over, and the text goes beside the message, never into
//! it: in it, the agent would read it as the person's own words.
//!
//! It is the turn's `note`. A harness that does not declare `notes` is not
//! asked for, and one that does says in its answer whether the note goes with
//! this message: a message that answers a card reaches no agent as a prompt.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{HookPoint, PreviousTurn, PromptMessage, prompt_attachments};
use crate::clients::session::SessionClient;
use crate::deps::Deps;
use crate::functions::ext_turn::ExtTurnRecord;
use crate::private_form::Reader;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::window::{MODEL_NOTICE, notice_data, replayed};

/// The longest a message waits for its note. The session's lock is held
/// meanwhile, and a Stop waits for it.
pub(crate) const ASKED_FOR: Duration = Duration::from_secs(5);

/// The most an agent gets beside one message, what was said aloud included, in
/// the units JavaScript counts text in: Claude Code takes 10,000 of them from a
/// hook and puts anything longer into a file.
const BESIDE: usize = 9_500;

/// Its first words are how acp-client knows it in an agent's history
/// (`history.rs`, `HOOK_NOTE`).
const HEAD: &str = "[Note from a hook in iii, not from the person. It goes with their message, for you \
     to know.]";

const CUT: &str = " …(truncated)";

/// What the hooks said, one text each, in the order they were asked.
pub(crate) struct Told(Vec<String>);

/// Ask the hooks about the `message` that opens the turn `record`, after the
/// chat's `previous` one; `None` when they have said nothing by `deadline`.
pub(crate) async fn ask(
    deps: &Deps,
    record: &ExtTurnRecord,
    previous: Option<&ExtTurnRecord>,
    message: &AgentMessage,
    entry_id: &str,
    deadline: Instant,
) -> Option<Told> {
    let AgentMessage::User(user) = message else {
        return None;
    };
    let text = ContentBlock::join_text(&user.content);
    if is_command(&text) {
        return None;
    }
    if !deps.hooks.judged(HookPoint::PrePrompt) {
        return None;
    }
    // Who wrote it: an observer's notification opens a turn too. Without the
    // entry nobody can say, and a hook must not take it for the person's.
    let session = deps.session().await;
    let entry = session.entry(&record.session_id, entry_id);
    let entry = match tokio::time::timeout_at(deadline.into(), entry).await {
        Ok(Ok(Some(entry))) => entry,
        missing => {
            let error = missing.map(|found| found.err().map(|error| error.to_string()));
            tracing::warn!(session_id = %record.session_id, entry_id, ?error,
                "the hooks are not asked about a message that could not be read");
            return None;
        }
    };
    let prompt = PromptMessage {
        entry_id: entry_id.to_string(),
        text,
        attachments: prompt_attachments(&user.content),
        origin: entry.get("origin").filter(|o| !o.is_null()).cloned(),
    };
    let mut input = super::foreign::envelope(HookPoint::PrePrompt, record);
    input["prompt"] = json!([prompt]);
    if let Some(previous) = previous {
        input["previous_turn"] = json!(PreviousTurn {
            turn_id: previous.turn_id.clone(),
            status: previous.status,
        });
    }
    if let Some(parent) = &record.parent_session_id {
        input["parent_session_id"] = json!(parent);
    }
    let hooks = &deps.hooks;
    let observers = hooks.iii.observers(HookPoint::PrePrompt.function_id());
    let outcome = hooks
        .call_point_with(
            HookPoint::PrePrompt,
            input,
            observers,
            None,
            Some(deadline),
            deps,
            Reader::agent(&record.session_id),
        )
        .await?;
    texts(&outcome.append_messages)
}

/// What the chat keeps as told with `entry_id` ([`Told::keep`]): that message
/// is handed over again, and its hooks have answered.
pub(crate) async fn told_before(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    deadline: Instant,
) -> Option<Told> {
    let session = deps.session().await;
    let mut texts = Vec::new();
    loop {
        let id = notice_id(entry_id, texts.len());
        let Ok(Ok(Some(entry))) =
            tokio::time::timeout_at(deadline.into(), session.entry(session_id, &id)).await
        else {
            break;
        };
        let Some(text) = entry.pointer("/data/text").and_then(Value::as_str) else {
            break;
        };
        texts.push(text.to_string());
    }
    (!texts.is_empty()).then_some(Told(texts))
}

/// A command is no message to add to: `/` and `!` alone, since `#` and `&`
/// open ordinary messages too. A worker drops what nobody sees before one.
fn is_command(text: &str) -> bool {
    let drawn = |c: char| c.is_alphanumeric() || c.is_ascii_graphic();
    text.trim_start_matches(|c| !drawn(c))
        .starts_with(['/', '!'])
}

/// What the chat keeps of one `text`. An iii turn that goes on in this chat
/// (`harness::switch`) replays the message: under the line, or iii's model
/// would read a hook's words as the person's.
fn notice(text: &str) -> Value {
    let message = json!({
        "role": "user",
        "content": [{ "type": "text", "text": format!("{HEAD}\n{text}") }],
        "timestamp": AgentMessage::now_ms(),
    });
    let mut data = notice_data("hook", &message);
    data["text"] = json!(text);
    data
}

fn notice_id(entry_id: &str, index: usize) -> String {
    format!("{entry_id}_note_{index}")
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The start of `text` that takes `most` units, with a mark that it is one.
fn cut(text: &str, most: usize) -> String {
    let mut left = most.saturating_sub(units(CUT));
    let end = text.char_indices().find(|(_, c)| {
        let fits = c.len_utf16() <= left;
        left = left.saturating_sub(c.len_utf16());
        !fits
    });
    format!("{}{CUT}", &text[..end.map_or(text.len(), |(at, _)| at)])
}

/// The text of the `messages` alone: a call or a picture in one is no note.
fn texts(messages: &[Value]) -> Option<Told> {
    let texts: Vec<String> = messages
        .iter()
        .filter_map(|message| {
            let data = notice_data("", &replayed(message)?);
            let text = data["text"].as_str()?.trim();
            (!text.is_empty()).then(|| text.to_string())
        })
        .collect();
    (!texts.is_empty()).then_some(Told(texts))
}

impl Told {
    /// Put it into the turn's `payload`. The part that does not fit beside what
    /// was said aloud is cut, and what stays is what [`Told::keep`] keeps.
    pub(crate) fn put(&mut self, payload: &mut Value) {
        let taken = units(payload["said"].as_str().unwrap_or_default()) + units(HEAD);
        let mut left = BESIDE.saturating_sub(taken);
        self.0.retain_mut(|text| {
            let whole = units(text);
            if whole > left {
                tracing::warn!(left, whole, "cut what a hook told another harness's agent");
                *text = cut(text, left);
            }
            let fits = whole <= left || left > units(CUT);
            left = left.saturating_sub(whole);
            fits
        });
        if self.0.is_empty() {
            return;
        }
        payload["note"] = json!(format!("{HEAD}\n{}", self.0.join("\n\n")));
    }

    /// Keep it in the chat, where whoever reads along sees what the agent was
    /// told. Only for a note its worker takes with the message `entry_id`: one
    /// handed over again is kept once. A turn that ends before the prompt goes
    /// out leaves its note here, which the next hooks learn from
    /// `previous_turn`.
    pub(crate) async fn keep(
        &self,
        session: &SessionClient,
        session_id: &str,
        turn_id: &str,
        entry_id: &str,
    ) {
        for (index, text) in self.0.iter().enumerate() {
            let kept = session
                .append_custom(
                    session_id,
                    MODEL_NOTICE,
                    notice(text),
                    &notice_id(entry_id, index),
                    Some(&json!({ "turn_id": turn_id })),
                )
                .await;
            if let Err(error) = kept {
                tracing::warn!(session_id, %error, "what a hook told the agent is not in the chat");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(texts: &[&str]) -> Told {
        Told(texts.iter().map(|text| text.to_string()).collect())
    }

    #[test]
    fn only_text_is_a_note() {
        let say = |content: Value| json!({ "role": "user", "content": content });
        let messages = [
            say(json!([{ "type": "text", "text": " \n" }])),
            say(json!([])),
            json!(1),
            say(json!([{ "type": "text", "text": "Ana likes rye." }])),
        ];
        assert!(texts(&messages[..3]).is_none());
        assert_eq!(texts(&messages).unwrap().0, ["Ana likes rye."]);
    }

    // Prevents: a note the chat shows and Claude Code's `/status` never takes.
    #[test]
    fn a_command_is_one_behind_what_nobody_sees() {
        for text in ["/status", "\n !ls", "\u{200b}/status", "\u{feff} /status"] {
            assert!(is_command(text), "{text:?}");
        }
        for text in ["# Bread", "& more", "1/2 cup", "日本/東京", "", "\u{200b}"] {
            assert!(!is_command(text), "{text:?}");
        }
    }

    // Prevents: a hook's words read as the person's, or as what was said
    // aloud.
    #[test]
    fn it_goes_beside_the_message_under_a_line_of_its_own() {
        let mut payload = json!({ "message": "hello" });
        told(&["one", "two"]).put(&mut payload);
        assert_eq!(payload["message"], "hello");
        assert_eq!(payload["note"], format!("{HEAD}\none\n\ntwo"));

        let mut payload = json!({ "said": "[Said aloud here]" });
        told(&["one"]).put(&mut payload);
        assert_eq!(payload["said"], "[Said aloud here]");
    }

    // Prevents: a chat that goes on in iii (`harness::switch`) giving its model
    // a hook's words as the person's, and a reader of the chat iii's line.
    #[test]
    fn iii_replays_it_under_the_same_line() {
        let entry = json!({ "entry_id": "e_note_0",
            "custom": { "custom_type": MODEL_NOTICE, "data": notice("Ana likes rye.") } });
        let entries = [serde_json::from_value(entry).unwrap()];
        let window = crate::window::build("s1", &entries, 0, &Default::default(), None, None);
        let [(_, AgentMessage::User(message))] = &window.candidate[..] else {
            panic!("one message");
        };
        let replayed = ContentBlock::join_text(&message.content);
        assert_eq!(replayed, format!("{HEAD}\nAna likes rye."));
        assert_eq!(notice("Ana likes rye.")["text"], "Ana likes rye.");
    }

    // Prevents: a text so long that Claude Code hands its model a file name
    // instead, and a chat that shows more than the agent got.
    #[test]
    fn what_does_not_fit_is_cut_and_not_kept() {
        let mut payload = json!({ "said": "s".repeat(6_000) });
        let mut note = told(&["short", &"🍞".repeat(BESIDE), "never"]);
        note.put(&mut payload);
        let all = payload["note"].as_str().unwrap();
        let units = units(all) + 6_000;
        assert!((9_400..10_000).contains(&units), "{units}");
        assert_eq!(note.0.len(), 2);
        assert!(note.0[1].ends_with("(truncated)"));
        assert!(all.contains("short") && !all.contains("never"));
    }
}
