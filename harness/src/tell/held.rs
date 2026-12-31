//! A message that waits for the person: the card in the chat that would get
//! it, and what their answer does.
//!
//! The card stands in the transcript, where the person reads the message; its
//! entries are [`PERSON_ONLY`], so no model reads it before they allow it.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::chat::{Ask, Chat};
use super::{Caller, Message, State};
use crate::ask::{
    AskAbout, AskClass, AskOption, AskQuestion, AskRequest, AskResponse, AskStatus, CardObjects,
};
use crate::ask_store::{Entry, WithdrawRequest};
use crate::clients::session::PERSON_ONLY;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::Marks;
use crate::state::{state_delete, state_get, state_set};
use crate::types::content::ContentBlock;
use crate::types::event::StopReason;
use crate::types::message::{
    AgentMessage, FunctionResultMessage, FunctionResultRoleTag, empty_assistant,
};

/// Who takes the answer: matched in [`crate::ask_store`].
pub const DELIVER_TO: &str = "harness::tell";
/// One row per two chats that have to do with each other.
pub const SCOPE: &str = "harness_tell";
const DELIVER: &str = "Deliver";
const DECLINE: &str = "Decline";
/// The most messages of one chat that wait behind one card.
const WAITING_MAX: usize = 5;
/// The most of a message a card carries, in bytes: the whole card stays under
/// [`crate::ask::MAX_CARD_OBJECT_BYTES`] however its text is escaped.
const BODY_MAX: usize = 6_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    /// The two chats.
    #[serde(default)]
    pub chats: Vec<String>,
    /// The person delivered a message between them: they write freely.
    #[serde(default)]
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<Waiting>,
    /// The person said no: `turn_id` of `from` writes no more to the other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declined: Vec<Declined>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Waiting {
    pub to: String,
    pub question_id: String,
    pub message: Message,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Declined {
    pub from: String,
    pub turn_id: String,
}

fn key(one: &str, other: &str) -> String {
    let (a, b) = if one < other {
        (one, other)
    } else {
        (other, one)
    };
    format!("{a}|{b}")
}

fn lock(key: &str) -> String {
    format!("harness-tell:{key}")
}

pub async fn pair(deps: &Deps, one: &str, other: &str) -> Result<Pair, HarnessError> {
    read(deps, &key(one, other)).await
}

async fn read(deps: &Deps, key: &str) -> Result<Pair, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let row = state_get(&deps.iii, SCOPE, key, timeout).await?;
    if row.is_null() {
        return Ok(Pair::default());
    }
    serde_json::from_value(row)
        .map_err(|error| HarnessError::State(format!("{SCOPE} {key}: {error}")))
}

async fn write(deps: &Deps, key: &str, pair: &Pair) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    state_set(&deps.iii, SCOPE, key, json!(pair), timeout).await
}

/// Keep `message` and ask the person, or put it behind the one they are asked
/// about already.
pub(super) async fn hold(
    deps: &Deps,
    from: &Caller,
    to: &Chat,
    message: Message,
    why: Ask,
) -> Result<(State, Option<String>), HarnessError> {
    let key = key(&from.chat.session_id, &to.session_id);
    let guard = deps.locks.guard(&lock(&key)).await;
    let mut pair = read(deps, &key).await?;
    if pair.allowed {
        // Answered just now.
        drop(guard);
        let state = super::deliver(deps, &to.session_id, &message, "rule", None).await?;
        return Ok((state, None));
    }
    let own = &from.chat.session_id;
    if (pair.declined.iter()).any(|no| no.from == *own && no.turn_id == from.turn_id) {
        let detail = "The person declined a message to this chat. Go on without it and do not send it another way.";
        return Ok((State::Refused, Some(detail.into())));
    }
    // A card that was dismissed or withdrawn takes what waited for it along.
    if let Some(first) = pair.waiting.iter().find(|w| w.to == to.session_id) {
        let card = crate::ask_store::find(deps, &first.to, &first.question_id).await?;
        if !card.is_some_and(|card| card.is_open()) {
            pair.waiting.retain(|w| w.to != to.session_id);
        }
    }
    let ahead: Vec<&Waiting> = pair
        .waiting
        .iter()
        .filter(|w| w.to == to.session_id)
        .collect();
    if ahead.len() >= WAITING_MAX {
        let detail = format!(
            "{WAITING_MAX} messages to this chat wait for the person already. Go on with other work."
        );
        return Ok((State::Refused, Some(detail)));
    }
    let open = ahead.first().map(|first| first.question_id.clone());
    let question_id = open.clone().unwrap_or_else(|| format!("am_{}", message.id));
    let (request, card) = card(&message, why);
    pair.chats = vec![own.clone(), to.session_id.clone()];
    pair.waiting.push(Waiting {
        to: to.session_id.clone(),
        question_id: question_id.clone(),
        message: message.clone(),
    });
    // Before the card, so that no answer finds nothing to deliver.
    write(deps, &key, &pair).await?;
    if open.is_none()
        && let Err(error) = ask(deps, to, &question_id, request, card).await
    {
        pair.waiting.retain(|w| w.message.id != message.id);
        write(deps, &key, &pair).await?;
        return Err(error);
    }
    let detail = "The person is asked in that chat. The message goes when they say yes; you hear if they decline.";
    Ok((State::WaitingForPerson, Some(detail.into())))
}

/// Ask the person in the chat that would get the message: the card, and the
/// two entries that show it there, as a harness worker writes its own.
async fn ask(
    deps: &Deps,
    to: &Chat,
    question_id: &str,
    request: AskRequest,
    card: CardObjects,
) -> Result<(), HarnessError> {
    let chat = to.session_id.as_str();
    let turn_id = question_id;
    let deliver_to = Some(DELIVER_TO.into());
    crate::ask_store::accept_card(
        deps,
        chat,
        turn_id,
        question_id,
        &request,
        &card,
        deliver_to,
    )
    .await?;
    let mut arguments = json!(request);
    arguments["held_message"] = json!(card.held_message);
    let shown = AskResponse {
        status: AskStatus::AwaitingAnswer,
        question_id: question_id.into(),
        session_id: chat.into(),
        turn_id: turn_id.into(),
        questions: request.questions,
        about: request.about,
        expires_in_min: None,
        on_expiry: request.on_expiry,
        card,
    };
    let function_id = crate::functions::ASK_ID;
    let mut call = empty_assistant("harness", "");
    call.stop_reason = StopReason::FunctionCall;
    call.content = vec![ContentBlock::FunctionCall {
        id: question_id.into(),
        function_id: function_id.into(),
        arguments,
    }];
    let result = FunctionResultMessage {
        role: FunctionResultRoleTag::FunctionResult,
        function_call_id: question_id.into(),
        function_id: function_id.into(),
        content: vec![ContentBlock::text("Waiting for the person's answer.")],
        details: json!(shown),
        is_error: false,
        timestamp: AgentMessage::now_ms(),
    };
    let origin = json!({ PERSON_ONLY: true });
    let entries = [
        (
            format!("e_{question_id}_card"),
            AgentMessage::Assistant(call),
        ),
        (
            format!("e_{question_id}_waits"),
            AgentMessage::FunctionResult(result),
        ),
    ];
    let session = deps.session().await;
    for (id, entry) in &entries {
        let written = session
            .append(chat, entry, Some(id), None, Some(&origin))
            .await;
        if let Err(error) = written {
            // Nobody says yes to a message they can't read.
            withdraw(deps, chat, question_id).await;
            return Err(error);
        }
    }
    Ok(())
}

/// The question as the apps draw it (`held_message` v1).
fn card(message: &Message, why: Ask) -> (AskRequest, CardObjects) {
    let cut = &message.text[..message.text.floor_char_boundary(BODY_MAX)];
    let whole = cut.len() == message.text.len();
    let body = if whole {
        cut
    } else {
        // At the end of a line, when there is one.
        cut.rfind('\n')
            .filter(|at| *at > 0)
            .map_or(cut, |at| &cut[..at])
    };
    let mut held = json!({
        "v": 1,
        "sender": message.shown,
        "body": body,
        "complete": whole,
        "lines_total": message.text.lines().count(),
        "chars_total": message.text.encode_utf16().count(),
        "reason": why.id(),
        "reason_text": why.text(),
        "expires_ms": null,
        "choices": [
            { "id": "deliver", "kind": "deliver", "label": DELIVER },
            { "id": "decline", "kind": "decline", "label": DECLINE },
        ],
        "asked_ms": AgentMessage::now_ms(),
    });
    if !whole {
        held["truncated"] = json!(true);
    }
    let option = |label: &str, description: &str| AskOption {
        label: label.into(),
        description: Some(description.into()),
        recommended: false,
    };
    let request = AskRequest {
        questions: vec![AskQuestion {
            header: "Message".into(),
            question: format!("Deliver the message from {}?", message.name),
            multi_select: false,
            options: vec![
                option(DELIVER, "And let these two write to each other"),
                option(DECLINE, "The sender is told"),
            ],
            free_text: false,
        }],
        about: AskAbout {
            class: AskClass::Security,
            why: Some("A message from another conversation".into()),
            ..AskAbout::default()
        },
        expires_in_min: None,
        on_expiry: Default::default(),
    };
    let card = CardObjects {
        held_message: held.as_object().cloned(),
        ..CardObjects::default()
    };
    (request, card)
}

/// The person answered a card of [`hold`]. `false`: nothing waited for it.
pub async fn answered(deps: &Deps, entry: &Entry) -> bool {
    let chosen = entry
        .answers
        .as_ref()
        .and_then(|answers| answers.first())
        .and_then(|answer| answer.choice.as_deref());
    let result = settle(deps, entry, chosen == Some(DELIVER)).await;
    result.unwrap_or_else(|error| {
        tracing::error!(session_id = %entry.session_id, question_id = %entry.question_id, %error, "the person's answer to a message was not carried out");
        false
    })
}

async fn settle(deps: &Deps, entry: &Entry, yes: bool) -> Result<bool, HarnessError> {
    let Some(from) = sender_of(entry) else {
        return Ok(false);
    };
    let key = key(from, &entry.session_id);
    let guard = deps.locks.guard(&lock(&key)).await;
    let mut pair = read(deps, &key).await?;
    if yes {
        // Carried out before a restart: nothing is left to deliver.
        if pair.allowed && pair.waiting.is_empty() {
            return Ok(true);
        }
        // Both ways: what waits in the other chat goes too.
        pair.allowed = true;
        pair.declined.clear();
        let waiting = pair.waiting.clone();
        let mut delivered = false;
        let mut failed = Vec::new();
        for w in &waiting {
            let question = Some(w.question_id.as_str());
            match super::deliver(deps, &w.to, &w.message, "person", question).await {
                Ok(_) => delivered |= w.question_id == entry.question_id,
                Err(error) => {
                    tracing::warn!(to = %w.to, message_id = %w.message.id, %error, "a message the person let through was not delivered");
                    failed.push(w);
                }
            }
        }
        pair.waiting.clear();
        write(deps, &key, &pair).await?;
        drop(guard);
        let other = waiting.iter().find(|w| w.question_id != entry.question_id);
        if let Some(other) = other {
            withdraw(deps, &other.to, &other.question_id).await;
        }
        for w in failed {
            let text = "A message you sent to another chat could not be delivered, though the person allowed it. \
                        Send it again if it still matters.";
            notify(deps, &w.message, text).await;
        }
        return Ok(delivered);
    }
    let declined: Vec<Waiting> = pair
        .waiting
        .extract_if(.., |w| w.to == entry.session_id)
        .collect();
    let Some(first) = declined.first() else {
        return Ok(false);
    };
    let title = deps.session().await.summary(&entry.session_id).await;
    let title = title
        .ok()
        .flatten()
        .map(|summary| Chat::of(&summary).name().to_string());
    let text = format!(
        "The person declined your message to \"{}\": it was not delivered. Go on without it and do not send it \
         another way.",
        title.as_deref().unwrap_or("another conversation")
    );
    pair.declined.retain(|no| no.from != from);
    write(deps, &key, &pair).await?;
    // Told first: the turn that hears it is the one that may not insist.
    if let Some(turn_id) = notify(deps, &first.message, &text).await {
        pair.declined.push(Declined {
            from: from.to_string(),
            turn_id,
        });
        write(deps, &key, &pair).await?;
    }
    Ok(true)
}

fn sender_of(entry: &Entry) -> Option<&str> {
    entry.card.held_message.as_ref()?.get("sender")?["session_id"].as_str()
}

/// Tell the chat that wrote what became of it; the turn that reads it.
async fn notify(deps: &Deps, message: &Message, text: &str) -> Option<String> {
    let to = message.sender.session_id()?;
    let sent = Box::pin(crate::functions::send::inject_from(
        deps,
        to,
        AgentMessage::user_text(format!("[notification] {text}")),
        Some(&format!("e_{}_told", message.id)),
        Marks {
            origin: Some(&json!({ "notification": true })),
            at_once: true,
            ..Marks::default()
        },
    ))
    .await;
    match sent {
        Ok(sent) => Some(sent.turn_id),
        Err(error) => {
            tracing::warn!(session_id = to, %error, "a chat was not told what became of its message");
            None
        }
    }
}

async fn withdraw(deps: &Deps, session_id: &str, question_id: &str) {
    let request = WithdrawRequest {
        session_id: session_id.into(),
        question_id: question_id.into(),
        reason: None,
        detail: None,
    };
    if let Err(error) = crate::ask_store::withdraw(deps, request).await {
        tracing::warn!(session_id, question_id, %error, "could not withdraw a message's card");
    }
}

/// A chat was deleted: what it had with others goes, and a card that asks
/// about its messages.
pub async fn forget(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows: Vec<Value> = crate::state::list_values(&deps.iii, SCOPE, timeout).await?;
    for pair in rows
        .into_iter()
        .filter_map(|row| serde_json::from_value::<Pair>(row).ok())
    {
        let [one, other] = pair.chats.as_slice() else {
            continue;
        };
        if one != session_id && other != session_id {
            continue;
        }
        let key = key(one, other);
        let _guard = deps.locks.guard(&lock(&key)).await;
        for w in pair.waiting.iter().filter(|w| w.to != session_id) {
            withdraw(deps, &w.to, &w.question_id).await;
        }
        state_delete(&deps.iii, SCOPE, &key, timeout).await?;
    }
    Ok(())
}
