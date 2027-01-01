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
use crate::stack::boxed;
use crate::types::message::AgentMessage;
use chat::Chat;

pub const TELL_ID: &str = "harness::tell";
/// The longest message, in characters.
const MESSAGE_MAX: usize = 20_000;
/// The most chats one call writes to.
const TO_MAX: usize = 8;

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
}

/// Who calls: a chat with a turn running now.
pub struct Caller {
    pub chat: Chat,
    /// The engine's word for it, not the caller's.
    pub verified: bool,
    pub turn_id: String,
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
    let proven = calling_chat::current(deps).await;
    let verified = proven.is_some();
    let id = proven
        .and_then(|sender| sender.session_id)
        .unwrap_or_else(|| named.trim().to_string());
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
    let turn_id = if chat.harness == III {
        if !verified {
            return Err(invalid(format!(
                "`{id}` runs in iii's own harness: only its agent writes in its name, in its turn"
            )));
        }
        let timeout = deps.cfg().await.session_timeout_ms;
        crate::state::get_turn_unhydrated(&deps.iii, &id, timeout)
            .await?
            .map(|turn| turn.turn_id)
    } else {
        ext_turn::get_record(deps, &id)
            .await?
            .filter(|record| !record.status.is_terminal())
            .map(|record| record.turn_id)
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
    let from = caller(deps, &req.session_id).await?;
    let reply_to = req
        .reply_to
        .map(|id| crate::description::one_line(&visible(&id), 64))
        .filter(|id| !id.is_empty());
    let mut deliveries = Vec::new();
    for id in to {
        let message = written(&from, &text, reply_to.as_deref());
        deliveries.push(one(deps, &from, &id, message).await);
    }
    Ok(TellResponse { deliveries })
}

/// The message as `from`'s agent sends it.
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
    }
}

/// Send `message` to the chat `id`, or ask the person, or say why not.
async fn one(deps: &Deps, from: &Caller, id: &str, message: Message) -> Told {
    let mut told = Told {
        session_id: id.to_string(),
        title: None,
        state: State::Refused,
        message_id: None,
        detail: None,
    };
    let message_id = message.id.clone();
    let to = match deps.session().await.summary(id).await {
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
    told.title = Some(to.name().to_string());
    if to.session_id == from.chat.session_id {
        told.detail = Some("This is your own chat.".into());
        return told;
    }
    if let Some(why) = to.closed {
        told.detail = Some(format!("It {why}."));
        return told;
    }
    match route(deps, from, &to, message).await {
        Ok((state, detail)) => {
            told.state = state;
            told.detail = detail;
            if state != State::Refused {
                told.message_id = Some(message_id);
            }
        }
        Err(error) => {
            tracing::warn!(from = %from.chat.session_id, to = id, %error, "a message to another chat was not delivered");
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
    let pair = held::pair(deps, &from.chat.session_id, &to.session_id).await?;
    if pair.allowed {
        return Ok((
            deliver(deps, &to.session_id, &message, "rule", None).await?,
            None,
        ));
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
/// tells its repeats itself, by the turns it launched: its transcript does not
/// say whether the agent got the entry.
async fn inject_once(
    deps: &Deps,
    to: &str,
    message: AgentMessage,
    entry_id: &str,
    marks: Marks<'_>,
) -> Result<StartOutcome, HarnessError> {
    let session = deps.session().await;
    let stored = session.stored(to).await?;
    if wanted_harness(None, Some(to), stored.as_ref())? == III {
        let timeout = deps.cfg().await.session_timeout_ms;
        // The queue first: what leaves it is in the transcript by then.
        let queue = crate::state::list_queued(&deps.iii, to, timeout).await?;
        let queued = queue.iter().any(|row| row.entry_id == entry_id);
        if queued || session.entry(to, entry_id).await?.is_some() {
            let turn = crate::state::get_turn(&deps.iii, to, timeout).await?;
            return Ok(StartOutcome {
                session_id: to.to_string(),
                turn_id: turn.map(|turn| turn.turn_id).unwrap_or_default(),
                merged: false,
                queued,
                deduplicated: true,
                reasoning: None,
            });
        }
    }
    boxed(|| send::inject_from(deps, to, message, Some(entry_id), marks)).await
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
    let sent = inject_once(deps, to, AgentMessage::user_text(text), &entry_id, marks).await?;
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
