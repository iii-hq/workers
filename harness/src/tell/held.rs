//! A message that waits for the person: the card in the chat that would get
//! it, and what their answer does.
//!
//! The card stands in the transcript, where the person reads the message; its
//! entries are [`PERSON_ONLY`], so no model reads it before they allow it.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::chat::{self, Ask, Chat};
use super::{Caller, Message, State};
use crate::ask::{
    AskAbout, AskClass, AskOption, AskQuestion, AskRequest, AskResponse, AskStatus, CardObjects,
};
use crate::ask_store::{AskState, Entry, WithdrawRequest};
use crate::clients::session::{PERSON_ONLY, is_person_only};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::Marks;
use crate::private_form::for_the_log;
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
/// How a card was withdrawn that the yes to the other chat answers.
const DELIVERED: &str = "delivered";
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
    /// What the person said no to.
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
    pub question_id: String,
    /// The entry that tells `from`.
    pub notice: String,
    /// The turn that ran then. None: nobody could be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
}

impl Pair {
    /// Whether the turn that `from` runs was told no. The notice can have waited
    /// for the turn before to end: who reads it then is who writes first after it.
    pub(super) async fn refuses(&self, deps: &Deps, from: &Caller) -> Result<bool, HarnessError> {
        let chat = from.chat.session_id.as_str();
        let Some(no) = self.declined.iter().find(|no| no.from == chat) else {
            return Ok(false);
        };
        let Some(told) = &no.turn_id else {
            return Ok(false);
        };
        if *told == from.turn_id {
            return Ok(true);
        }
        let session = deps.session().await;
        let since = session.messages_after(chat, &no.notice, false).await?;
        Ok(since.is_some_and(|since| {
            since.iter().all(|entry| {
                let origin = entry.origin.as_ref();
                match origin.and_then(|origin| origin["turn_id"].as_str()) {
                    Some(turn) => turn == from.turn_id,
                    // Anything else is the person's, who may want it asked again.
                    None => origin.is_some_and(|origin| origin["notification"] == true),
                }
            })
        }))
    }
}

/// What a turn hears that writes again after a no.
pub(super) fn refused() -> (State, Option<String>) {
    let detail = "The person declined a message to this chat. Go on without it and do not send it another way.";
    (State::Refused, Some(detail.into()))
}

/// The row of two chats, whichever writes. Their ids are their clients' to
/// choose, so no separator of its own would tell them apart.
pub(super) fn key(one: &str, other: &str) -> String {
    json!([one.min(other), one.max(other)]).to_string()
}

fn lock(key: &str) -> String {
    format!("harness-tell:{key}")
}

/// The lock [`hold`] takes for two chats.
#[cfg(test)]
pub async fn hold_lock(deps: &Deps, one: &str, other: &str) -> impl Drop {
    deps.locks.guard(&lock(&key(one, other))).await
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
    if pair.refuses(deps, from).await? {
        return Ok(refused());
    }
    // A card that was withdrawn takes what waited for it along. One that is
    // being answered still has it: this message shares that answer.
    if let Some(first) = pair.waiting.iter().find(|w| w.to == to.session_id) {
        let card = crate::ask_store::find(deps, &first.to, &first.question_id).await?;
        if !card.is_some_and(|card| card.is_open() || card.state == AskState::Answering) {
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
    pair.chats = vec![from.chat.session_id.clone(), to.session_id.clone()];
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
        // Nobody says yes to a message they can't read.
        if let Err(error) = withdraw(deps, &to.session_id, &question_id, None).await {
            tracing::warn!(session_id = %to.session_id, question_id, %error, "could not withdraw a message's card");
        }
        pair.waiting.retain(|w| w.question_id != question_id);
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
    // Without the message: the apps read it from the result's details.
    let arguments = json!(request);
    let shown = AskResponse {
        status: AskStatus::AwaitingAnswer,
        question_id: question_id.into(),
        session_id: chat.into(),
        turn_id: turn_id.into(),
        questions: request.questions,
        about: request.about,
        expires_in_min: None,
        on_expiry: request.on_expiry,
        keep_working: request.keep_working,
        takes_files: request.takes_files,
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
        session
            .append(chat, entry, Some(id), None, Some(&origin))
            .await?;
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
        // At the end of a line, when that leaves out little.
        cut.rfind('\n')
            .filter(|at| *at > BODY_MAX / 2)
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
        preview: None,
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
        keep_working: false,
        takes_files: false,
    };
    let card = CardObjects {
        held_message: held.as_object().cloned(),
        ..CardObjects::default()
    };
    (request, card)
}

/// The person answered a card of [`hold`], or closed it, which is a no.
/// `false`: nothing waited for it. An error is retried, and so is an answer
/// that a restart cut: each step here can be carried out twice.
///
/// The pair's lock is never held while a chat's is waited for: an agent that
/// writes to another may hold its own chat's already.
pub async fn answered(deps: &Deps, entry: &Entry) -> Result<bool, HarnessError> {
    let Some(from) = sender_of(entry) else {
        return Ok(false);
    };
    let key = key(from, &entry.session_id);
    // One answer at a time for these two: their cards can be open both ways.
    let _answer = deps.locks.guard(&answer_lock(&key)).await;
    if chosen(entry) == Some(DELIVER) {
        allow(deps, entry, &key).await
    } else {
        decline(deps, entry, from, &key).await
    }
}

fn answer_lock(key: &str) -> String {
    format!("harness-tell-answer:{key}")
}

fn chosen(entry: &Entry) -> Option<&str> {
    entry.answers.as_ref()?.first()?.choice.as_deref()
}

async fn allow(deps: &Deps, entry: &Entry, key: &str) -> Result<bool, HarnessError> {
    // Both ways: what waits in the other chat goes too.
    let waiting = {
        let _guard = deps.locks.guard(&lock(key)).await;
        let mut pair = read(deps, key).await?;
        if pair.chats.is_empty() {
            // One of them was deleted.
            return Ok(false);
        }
        // Carried out before a restart: nothing is left to deliver.
        if pair.allowed && pair.waiting.is_empty() {
            return Ok(true);
        }
        pair.allowed = true;
        pair.declined.clear();
        write(deps, key, &pair).await?;
        pair.waiting
    };
    let mut delivered = false;
    let mut declined = None;
    for w in &waiting {
        let asked = w.question_id.as_str();
        if asked != entry.question_id {
            match settle_other(deps, w).await? {
                Other::Delivers => {}
                // Its own no is carried out after this.
                Other::Declined => {
                    declined = Some(asked);
                    continue;
                }
                Other::Gone => continue,
            }
        }
        match super::deliver_after_a_yes(deps, &w.to, &w.message, asked).await {
            Ok(_) => delivered |= asked == entry.question_id,
            Err(error) => {
                let error = error.to_string();
                tracing::warn!(to = %w.to, message_id = %w.message.id, error = for_the_log(&error), "a message the person let through was not delivered");
                let text = "A message you sent to another chat could not be delivered, though the person allowed it. \
                            Send it again if it still matters.";
                notify(deps, &w.message, text).await?;
            }
        }
    }
    {
        let _guard = deps.locks.guard(&lock(key)).await;
        let mut pair = read(deps, key).await?;
        pair.waiting.retain(|w| declined == Some(&w.question_id));
        write(deps, key, &pair).await?;
    }
    Ok(delivered)
}

/// What the person's yes to one chat does with a message that waits in the
/// other.
enum Other {
    Delivers,
    Declined,
    Gone,
}

/// The question of the other chat has its answer with this yes. It is closed
/// before its message goes: a no to it comes first, or finds it closed.
async fn settle_other(deps: &Deps, w: &Waiting) -> Result<Other, HarnessError> {
    // On an error the answer is carried out again.
    let Some(card) = close(deps, w, Some(DELIVERED)).await? else {
        return Ok(Other::Gone);
    };
    let detail = card.withdraw.as_ref().and_then(|w| w.detail.as_deref());
    Ok(
        if chosen(&card) == Some(DELIVER) || detail == Some(DELIVERED) {
            Other::Delivers
        } else if card.state == AskState::Answering {
            Other::Declined
        } else {
            Other::Gone
        },
    )
}

/// Withdraw the card of `w` if it is open, and answer how it stands then. None:
/// it is gone.
async fn close(
    deps: &Deps,
    w: &Waiting,
    detail: Option<&str>,
) -> Result<Option<Entry>, HarnessError> {
    let find = || crate::ask_store::find(deps, &w.to, &w.question_id);
    let card = find().await?;
    if !card.as_ref().is_some_and(Entry::is_open) {
        return Ok(card);
    }
    let closed = withdraw(deps, &w.to, &w.question_id, detail).await;
    let card = find().await?;
    if card.as_ref().is_some_and(Entry::is_open) {
        closed?;
    }
    Ok(card)
}

async fn decline(deps: &Deps, entry: &Entry, from: &str, key: &str) -> Result<bool, HarnessError> {
    let pair = read(deps, key).await?;
    let asked = entry.question_id.as_str();
    let Some(first) = pair.waiting.iter().find(|w| w.question_id == asked) else {
        // Carried out before a restart, or there was nothing.
        return Ok(pair.declined.iter().any(|no| no.question_id == asked));
    };
    let other = deps.session().await.summary(&entry.session_id).await;
    let mut other: Vec<Chat> = other.ok().flatten().iter().map(Chat::of).collect();
    chat::told(deps, from, from, &mut other).await;
    let text = format!(
        "The person declined your message to \"{}\": it was not delivered. Go on without it and do not send it \
         another way.",
        other.first().map_or("another conversation", Chat::name)
    );
    let told = notify(deps, &first.message, &text).await?;
    // What came behind it meanwhile shares the answer.
    let _guard = deps.locks.guard(&lock(key)).await;
    let mut pair = read(deps, key).await?;
    pair.waiting.retain(|w| w.question_id != asked);
    // The last answer counts: it may come after a yes to the other chat.
    pair.allowed = false;
    pair.declined.retain(|no| no.from != from);
    pair.declined.push(Declined {
        from: from.to_string(),
        question_id: asked.to_string(),
        notice: notice_id(&first.message),
        turn_id: told,
    });
    write(deps, key, &pair).await?;
    Ok(true)
}

fn sender_of(entry: &Entry) -> Option<&str> {
    entry.card.held_message.as_ref()?.get("sender")?["session_id"].as_str()
}

fn notice_id(message: &Message) -> String {
    format!("e_{}_told", message.id)
}

/// Tell the chat that wrote what became of it; the turn that runs there, or
/// that this starts. None: that chat, or the harness that runs it, is gone.
async fn notify(
    deps: &Deps,
    message: &Message,
    text: &str,
) -> Result<Option<String>, HarnessError> {
    let Some(to) = message.sender.session_id() else {
        return Ok(None);
    };
    let entry_id = notice_id(message);
    let origin = json!({ "notification": true });
    let marks = Marks {
        origin: Some(&origin),
        at_once: true,
        ..Marks::default()
    };
    let text = AgentMessage::user_text(format!("[notification] {text}"));
    match super::inject_once(deps, to, text, &entry_id, marks).await {
        Ok(sent) => Ok(Some(sent.turn_id)),
        Err(error) => {
            let said = error.to_string();
            tracing::warn!(
                session_id = to,
                error = for_the_log(&said),
                "a chat was not told what became of its message"
            );
            // Nobody waits there: a turn that ran would have it queued before
            // its harness is looked for.
            if matches!(
                error.rejected_code().as_deref(),
                Some("harness_unavailable" | "unsupported_harness")
            ) {
                return Ok(None);
            }
            match deps.session().await.summary(to).await? {
                Some(chat) if Chat::of(&chat).closed.is_none() => Err(error),
                _ => Ok(None),
            }
        }
    }
}

async fn withdraw(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    detail: Option<&str>,
) -> Result<(), HarnessError> {
    let request = WithdrawRequest {
        session_id: session_id.into(),
        question_id: question_id.into(),
        reason: None,
        detail: detail.map(str::to_string),
    };
    crate::ask_store::withdraw(deps, request).await.map(|_| ())
}

/// Take out of what the harness hands an agent, wherever it stands in it, the
/// text of the messages that wait for the person: the entries that show them,
/// and what their cards carry. An agent that lists its questions, or observes
/// who reads its chat, does not read one by accident.
pub fn keep_from_agents(value: &mut Value) {
    match value {
        Value::Array(items) => {
            items.retain(|item| !is_person_only(item));
            items.iter_mut().for_each(keep_from_agents);
        }
        Value::Object(fields) => {
            if fields.get("deliver_to").is_some_and(|to| to == DELIVER_TO)
                && let Some(Value::Object(held)) = fields.get_mut("held_message")
            {
                held.remove("body");
            }
            for field in fields.values_mut() {
                if is_person_only(field) {
                    *field = Value::Null;
                } else {
                    keep_from_agents(field);
                }
            }
        }
        _ => {}
    }
}

/// A chat was deleted: what it had with others goes, with the cards that ask
/// about its messages, and who waits for an answer from it is told.
///
/// A card that can't be closed yet keeps its row, so that an answer to it still
/// finds its message, and is tried again.
// ponytail: in-process, as the asks' retries; after a restart the person's
// answer closes it.
pub async fn forget(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    if forget_closed(deps, session_id).await? {
        return Ok(());
    }
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move {
        for wait in crate::functions::ext_turn::AGAIN_SECS {
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            match forget_closed(&deps, &session_id).await {
                Ok(true) => return,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(session_id, %error, "a deleted chat's messages are not gone yet");
                }
            }
        }
        tracing::error!(
            session_id,
            "a card still asks about a message of a deleted chat"
        );
    });
    Ok(())
}

/// One try of [`forget`]. `false`: a card is still open.
async fn forget_closed(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows: Vec<Value> = crate::state::list_values(&deps.iii, SCOPE, timeout).await?;
    let mut all = true;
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
        let _answer = deps.locks.guard(&answer_lock(&key)).await;
        let mut closed = true;
        for w in read(deps, &key).await?.waiting {
            if w.to != session_id {
                if let Err(error) = close(deps, &w, None).await {
                    tracing::warn!(session_id = %w.to, question_id = %w.question_id, %error, "could not withdraw a message's card");
                    closed = false;
                }
                continue;
            }
            let text = "The chat you wrote to was deleted before the person answered: your message was not delivered.";
            if let Err(error) = notify(deps, &w.message, text).await {
                let error = error.to_string();
                tracing::warn!(
                    session_id,
                    error = for_the_log(&error),
                    "a deleted chat's messages: their sender was not told"
                );
            }
        }
        if !closed {
            all = false;
            continue;
        }
        // Last, so that the next try tells them again.
        let _guard = deps.locks.guard(&lock(&key)).await;
        state_delete(&deps.iii, SCOPE, &key, timeout).await?;
    }
    Ok(all)
}
