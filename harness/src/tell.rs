//! `harness::tell` and `harness::peers`: messages between the agents of two
//! chats, whatever harness each runs in
//! (tech-specs/2026-12-agent-messages).
//!
//! A message is a notification with a `sender`: the other agent reads it as a
//! teammate's, never as the person's words. Between two projects, or toward a
//! chat that runs without asking, the person is asked first ([`held`]).

pub mod chat;
pub mod held;
pub mod peers;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::calling_chat::{self, Sender};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::{self, Marks};
use crate::functions::harnesses::{III, wanted_harness};
use crate::functions::send::{self, StartOutcome};
use crate::private_form::{Held, Reader, clean_value, for_the_log};
use crate::stack::boxed;
use crate::types::message::AgentMessage;
use crate::types::turn::{AtMost, Held as HeldTo};
use chat::Chat;

pub const TELL_ID: &str = "harness::tell";
/// The longest message, in characters.
const MESSAGE_MAX: usize = 20_000;
/// The most chats one call writes to.
const TO_MAX: usize = 8;
/// The longest id of a message that is answered, in characters.
const REPLY_TO_MAX: usize = 64;

pub const TELL_DESC: &str = "Write to the agent of another chat, in any harness and account. Use it to coordinate \
work: who changes a file, whether a step is done, a question only that agent can answer. Find chats with \
harness::peers. The other agent reads it as a teammate's message, not as the user's. Its answer comes to you as a \
message: go on with your work or end your turn, and never poll for it. Each delivery says what happened: started (it \
was free and starts now), read_next (it works and reads it at its next step), queued (it reads it when its turn \
ends), waiting_for_person (the user is asked first; you hear if they decline), refused (detail says why; do not try \
another way). At most 20,000 characters: for more, write a file and send its path. Answer only when it helps; no \
thanks or confirmations.";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Recipients {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct TellRequest {
    /// Your own chat's id. iii fills it in, also for `iii call` in the shell
    /// of another harness's agent; where it is missing there, give your
    /// `$III_SESSION_ID`.
    #[serde(default)]
    pub session_id: String,
    /// The chat to write to, or a list of up to 8, as `harness::peers` names
    /// them.
    pub to: Recipients,
    /// Plain text or light Markdown. Say what you need from the other agent;
    /// it knows nothing of your conversation.
    pub message: String,
    /// The `message_id` of the message this answers.
    #[serde(default)]
    pub reply_to: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The other agent was free and starts on it now.
    Started,
    /// It is working and reads it at its next step.
    ReadNext,
    /// It is working and reads it when its turn ends.
    Queued,
    /// The person is asked first.
    WaitingForPerson,
    /// Not delivered.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Told {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub state: State,
    /// Absent when refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TellResponse {
    pub deliveries: Vec<Told>,
}

/// One message on its way, as it is kept while the person is asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub sender: Sender,
    /// What the apps show of who wrote (`peer_message.sender`).
    pub shown: Value,
    pub name: String,
    pub text: String,
    /// What the turn that wrote it may do without asking: the turn that reads it is held
    /// to that too, also when the person let it through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_most: Option<AtMost>,
}

/// Who calls: a chat with a turn running now.
pub struct Caller {
    pub chat: Chat,
    /// The engine's word for it, not the caller's.
    pub verified: bool,
    pub turn_id: String,
    pub at_most: Option<AtMost>,
}

fn invalid(message: impl Into<String>) -> HarnessError {
    HarnessError::InvalidRequest(message.into())
}

/// Whether nobody would see `c`: what a message is shown to the person
/// without, and so what the agent gets it without.
fn hidden(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
        || (c.is_control() && !matches!(c, '\n' | '\t'))
}

/// `text` without what nobody would see in it.
pub(crate) fn visible(text: &str) -> String {
    text.chars().filter(|c| !hidden(*c)).collect()
}

/// The chat that calls, for `harness::tell` and `harness::peers`. The agent of
/// iii's own harness is proven ([`calling_chat`]); another harness's names its
/// chat, which must have a turn running.
pub(crate) async fn caller(deps: &Deps, named: &str) -> Result<Caller, HarnessError> {
    let proven = calling_chat::id(deps).await;
    let verified = proven.is_some();
    let id = proven.unwrap_or_else(|| named.trim().to_string());
    if id.is_empty() {
        return Err(invalid(
            "session_id is missing: give your own chat's id, which $III_SESSION_ID holds",
        ));
    }
    let summary = deps.session().await.summary(&id).await?;
    let chat = Chat::of(&summary.ok_or_else(|| invalid(format!("there is no chat `{id}`")))?);
    if let Some(why) = chat.closed {
        return Err(invalid(format!(
            "this chat {why}, so it writes to no other chat"
        )));
    }
    let (turn_id, at_most) = if chat.harness == III {
        if !verified {
            return Err(invalid(format!(
                "`{id}` runs in iii's own harness: only its agent writes in its name, in its turn"
            )));
        }
        let timeout = deps.cfg().await.session_timeout_ms;
        crate::state::get_turn_unhydrated(&deps.iii, &id, timeout)
            .await?
            .map_or((None, None), |turn| (Some(turn.turn_id), turn.at_most))
    } else {
        let record = ext_turn::get_record(deps, &id).await?;
        let running = record.filter(|record| !record.status.is_terminal());
        (running.map(|record| record.turn_id), None)
    };
    let turn_id = turn_id.ok_or_else(|| {
        invalid(format!(
            "no turn of `{id}` runs now, so it writes to nobody"
        ))
    })?;
    Ok(Caller {
        chat,
        verified,
        turn_id,
        at_most,
    })
}

pub async fn handle(deps: &Deps, req: TellRequest) -> Result<TellResponse, HarnessError> {
    let text = visible(&req.message).trim().to_string();
    let length = text.chars().count();
    if length == 0 {
        return Err(invalid("message is empty"));
    }
    if length > MESSAGE_MAX {
        return Err(invalid(format!(
            "message has {length} characters and at most {MESSAGE_MAX} are sent: write it to a file and send its path"
        )));
    }
    let mut to: Vec<String> = Vec::new();
    for id in match req.to {
        Recipients::One(id) => vec![id],
        Recipients::Many(ids) => ids,
    } {
        let id = id.trim().to_string();
        if !id.is_empty() && !to.contains(&id) {
            to.push(id);
        }
    }
    if to.is_empty() || to.len() > TO_MAX {
        return Err(invalid(format!("to names 1 to {TO_MAX} chats")));
    }
    let mut from = caller(deps, &req.session_id).await?;
    let said = Said {
        text,
        reply_to: req.reply_to.map(|id| visible(&id)),
    };
    let mut deliveries = Vec::new();
    for id in to {
        deliveries.push(one(deps, &mut from, &id, &said).await);
    }
    Ok(TellResponse { deliveries })
}

/// What an agent wrote to another chat, without what nobody would see in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Said {
    text: String,
    reply_to: Option<String>,
}

impl Said {
    /// The same as the chat `to` may get it. An agent of another harness reads
    /// its workers' answers as they come, so its words can have a private value
    /// in them. Like a worker's `harness::send`, the message is not taken in when
    /// nobody could check it.
    async fn without_private_values(
        &self,
        deps: &Deps,
        from: &Caller,
        to: &str,
    ) -> Result<Self, HarnessError> {
        let Said { text, reply_to } = cut(deps, &from.chat.session_id, to, self).await?;
        // Shortened after the cut: a part of a value is not known for one.
        let reply_to = reply_to
            .map(|id| crate::text::one_line(&id, REPLY_TO_MAX))
            .filter(|id| !id.is_empty());
        Ok(Self { text, reply_to })
    }
}

/// `said` by the chat `by` as the chat `to` may get it: without private values.
async fn cut<T>(deps: &Deps, by: &str, to: &str, said: &T) -> Result<T, HarnessError>
where
    T: Serialize + serde::de::DeserializeOwned,
{
    let clean = clean_value(deps, Reader::sent(Some(to), by), json!(said)).await;
    let clean = clean.and_then(|it| serde_json::from_value(it).map_err(|_| Held::Unchecked));
    clean.map_err(send::not_taken_in)
}

/// The message as `from`'s agent sends it. All that is kept, shown and sent of
/// it is made from this, so private values are cut before it: out of the words
/// ([`Said`]), and out of the chat's title and folder ([`chat::told`]).
fn written(from: &Caller, text: &str, reply_to: Option<&str>) -> Message {
    let id = format!("msg_{}", uuid::Uuid::new_v4().simple());
    let chat = &from.chat;
    let title = Some(chat.title.clone()).filter(|title| !title.is_empty());
    let mut sender = Sender::session(&chat.session_id, title);
    sender.other.insert("harness".into(), json!(chat.harness));
    sender.other.insert("message_id".into(), json!(id));
    sender.other.insert("verified".into(), json!(from.verified));
    if let Some(reply_to) = reply_to {
        sender.other.insert("reply_to".into(), json!(reply_to));
    }
    Message {
        id,
        sender,
        shown: json!({
            "name": chat.name(),
            "session_id": chat.session_id,
            "folder": chat.folder,
            "folder_name": chat.folder_name(),
            "where": "this_computer",
        }),
        name: chat.name().to_string(),
        text: text.to_string(),
        at_most: from.at_most,
    }
}

/// Send `message` to the chat `id`, or ask the person, or say why not.
async fn one(deps: &Deps, from: &mut Caller, id: &str, said: &Said) -> Told {
    let mut told = Told {
        session_id: id.to_string(),
        title: None,
        state: State::Refused,
        message_id: None,
        detail: None,
    };
    let own = from.chat.session_id.clone();
    let mut to = match deps.session().await.summary(id).await {
        Ok(Some(summary)) => Chat::of(&summary),
        Ok(None) => {
            told.detail = Some("There is no such chat. harness::peers lists them.".into());
            return told;
        }
        Err(error) => {
            told.detail = Some(format!(
                "The chat could not be read ({error}). Try once more."
            ));
            return told;
        }
    };
    chat::told(deps, &own, &own, std::slice::from_mut(&mut to)).await;
    told.title = Some(to.name().to_string());
    if to.session_id == own {
        told.detail = Some("This is your own chat.".into());
        return told;
    }
    if let Some(why) = to.closed {
        told.detail = Some(format!("It {why}."));
        return told;
    }
    let said = match said.without_private_values(deps, from, id).await {
        Ok(said) => said,
        Err(error) => {
            told.detail = Some(format!("It was not delivered: {error}"));
            return told;
        }
    };
    chat::told(deps, &own, id, std::slice::from_mut(&mut from.chat)).await;
    let message = written(from, &said.text, said.reply_to.as_deref());
    let message_id = message.id.clone();
    match route(deps, from, &to, message).await {
        Ok((state, detail)) => {
            told.state = state;
            told.detail = detail;
            if state != State::Refused {
                told.message_id = Some(message_id);
            }
        }
        Err(error) => {
            let error = error.to_string();
            tracing::warn!(
                from = own,
                to = id,
                error = for_the_log(&error),
                "a message to another chat was not delivered"
            );
            told.detail = Some(format!("It was not delivered: {error}"));
        }
    }
    told
}

async fn route(
    deps: &Deps,
    from: &Caller,
    to: &Chat,
    message: Message,
) -> Result<(State, Option<String>), HarnessError> {
    // Before the person is asked: their yes would not change it.
    if to.harness != III {
        send::held_by_iii_only(from.at_most, "another harness")?;
    }
    let pair = held::pair(deps, &from.chat.session_id, &to.session_id).await?;
    if pair.allowed {
        return Ok((
            deliver(deps, &to.session_id, &message, "rule", None).await?,
            None,
        ));
    }
    // Whatever brought the question up may be gone: the no holds.
    if pair.refuses(deps, from).await? {
        return Ok(held::refused());
    }
    let (from_free, to_free) = (
        chat::runs_without_asking(deps, &from.chat, false).await,
        chat::runs_without_asking(deps, to, true).await,
    );
    let Some(why) = chat::asks(&from.chat, to, from_free, to_free) else {
        let state = deliver(deps, &to.session_id, &message, "direct", None).await?;
        return Ok((state, None));
    };
    held::hold(deps, from, to, message, why).await
}

/// [`inject_from`](send::inject_from), once for one entry id: an answer is
/// carried out again after an error or a restart. A chat of another harness
/// tells its repeats itself, by the turns it launched, and one of iii's is told
/// apart by the same note: an entry can stand in its transcript though the turn
/// that was to read it never began. A crash before the note gives it twice
/// rather than never.
async fn inject_once(
    deps: &Deps,
    to: &str,
    message: AgentMessage,
    entry_id: &str,
    marks: Marks<'_>,
    held: HeldTo,
) -> Result<StartOutcome, HarnessError> {
    let session = deps.session().await;
    let stored = session.stored(to).await?;
    let own = wanted_harness(None, Some(to), stored.as_ref())? == III;
    if own && let Some(before) = ext_turn::launched(deps, to, entry_id).await? {
        return Ok(StartOutcome::deduplicated(&before));
    }
    let sent = boxed(|| send::inject_from(deps, to, message, Some(entry_id), marks, held)).await?;
    if own {
        ext_turn::mark_launched(deps, to, entry_id, &sent.turn_id).await;
    }
    Ok(sent)
}

/// [`deliver`] a message that waited for the person, who said yes. A private
/// value in it may have been stored since it was cut.
async fn deliver_after_a_yes(
    deps: &Deps,
    to: &str,
    message: &Message,
    question_id: &str,
) -> Result<State, HarnessError> {
    let by = message.sender.session_id().unwrap_or_default();
    let message = cut(deps, by, to, message).await?;
    deliver(deps, to, &message, "person", Some(question_id)).await
}

/// Give `message` to the chat `to`: once, however often it is tried.
pub(crate) async fn deliver(
    deps: &Deps,
    to: &str,
    message: &Message,
    how: &str,
    question_id: Option<&str>,
) -> Result<State, HarnessError> {
    let mut peer = json!({
        "v": 1,
        "sender": message.shown,
        "how": how,
        "msg_id": message.id,
        "chars_total": message.text.encode_utf16().count(),
    });
    if let Some(question_id) = question_id {
        peer["question_id"] = json!(question_id);
    }
    let entry_id = format!("e_{}", message.id);
    let origin = json!({ "notification": true, "peer_message": peer });
    let text = format!(
        "[notification] Message from {}\n\n{}",
        message.name, message.text
    );
    let marks = Marks {
        origin: Some(&origin),
        sender: Some(&message.sender),
        at_once: true,
    };
    let sent = inject_once(
        deps,
        to,
        AgentMessage::user_text(text),
        &entry_id,
        marks,
        HeldTo::Also(message.at_most),
    )
    .await?;
    tracing::info!(from = message.sender.session_id(), to, message_id = %message.id, how, "a message went to another chat");
    // A turn of iii's reads what waits at its next step; one of another
    // harness that did not take it reads it when it ends.
    Ok(match (sent.merged, sent.queued) {
        (true, _) => State::ReadNext,
        (false, true) => State::Queued,
        (false, false) => State::Started,
    })
}

#[cfg(test)]
mod tests;
