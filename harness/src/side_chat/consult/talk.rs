//! What a voice talk does with a side chat: it reads a digest to start with,
//! writes down what was said, says when the person stopped speaking, and
//! takes back words that turned out to be half a sentence.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::ConsultRecord;
use super::source::Position;
use crate::clients::session::SessionClient;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::III;
use crate::side_chat::voice::VOICE_KEY;
use crate::types::content::ContentBlock;
use crate::types::event::StopReason;
use crate::types::message::{AgentMessage, AssistantMessage, AssistantRoleTag};
use crate::types::turn::TurnRecord;

pub const DIGEST_ID: &str = "harness::side-chat::digest";
pub const DIGEST_DESC: &str = "Internal: how the conversation a side chat consults began and its last \
     messages, word for word with their commands (18 KB at most), for a real-time speech model to \
     start a talk with, as data; with `after` (the `position` of a \
     former answer), one short note of what the conversation got since, `text` null when nothing. \
     A real-time model must have the person's yes before it is given either.";

pub const SAID_ID: &str = "harness::side-chat::said";
pub const SAID_DESC: &str = "Internal: write down words of a voice talk in a side chat, the person's \
     or the voice's, without starting a turn. `written: false` while a turn runs: write them again \
     after it. With `own`, in any conversation: one that another harness runs gets them before its \
     next message, for its agent never reads the transcript.";

pub const SETTLE_ID: &str = "harness::side-chat::settle";
pub const SETTLE_DESC: &str = "Internal: the person stopped speaking after the words of a message \
     sent with `options.voice.settles`: from now on its turn may do what is more than reading, \
     and ask the person for what needs a yes.";

pub const TAKE_BACK_ID: &str = "harness::side-chat::take-back";
pub const TAKE_BACK_DESC: &str = "Internal: the person went on speaking: the message's turn stops \
     and the message leaves the side chat with what was answered to it, to be sent again whole. \
     `taken: false` once it was settled, or when it joined a turn that ran already.";

/// How long a call that does more than read waits for the person to stop
/// speaking. The voice worker settles a second after they do.
const SETTLE_WAIT: Duration = Duration::from_secs(20);
/// How long a turn that is taken back may take to stop.
const STOP_WAIT: Duration = Duration::from_secs(5);
const STOP_POLL: Duration = Duration::from_millis(40);
/// Longest stretch of a talk written at once.
const SAID_BYTES: usize = 16_000;

/// The spoken messages whose person has stopped speaking. In memory only: a
/// message settled before a restart is not settled after it, so its turn asks
/// again rather than act on half a sentence.
#[derive(Clone, Default)]
pub struct Settled {
    entries: Arc<Mutex<BTreeSet<String>>>,
    changed: Arc<Notify>,
}

impl Settled {
    fn set(&self) -> std::sync::MutexGuard<'_, BTreeSet<String>> {
        self.entries.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn insert(&self, entry_id: &str) {
        self.set().insert(entry_id.to_string());
        self.changed.notify_waiters();
    }

    fn has(&self, entry_id: &str) -> bool {
        self.set().contains(entry_id)
    }

    async fn wait(&self, entry_id: &str) {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            // Registered before the look: a settle in between still wakes it.
            changed.as_mut().enable();
            if self.has(entry_id) {
                return;
            }
            changed.await;
        }
    }
}

/// The message a turn answers and must not act on before the person has
/// finished saying it.
fn unsettled(record: &TurnRecord) -> Option<&str> {
    let mark = record.options.metadata.as_ref()?.get(VOICE_KEY)?;
    (mark.get("settles") == Some(&json!(true)))
        .then(|| mark.get("entry_id").and_then(Value::as_str))
        .flatten()
}

/// Wait until the words this turn answers are whole. An error: they never
/// were, or the turn was stopped; the call does not run.
pub(super) async fn settled(deps: &Deps, record: &TurnRecord) -> Result<(), String> {
    let Some(entry_id) = unsettled(record) else {
        return Ok(());
    };
    let stopped = async {
        while !deps.cancels.is_fired(&record.turn_id) {
            tokio::time::sleep(STOP_POLL).await;
        }
    };
    tokio::select! {
        () = deps.settled.wait(entry_id) => Ok(()),
        () = stopped => Err("The person went on speaking: this did not run.".into()),
        () = tokio::time::sleep(SETTLE_WAIT) => Err(
            "The person has not finished speaking: this did not run. Say what you would do, and do \
             it when they say so.".into(),
        ),
    }
}

async fn consulting(deps: &Deps, session_id: &str) -> Result<ConsultRecord, HarnessError> {
    super::record(deps, session_id).await?.ok_or_else(|| {
        HarnessError::rejected(
            "not_a_consulting_side_chat",
            "This is not a side chat of another harness's conversation.",
            json!({ "session_id": session_id }),
        )
    })
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DigestRequest {
    /// The side chat.
    pub session_id: String,
    #[serde(default)]
    pub after: Option<Position>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DigestResponse {
    #[serde(default)]
    pub text: Option<String>,
    /// How far `text` goes; give it back as `after`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    /// The conversation waits for the person's answer on the screen.
    pub waits_for_person: bool,
    /// The conversation's harness, by name.
    pub harness_name: String,
}

pub async fn digest(deps: &Deps, req: DigestRequest) -> Result<DigestResponse, HarnessError> {
    let record = consulting(deps, &req.session_id).await?;
    let source = super::read(deps, &record).await?;
    let conversation = deps
        .session()
        .await
        .summary(&record.conversation_id)
        .await?;
    let title = conversation.map(|c| c.title).unwrap_or_default();
    let whole = || source.digest(&title);
    let told = match &req.after {
        None => whole(),
        // Gone back to an earlier message: it is told anew.
        Some(after) => source.note(after).unwrap_or_else(|()| whole()),
    };
    let (text, position) = match told {
        Some((text, position)) => (Some(text).filter(|text| !text.is_empty()), Some(position)),
        None => (None, req.after),
    };
    Ok(DigestResponse {
        text,
        position,
        waits_for_person: deps.needs_you.waits(&record.conversation_id),
        harness_name: record.name,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SaidBy {
    Person,
    Voice,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SaidRequest {
    /// The side chat.
    pub session_id: String,
    /// The caller's id of these words, letters, digits, `_` and `-`: written
    /// once however often they are sent.
    pub id: String,
    pub by: SaidBy,
    pub text: String,
    /// Who the voice is, as the provider names it (`gpt-live-1.2`, `openai`).
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    /// The voice's words tell the answer of this message (the entry id of the
    /// message the side chat answered).
    #[serde(default)]
    pub answers: Option<String>,
    /// The talk is in a conversation of its own, and not in a side chat of
    /// another.
    #[serde(default)]
    pub own: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SaidResponse {
    pub written: bool,
    /// Its entry in the side chat, once written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
}

/// The harness of a conversation that takes what is said in it.
async fn own_conversation(deps: &Deps, session_id: &str) -> Result<String, HarnessError> {
    crate::functions::delete_session_tree::ensure_live(deps, session_id).await?;
    let stored = deps.session().await.stored(session_id).await?;
    let stored = stored.ok_or_else(|| {
        HarnessError::rejected(
            "session/not_found",
            "This conversation does not exist.",
            json!({ "session_id": session_id }),
        )
    })?;
    crate::functions::send::ensure_writable(&stored.metadata, session_id)?;
    let harness = stored.harness.filter(|harness| !harness.is_empty());
    Ok(harness.unwrap_or_else(|| III.into()))
}

async fn turn_runs(deps: &Deps, session_id: &str, foreign: bool) -> Result<bool, HarnessError> {
    if foreign {
        let turn = crate::functions::ext_turn::get_record(deps, session_id).await?;
        return Ok(turn.is_some_and(|turn| !turn.status.is_terminal()));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    Ok(turn.is_some_and(|turn| !turn.status.is_terminal()))
}

pub async fn said(deps: &Deps, req: SaidRequest) -> Result<SaidResponse, HarnessError> {
    if !req.own {
        consulting(deps, &req.session_id).await?;
    }
    let text = req.text.trim();
    let id_fits = !req.id.is_empty()
        && req.id.len() <= 96
        && req
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b));
    if text.is_empty() || text.len() > SAID_BYTES || !id_fits {
        return Err(HarnessError::InvalidRequest(format!(
            "said takes an `id` of letters, digits, `_` and `-`, and 1 to {SAID_BYTES} bytes of text"
        )));
    }
    // Between a turn's steps nothing is written into its transcript: a line
    // between a call and its result would part them.
    let _guard = deps.locks.guard(&req.session_id).await;
    let foreign = match req.own {
        true => own_conversation(deps, &req.session_id).await? != III,
        false => false,
    };
    if turn_runs(deps, &req.session_id, foreign).await? {
        return Ok(SaidResponse {
            written: false,
            entry_id: None,
        });
    }
    let entry_id = format!("e_said_{}", req.id);
    let mut spoken = json!({ "by": req.by });
    let message = match req.by {
        SaidBy::Person => AgentMessage::user_text(text),
        SaidBy::Voice => {
            if let Some(answers) = &req.answers {
                spoken["answers"] = json!(answers);
            }
            AgentMessage::Assistant(AssistantMessage {
                role: AssistantRoleTag::Assistant,
                content: vec![ContentBlock::text(text)],
                stop_reason: StopReason::End,
                native_stop_reason: None,
                error_message: None,
                error_kind: None,
                error_details: None,
                warnings: None,
                usage: None,
                streaming: false,
                model: req.model.unwrap_or_else(|| "voice".into()),
                provider: req.provider.unwrap_or_else(|| "voice".into()),
                timestamp: AgentMessage::now_ms(),
            })
        }
    };
    let origin = json!({ "spoken": spoken });
    let entry_id = deps
        .session()
        .await
        .append(
            &req.session_id,
            &message,
            Some(&entry_id),
            None,
            Some(&origin),
        )
        .await?;
    // What tells an answer of the agent's is no news to it.
    if foreign && req.answers.is_none() {
        let line = crate::said::Line {
            id: req.id,
            by: req.by,
            text: text.to_string(),
        };
        crate::said::keep(deps, &req.session_id, line).await?;
    }
    Ok(SaidResponse {
        written: true,
        entry_id: Some(entry_id),
    })
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SpokenEntryRequest {
    /// The side chat.
    pub session_id: String,
    /// The message, by the `idempotency_key` it was sent with.
    pub key: String,
}

impl SpokenEntryRequest {
    fn entry_id(&self) -> String {
        crate::ids::idem_user_entry_id(&self.key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SettleResponse {
    pub settled: bool,
}

pub async fn settle(deps: &Deps, req: SpokenEntryRequest) -> Result<SettleResponse, HarnessError> {
    consulting(deps, &req.session_id).await?;
    // Before the next step can take it back: both go through this set, and a
    // message that is in it is never taken back.
    deps.settled.insert(&req.entry_id());
    Ok(SettleResponse { settled: true })
}

/// The words that named the side chat are gone: the next ones name it (best
/// effort, as [`crate::side_chat::after_send`]).
async fn unname_after(deps: &Deps, session: &SessionClient, session_id: &str, words: &str) {
    let named = match session.summary(session_id).await {
        Ok(summary) => summary.map(|summary| summary.title),
        Err(_) => None,
    };
    if named.is_some() && named == crate::side_chat::derive_title(words) {
        let named = crate::side_chat::SideChatSend {
            retitle: Some(crate::side_chat::TITLE.into()),
        };
        crate::side_chat::after_send(deps, session_id, named).await;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TakeBackResponse {
    pub taken: bool,
}

pub async fn take_back(
    deps: &Deps,
    req: SpokenEntryRequest,
) -> Result<TakeBackResponse, HarnessError> {
    use crate::functions::{send, stop};
    let kept = Ok(TakeBackResponse { taken: false });
    let entry_id = req.entry_id();
    consulting(deps, &req.session_id).await?;
    if deps.settled.has(&entry_id) {
        return kept;
    }
    let unqueued = send::unqueue(
        deps,
        send::UnqueueRequest {
            session_id: req.session_id.clone(),
            entry_id: entry_id.clone(),
        },
    )
    .await?;
    if unqueued.removed {
        return Ok(TakeBackResponse { taken: true });
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, timeout).await?;
    let Some(turn) = turn.filter(|turn| unsettled(turn) == Some(&entry_id)) else {
        return kept;
    };
    let session = deps.session().await;
    let path = session.messages(&req.session_id, true).await?;
    let Some(at) = path.iter().position(|entry| entry.entry_id == entry_id) else {
        return kept;
    };
    // Only words that began their turn, with nothing of the person's after
    // them, can go without taking something else along.
    let begins = at > 0
        && !path[at + 1..].iter().any(|entry| {
            matches!(entry.message, Some(AgentMessage::User(_))) && entry.origin.is_none()
        })
        && !path[..at].iter().any(|entry| {
            entry
                .origin
                .as_ref()
                .and_then(|origin| origin.get("turn_id"))
                == Some(&json!(turn.turn_id))
        });
    if !begins {
        return kept;
    }
    if !turn.status.is_terminal() {
        stop::handle(
            deps,
            stop::StopRequest {
                session_id: req.session_id.clone(),
                turn_id: Some(turn.turn_id.clone()),
                quiet_deadlines: false,
            },
        )
        .await?;
        let ended = async {
            loop {
                let now =
                    crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, timeout).await?;
                if now.is_none_or(|now| now.turn_id != turn.turn_id || now.status.is_terminal()) {
                    return Ok::<(), HarnessError>(());
                }
                tokio::time::sleep(STOP_POLL).await;
            }
        };
        match tokio::time::timeout(STOP_WAIT, ended).await {
            Ok(ended) => ended?,
            Err(_) => return kept,
        }
    }
    let _guard = deps.locks.guard(&req.session_id).await;
    if deps.settled.has(&entry_id) {
        return kept;
    }
    session
        .call_raw(
            "session::set-active-leaf",
            json!({ "session_id": req.session_id, "entry_id": path[at - 1].entry_id }),
        )
        .await?;
    if let Some(AgentMessage::User(words)) = &path[at].message {
        let words = ContentBlock::join_text(&words.content);
        unname_after(deps, &session, &req.session_id, &words).await;
    }
    Ok(TakeBackResponse { taken: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_settle_wakes_who_waits_and_stays_for_who_comes_later() {
        let settled = Settled::default();
        let waiting = settled.clone();
        let wait = tokio::spawn(async move { waiting.wait("e_1").await });
        tokio::task::yield_now().await;
        settled.insert("e_0");
        assert!(!wait.is_finished());
        settled.insert("e_1");
        tokio::time::timeout(Duration::from_secs(1), wait)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), settled.wait("e_1"))
            .await
            .unwrap();
    }
}
