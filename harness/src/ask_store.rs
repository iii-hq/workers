//! Durable human questions. Reservations and completion use the harness's
//! private CAS accessor; delivery reuses `harness::send`'s idempotency key.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ask::{
    AskAbout, AskClass, AskExpiry, AskQuestion, AskRequest, AskResponse, CardObjects,
};
use crate::ask_secret::{SecretAnswer, SecretCard};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::stack::boxed;
use crate::types::message::AgentMessage;

pub mod parent;
pub(crate) mod secret;

pub const SCOPE: &str = "harness_ask";
pub const ANSWER_ID: &str = "harness::ask::answer";
pub const WITHDRAW_ID: &str = "harness::ask::withdraw";
pub const DISMISS_ID: &str = "harness::ask::dismiss";
pub const LIST_ID: &str = "harness::ask::list";
pub const SECRET_CARD_ID: &str = "harness::ask::secret-card";
/// The chat's row of a card the person opened. It holds the card's ids only.
pub(crate) const SECRET_CARD_ENTRY: &str = "secret_card";
pub const RELAY_ID: &str = "harness::ask::relay";
pub const RELAY_DESC: &str = "Internal: the worker a card's answer went to reports how the answer \
     reached its agent (applying, applied, failed), so every client follows it on the card. Only that \
     worker may call it, for an answered card; anything else is refused with ask.relay_not_owner.";

/// Longest `choice` or `detail` a relay state or a withdrawal keeps, in
/// bytes.
pub const MAX_RELAY_TEXT_BYTES: usize = 2_048;
/// Longest `attach` command, in bytes: one line, no control characters.
pub const MAX_ATTACH_BYTES: usize = 512;
/// How long a relay may stay `applying` with no further state before the
/// harness calls it `failed` ([`RELAY_STALE_DETAIL`]).
pub const RELAY_STALE_MS: i64 = 120_000;
/// The `detail` of a relay the harness failed because its worker went
/// quiet.
pub const RELAY_STALE_DETAIL: &str = "no update from the provider";

/// How an answer is reaching the asking worker's agent
/// (permission-requests D16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RelayState {
    /// The worker took the answer and is handing it to its agent.
    Applying,
    /// The agent took it.
    Applied,
    /// The agent still waits: answer it in its terminal (`attach`).
    Failed,
}

/// An answered card's relay state, set by the worker its answer went to
/// through `harness::ask::relay`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Relay {
    pub state: RelayState,
    /// When the harness took this state (epoch ms).
    pub at_ms: i64,
    /// The option label the answer chose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    /// The command that opens the agent's terminal, on `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach: Option<String>,
    /// `allowed`, `denied`, `answered_in_terminal`, `delivered` or `declined`
    /// for a held message, or the worker's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Why a worker withdrew its card (permission-requests §6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WithdrawReason {
    /// The person answered in the agent's terminal first.
    AnsweredInTerminal,
    /// The turn was stopped while the card was open.
    TurnStopped,
    /// The agent stopped asking (it exited or restarted).
    HookGone,
    /// Nobody answered before the agent's own deadline, and it went on
    /// without an answer (a held message it dropped).
    Expired,
    /// A reason this harness does not know, kept so the card still closes.
    #[serde(other)]
    Other,
}

/// What a withdrawn entry keeps of its withdrawal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Withdrawal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<WithdrawReason>,
    /// `allowed` or `denied` for `answered_in_terminal` (`delivered` or
    /// `declined` for a held message), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskState {
    Open,
    Answering,
    Answered,
    Dismissed,
    Withdrawn,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Answered,
    Dismissed,
    Withdrawn,
    ExpiredDefault,
    NotDelivered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Channel {
    Chat,
    ControlPlane,
    Kanban,
    Expiry,
    // The answer came from a phone or desktop notification's action
    // (permission-requests D2, D171). A plain comment keeps the schema a flat enum.
    Notification,
    // The agent that started the asking sub-agent answered: set by the harness
    // only (`harness::ask::reply-to-child`), never by a caller.
    Agent,
    // The person's next message answered the iii model's card: set by the
    // harness only (`settle_by_message`, the boot heal), never by a caller.
    Message,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnswerBy {
    pub channel: Channel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub header: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<bool>,
    /// Files for this question, as a user message carries them. An answer of
    /// only files is an answer; a question with `free_text: false` takes none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AnswerAttachment>,
}

/// A file in an answer: the `image` and `file` blocks of a user message, and
/// no other block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AnswerAttachment {
    /// An inline picture. A closed entry keeps it without its `data`.
    Image {
        mime: String,
        data: String,
        /// The stored original (`session::get-attachment`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        attachment_id: Option<String>,
    },
    /// A file stored in the asking session (`session::put-attachment`).
    File {
        attachment_id: String,
        name: String,
        mime: String,
        size: u64,
    },
}

impl AnswerAttachment {
    fn validate(&self) -> Result<(), HarnessError> {
        match self {
            Self::Image { data, .. } if data.trim().is_empty() => {
                Err(invalid("an image in an answer needs its data"))
            }
            Self::File { attachment_id, .. } if attachment_id.trim().is_empty() => {
                Err(invalid("a file in an answer needs its attachment_id"))
            }
            _ => Ok(()),
        }
    }

    /// What the answer's line calls it, on that one line.
    fn label(&self) -> String {
        match self {
            Self::Image { .. } => "image".into(),
            Self::File { name, .. } => {
                let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                if name.is_empty() { "file".into() } else { name }
            }
        }
    }
}

/// Most `data` the pictures of one answer may hold together, in bytes. While
/// an answer is being delivered its entry holds them, and the engine takes no
/// frame over 16 MiB: a swap of that entry carries them twice, and a listing
/// carries every entry there is ([`MAX_WAITING_IMAGE_BYTES`]).
pub const MAX_ANSWER_IMAGE_BYTES: usize = 6 * 1024 * 1024;
/// Most `data` the pictures of all answers on their way may hold together, so
/// that a listing of the entries stays under the engine's limit with room for
/// the rest of them.
const MAX_WAITING_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Held while pictures are counted and stored. Not one of `deps.locks`: those go
/// by session id, any text can be one, and an answer may hold its session's.
static IMAGES_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The `data` of the pictures in `answers`, in bytes.
fn image_bytes(answers: &[Answer]) -> usize {
    answers
        .iter()
        .flat_map(|answer| &answer.attachments)
        .map(|attachment| match attachment {
            AnswerAttachment::Image { data, .. } => data.len(),
            AnswerAttachment::File { .. } => 0,
        })
        .sum()
}

/// Refuse pictures that are too large together ([`MAX_ANSWER_IMAGE_BYTES`]).
fn check_image_bytes(answers: &[Answer]) -> Result<(), HarnessError> {
    let bytes = image_bytes(answers);
    if bytes > MAX_ANSWER_IMAGE_BYTES {
        return Err(invalid(format!(
            "the pictures of one answer may hold {MAX_ANSWER_IMAGE_BYTES} bytes of data together (got {bytes}): send some of them as files"
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    pub session_id: String,
    pub question_id: String,
    pub turn_id: String,
    /// The session of the agent that started the asking sub-agent; absent for
    /// a conversation of the person's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// While the question is open: `agent` when the agent in
    /// `parent_session_id` is asked first; absent when the person is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_on: Option<parent::WaitsOn>,
    /// Asking agent profile id, when the session has a frozen profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_by: Option<String>,
    pub questions: Vec<AskQuestion>,
    pub about: AskAbout,
    pub asked_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_min: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    pub on_expiry: AskExpiry,
    /// The agent went on while the question was open; absent when its turn
    /// ended on it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_working: bool,
    /// An answer may carry files; absent when it may not (a worker whose
    /// agent takes none, and an entry from before files).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub takes_files: bool,
    pub state: AskState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<Vec<Answer>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<AnswerBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// When its answer was given (epoch ms): before it is delivered, which a
    /// failure can delay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<i64>,
    /// The namespace of the harness worker that opened the card: its
    /// `<namespace>::harness::answer` takes the answer, never a send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliver_to: Option<String>,
    /// A worker card's v2 object, as `harness::ask::open` took it.
    #[serde(flatten)]
    pub card: CardObjects,
    /// The card of `harness::ask::secret`: what is asked for, never a value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<SecretCard>,
    /// How the answer is reaching the worker's agent (`harness::ask::relay`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<Relay>,
    /// Why the card was withdrawn, when its worker said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdraw: Option<Withdrawal>,
}

impl Entry {
    fn key(&self) -> String {
        format!("{}/{}", self.session_id, self.question_id)
    }

    /// Open, or expired with the blocking notice delivered: the card still
    /// takes an answer.
    pub(crate) fn is_open(&self) -> bool {
        matches!(self.state, AskState::Open | AskState::Expired)
    }

    /// A closed entry without its options' previews and its pictures' bytes.
    /// Entries stay as long as their session and are listed all at once, and
    /// nobody needs either any more; the conversation keeps both.
    fn pared(mut self) -> Self {
        drop_previews(&mut self.questions);
        self.without_image_data().without_references()
    }

    /// The references of a saved secret are for the agent that asked, which is
    /// told them: the entry says only that it is saved.
    fn without_references(mut self) -> Self {
        if let Some(card) = &mut self.secret
            && !card.refs.is_empty()
        {
            card.refs.clear();
            self.answer_text = Some(crate::ask_secret::SAVED_TEXT.into());
        }
        self
    }

    /// The entry as the store keeps it: with [`SecretCard::call`], which no
    /// other copy has, and without `takes_files` where every entry says it, so
    /// that a harness from before files can still close it.
    fn to_row(&self) -> Result<Value, HarnessError> {
        let mut row = serde_json::to_value(self).map_err(|e| HarnessError::State(e.to_string()))?;
        if let Some(call) = self.secret.as_ref().and_then(|card| card.call.as_ref()) {
            row["secret"]["call"] = json!(call);
        }
        if self.always_takes_files()
            && let Some(row) = row.as_object_mut()
        {
            row.remove("takes_files");
        }
        Ok(row)
    }

    /// The entry of a stored `row`.
    fn from_row(mut row: Value) -> serde_json::Result<Self> {
        let call = row.pointer_mut("/secret/call").map(Value::take);
        let mut entry: Self = serde_json::from_value(row)?;
        if let Some(card) = &mut entry.secret {
            card.call = call.map(serde_json::from_value).transpose()?;
        }
        entry.takes_files |= entry.always_takes_files();
        Ok(entry)
    }

    /// Any question of the iii model, but not its card for a secret.
    fn always_takes_files(&self) -> bool {
        self.deliver_to.is_none() && self.secret.is_none()
    }

    /// The pictures of an answer keep their type and `attachment_id`.
    fn without_image_data(mut self) -> Self {
        let answers = self.answers.iter_mut().flatten();
        for attachment in answers.flat_map(|a| &mut a.attachments) {
            if let AnswerAttachment::Image { data, .. } = attachment {
                data.clear();
            }
        }
        self
    }

    fn already_answered(&self) -> HarnessError {
        if self.state == AskState::Answering && self.outcome.is_none() {
            return invalid("ask_busy: expiry notice in delivery, retry");
        }
        let channel = self.by.as_ref().map(|by| match by.channel {
            Channel::Chat => "chat",
            Channel::ControlPlane => "control-plane",
            Channel::Kanban => "kanban",
            Channel::Expiry => "expiry",
            Channel::Notification => "notification",
            Channel::Agent => "agent",
            Channel::Message => "message",
        });
        HarnessError::InvalidRequest(match channel {
            Some(channel) => format!("already answered by {channel}"),
            None if self.state == AskState::Withdrawn => "question withdrawn by the asker".into(),
            None => "already answered".into(),
        })
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
// Like other function inputs, tolerate metadata the engine injects into a
// worker-to-worker call (notably _caller_worker_id, on kanban's forward).
pub struct AnswerRequest {
    pub session_id: String,
    pub question_id: String,
    pub answers: Option<Vec<Answer>>,
    #[serde(default)]
    pub dismissed: bool,
    /// The answer to a card of `harness::ask::secret`, with no `answers`:
    /// where the client saved what the person typed.
    #[serde(default)]
    pub secret: Option<SecretAnswer>,
    pub by: AnswerBy,
    /// The turn that asked (the card's `turn_id`). Needed only for a question
    /// asked before entries were stored: it finds the question in the
    /// conversation.
    #[serde(default)]
    pub turn_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct WithdrawRequest {
    /// Stamped by the harness for an agent call; operators supply it explicitly.
    #[serde(default)]
    pub session_id: String,
    pub question_id: String,
    /// Why a harness worker withdraws its card: `answered_in_terminal`,
    /// `turn_stopped`, `hook_gone` or `expired`. Kept on the entry as
    /// `withdraw`.
    #[serde(default)]
    pub reason: Option<WithdrawReason>,
    /// `allowed` or `denied` with `answered_in_terminal` (`delivered` or
    /// `declined` for a held message), when known.
    #[serde(default)]
    pub detail: Option<String>,
}

/// `harness::ask::relay`: the worker a card's answer went to says how it
/// is reaching its agent.
// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RelayRequest {
    pub session_id: String,
    pub question_id: String,
    pub state: RelayState,
    /// The option label the answer chose; else the last relay state's, else
    /// the answer's first choice.
    #[serde(default)]
    pub choice: Option<String>,
    /// The command that opens the agent's terminal, with `failed`.
    #[serde(default)]
    pub attach: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
}

/// Who calls `harness::ask::relay` or `harness::function::resolve`, as the
/// engine stamps it from the calling connection (iii 0.26+: `caller.worker_id`
/// is the connection's id and `caller.worker_name` its name, whatever the SDK
/// asserted), and whether the call is an observer's activation rather than the
/// worker's own call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelayCaller {
    pub worker_id: Option<String>,
    pub worker_name: Option<String>,
    pub activation: bool,
}

impl RelayCaller {
    /// The current invocation's caller.
    pub fn current() -> Self {
        let ctx = iii_sdk::current_invocation();
        ctx.as_ref().map(Self::of).unwrap_or_default()
    }

    /// The caller of `ctx`.
    pub fn of(ctx: &iii_sdk::InvocationCtx) -> Self {
        let caller = ctx.caller.as_ref();
        Self {
            activation: ctx.activation.is_some(),
            worker_id: caller.and_then(|caller| caller.worker_id.clone()),
            worker_name: caller.and_then(|caller| caller.worker_name.clone()),
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DismissRequest {
    pub session_id: String,
    pub question_id: String,
    pub by: AnswerBy,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListRequest {
    pub session_id: Option<String>,
    pub state: Option<AskState>,
    pub limit: Option<usize>,
    /// The last key returned by the previous page (exclusive).
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListResponse {
    pub entries: Vec<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

fn drop_previews(questions: &mut [AskQuestion]) {
    for option in questions.iter_mut().flat_map(|q| &mut q.options) {
        option.preview = None;
    }
}

fn invalid(message: impl Into<String>) -> HarnessError {
    HarnessError::InvalidRequest(message.into())
}

async fn get(deps: &Deps, session: &str, question: &str) -> Result<Entry, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let value =
        crate::state::state_get(&deps.iii, SCOPE, &format!("{session}/{question}"), timeout)
            .await?;
    if value.is_null() {
        return Err(invalid("ask entry not found"));
    }
    Entry::from_row(value).map_err(|e| HarnessError::State(format!("ask entry: {e}")))
}

/// The entry, or `None` when there is none (purged, or never asked).
pub(crate) async fn find(
    deps: &Deps,
    session: &str,
    question: &str,
) -> Result<Option<Entry>, HarnessError> {
    match get(deps, session, question).await {
        Ok(entry) => Ok(Some(entry)),
        Err(HarnessError::InvalidRequest(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

// ponytail: scan the private scope; index by session if retained history makes status reads expensive.
pub(crate) async fn all(deps: &Deps) -> Result<Vec<Entry>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows: Vec<Value> = crate::state::list_values(&deps.iii, SCOPE, timeout).await?;
    Ok(rows
        .into_iter()
        // Before durable asks, this scope held arrays of the last 32 chat
        // settlements, keyed by session. Those rows still serve old cards.
        // The person-stamp marker ([`PERSON_STAMPS_KEY`]) is no entry either.
        .filter(|row| !row.is_array() && row.get(PERSON_STAMPS_FIELD).is_none())
        .filter_map(|row| match Entry::from_row(row) {
            Ok(entry) => Some(entry),
            Err(error) => {
                tracing::warn!(%error, "skipping unreadable ask entry");
                None
            }
        })
        .collect())
}

/// Store `after` where the store still holds `before`. A later harness may have
/// written fields this one doesn't know: `before` lost them when it was read, so
/// a row that reads as `before` is the one meant. They go with this write.
async fn cas(deps: &Deps, before: Option<&Entry>, after: &Entry) -> Result<bool, HarnessError> {
    let expected = before.map(Entry::to_row).transpose()?;
    let value = after.to_row()?;
    let timeout = deps.cfg().await.session_timeout_ms;
    let swap = async |expected: Option<Value>| {
        crate::state::cas_value(
            &deps.iii,
            SCOPE,
            &after.key(),
            expected,
            value.clone(),
            timeout,
        )
        .await
    };
    let Some(stored) = swap(expected.clone()).await? else {
        return Ok(true);
    };
    let same = expected.as_ref() != Some(&stored)
        && before.is_some_and(|before| {
            Entry::from_row(stored.clone()).is_ok_and(|read| read == *before)
        });
    Ok(same && swap(Some(stored)).await?.is_none())
}

pub async fn accept(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    question_id: &str,
    req: &AskRequest,
) -> Result<(), HarnessError> {
    accept_with(deps, session_id, turn_id, question_id, req, None).await
}

/// [`accept`] for a card whose answer goes to `deliver_to`'s
/// `harness::answer` instead of a send.
pub async fn accept_with(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    question_id: &str,
    req: &AskRequest,
    deliver_to: Option<String>,
) -> Result<(), HarnessError> {
    accept_card(
        deps,
        session_id,
        turn_id,
        question_id,
        req,
        &CardObjects::default(),
        deliver_to,
    )
    .await
    .map(|_| ())
}

/// [`accept_with`] for a worker card that carries a v2 object. Answers the
/// stored entry: the one written now, or the one the question id already
/// had (kept as it is: a second open never replaces it).
pub async fn accept_card(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    question_id: &str,
    req: &AskRequest,
    card: &CardObjects,
    deliver_to: Option<String>,
) -> Result<Entry, HarnessError> {
    let asker = Asking {
        session_id,
        turn_id,
        question_id,
        parent_session_id: None,
        waits_on: None,
    };
    let entry = new_entry(deps, asker, req, card, deliver_to).await?;
    store_new(deps, entry).await
}

/// [`accept`] for the turn `record` of iii's own loop: the entry names the
/// agent that started a sub-agent, as the harness recorded it.
/// `classed`: the agent itself named a plain class ([`crate::ask::names_class`]).
pub(crate) async fn accept_from_turn(
    deps: &Deps,
    record: &crate::types::turn::TurnRecord,
    question_id: &str,
    req: &AskRequest,
    classed: bool,
) -> Result<Entry, HarnessError> {
    let asker = Asking {
        session_id: &record.session_id,
        turn_id: &record.turn_id,
        question_id,
        parent_session_id: crate::child_report::report_parent(record),
        waits_on: parent::first_asked(deps, record, req, classed).await,
    };
    let entry = new_entry(deps, asker, req, &CardObjects::default(), None).await?;
    let entry = store_new(deps, entry).await?;
    if parent::asks_parent(&entry) {
        parent::tell_parent_later(deps, &entry);
    }
    Ok(entry)
}

/// When a question asked of the person at `asked_at` expires, if it does.
fn expiry_from(asked_at: i64, minutes: Option<u64>) -> Result<Option<i64>, HarnessError> {
    minutes
        .map(|minutes| {
            minutes
                .checked_mul(60_000)
                .and_then(|ms| i64::try_from(ms).ok())
                .and_then(|ms| asked_at.checked_add(ms))
                .ok_or_else(|| invalid("expires_in_min is too large"))
        })
        .transpose()
}

struct Asking<'a> {
    session_id: &'a str,
    turn_id: &'a str,
    question_id: &'a str,
    parent_session_id: Option<&'a str>,
    waits_on: Option<parent::WaitsOn>,
}

/// The entry a card opens with, not stored yet.
async fn new_entry(
    deps: &Deps,
    asker: Asking<'_>,
    req: &AskRequest,
    card: &CardObjects,
    deliver_to: Option<String>,
) -> Result<Entry, HarnessError> {
    let Asking {
        session_id,
        turn_id,
        question_id,
        parent_session_id,
        waits_on,
    } = asker;
    let metadata = deps.session().await.metadata_of(session_id).await?;
    let asked_by = metadata
        .as_ref()
        .and_then(|meta| meta.get("agent_profile"))
        .and_then(|profile| profile.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut about = req.about.clone();
    if about.ticket.is_none() {
        about.ticket = metadata.as_ref().and_then(|meta| {
            meta.get("kanban_ticket")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    }
    let asked_at = AgentMessage::now_ms();
    // Its time runs from when the person is asked ([`parent::pass_on`]).
    let expires_at = match waits_on {
        Some(_) => None,
        None => expiry_from(asked_at, req.expires_in_min)?,
    };
    Ok(Entry {
        session_id: session_id.into(),
        question_id: question_id.into(),
        turn_id: turn_id.into(),
        parent_session_id: parent_session_id.map(str::to_owned),
        waits_on,
        asked_by,
        questions: req.questions.clone(),
        about,
        asked_at,
        expires_in_min: req.expires_in_min,
        expires_at,
        on_expiry: req.on_expiry.clone(),
        keep_working: req.keep_working,
        takes_files: takes_files(req, deliver_to.as_deref()),
        state: AskState::Open,
        answers: None,
        answer_text: None,
        by: None,
        outcome: None,
        answered_at: None,
        settled_at: None,
        deliver_to,
        card: card.clone(),
        secret: None,
        relay: None,
        withdraw: None,
    })
}

/// Store `entry` and show it, or answer the one its question id already has.
async fn store_new(deps: &Deps, entry: Entry) -> Result<Entry, HarnessError> {
    if cas(deps, None, &entry).await? {
        arm(deps, &entry);
        // An agent's question to its parent is not the person's yet: they hear
        // of it when it is passed on.
        if entry.waits_on.is_none() {
            announce(deps, crate::events::ON_ASK_FN, &entry).await;
        }
        crate::needs_you::note_ask(deps, &entry.session_id, &entry.question_id).await;
        return Ok(entry);
    }
    let kept = get(deps, &entry.session_id, &entry.question_id).await?;
    arm(deps, &kept);
    Ok(kept)
}

/// The iii model gets files with any answer; a harness worker says so.
fn takes_files(req: &AskRequest, deliver_to: Option<&str>) -> bool {
    deliver_to.is_none() || req.takes_files
}

/// Whether `entry` is the card a request for it would store: the same turn,
/// questions, expiry, files, v2 object and worker, and the same `about` but for the
/// ticket the session's metadata may have filled in. A closed entry has no
/// previews left to compare.
pub(crate) fn same_card(
    entry: &Entry,
    turn_id: &str,
    req: &AskRequest,
    card: &CardObjects,
    deliver_to: Option<&str>,
) -> bool {
    let about_matches = match &req.about.ticket {
        Some(_) => entry.about == req.about,
        None => {
            AskAbout {
                ticket: None,
                ..entry.about.clone()
            } == req.about
        }
    };
    let mut questions = req.questions.clone();
    if !entry.is_open() && entry.state != AskState::Answering {
        drop_previews(&mut questions);
    }
    entry.turn_id == turn_id
        && entry.questions == questions
        && about_matches
        && entry.expires_in_min == req.expires_in_min
        && entry.on_expiry == req.on_expiry
        && entry.keep_working == req.keep_working
        && entry.takes_files == takes_files(req, deliver_to)
        && entry.card == *card
        && entry.deliver_to.as_deref() == deliver_to
}

/// Exactly the chat card's `formatAnswer`: question/option order, trimmed
/// free text last on a multi-select, and `(skipped)` on skipped questions.
/// Files are named after the answer: `Header: Label (attached: report.pdf)`.
fn answer_text(entry: &Entry, answers: &[Answer]) -> Result<String, HarnessError> {
    if answers.len() != entry.questions.len() {
        return Err(invalid(
            "answers must have one entry per question in question order",
        ));
    }
    check_image_bytes(answers)?;
    entry
        .questions
        .iter()
        .zip(answers)
        .map(|(q, a)| {
            if a.header != q.header {
                return Err(invalid(format!("answer header must be {:?}", q.header)));
            }
            let other = a.other.as_deref().unwrap_or("").trim();
            let picks = a.choices.as_deref().unwrap_or_default();
            if !q.free_text && !other.is_empty() {
                return Err(invalid(format!(
                    "{:?} takes one of its options, not other text",
                    q.header
                )));
            }
            if !a.attachments.is_empty() {
                if !q.free_text {
                    return Err(invalid(format!(
                        "{:?} takes one of its options, not files",
                        q.header
                    )));
                }
                if entry.deliver_to.is_some() && !entry.takes_files {
                    return Err(invalid(
                        "the agent that asked takes no files in an answer: answer without them, or send them as a message",
                    ));
                }
                a.attachments.iter().try_for_each(AnswerAttachment::validate)?;
            }
            if a.skipped == Some(true) {
                if a.choice.is_some()
                    || a.choices.is_some()
                    || a.other.is_some()
                    || !a.attachments.is_empty()
                {
                    return Err(invalid("skipped cannot be combined with an answer"));
                }
                return Ok(format!("{}: (skipped)", q.header));
            }
            if a.choice.is_some() && (q.multi_select || a.choices.is_some() || !other.is_empty()) {
                return Err(invalid(
                    "choice is only for a single-select answer without other",
                ));
            }
            if !q.multi_select && a.choices.is_some() {
                return Err(invalid("choices is only for a multi-select question"));
            }
            let labels: Vec<&str> = a
                .choice
                .iter()
                .map(String::as_str)
                .chain(picks.iter().map(String::as_str))
                .collect();
            if labels
                .iter()
                .any(|label| !q.options.iter().any(|o| o.label == *label))
                || labels
                    .iter()
                    .enumerate()
                    .any(|(i, label)| labels[..i].contains(label))
            {
                return Err(invalid(
                    "answer choices must be distinct existing option labels",
                ));
            }
            let mut parts: Vec<&str> = q
                .options
                .iter()
                .filter(|o| labels.contains(&o.label.as_str()))
                .map(|o| o.label.as_str())
                .collect();
            if !other.is_empty() {
                parts.push(other);
            }
            let mut line = parts.join(", ");
            if !a.attachments.is_empty() {
                let names: Vec<_> = a.attachments.iter().map(AnswerAttachment::label).collect();
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(&format!("(attached: {})", names.join(", ")));
            }
            if line.is_empty() {
                return Err(invalid("each question needs an answer or skipped: true"));
            }
            Ok(format!("{}: {line}", q.header))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|lines| lines.join("\n"))
}

/// Longest question lead a dismissal names, in characters.
const DISMISS_LEAD_MAX: usize = 120;

/// One line per question a dismissal names: its header and lead.
fn question_lines(questions: &[AskQuestion]) -> String {
    questions
        .iter()
        .map(|q| {
            format!(
                "- {}: \"{}\"\n",
                q.header.trim(),
                question_lead(&q.question)
            )
        })
        .collect()
}

/// What the agent reads when a card is dismissed ("Let the agent decide").
/// It names the card's questions, so an agent with several cards open knows
/// which one the person let it decide.
pub(crate) fn dismiss_text(questions: &[AskQuestion]) -> String {
    let lines = question_lines(questions);
    format!(
        "I dismissed your question card without answering it:\n{lines}Go on with your best judgement on these; ask again later only if you really must."
    )
}

/// What a sub-agent reads when its question is dismissed. It has a job to end
/// and an agent waiting for its result, so it is told, whatever the class.
fn child_dismiss_text(questions: &[AskQuestion]) -> String {
    let lines = question_lines(questions);
    format!(
        "Your question was dismissed without an answer:\n{lines}Do not ask it again and do not take an answer for granted. Finish what does not depend on it, and say in your result what was left open."
    )
}

/// The question itself, without the context an agent puts after it: up to
/// the first `?` that more text follows, whitespace collapsed, at most
/// [`DISMISS_LEAD_MAX`] characters.
pub(crate) fn question_lead(question: &str) -> String {
    let flat = question.split_whitespace().collect::<Vec<_>>().join(" ");
    let lead = match flat.find("? ") {
        Some(at) => &flat[..=at],
        None => flat.as_str(),
    };
    if lead.chars().count() <= DISMISS_LEAD_MAX {
        return lead.to_owned();
    }
    let cut: String = lead.chars().take(DISMISS_LEAD_MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// `message` names the person's next message, which only the harness sees
/// arrive: a caller cannot claim it.
fn check_caller_channel(by: &AnswerBy) -> Result<(), HarnessError> {
    if by.channel == Channel::Agent {
        return Err(invalid(
            "by.channel agent is set by the harness only, when a sub-agent's parent answers it",
        ));
    }
    if by.channel == Channel::Message {
        return Err(invalid(
            "by.channel message is set by the harness only, when the person's next message answers a card",
        ));
    }
    Ok(())
}

/// Refuse the pictures of `next` while those of other answers on their way leave
/// no room for them ([`MAX_WAITING_IMAGE_BYTES`]). The lock is held until `next`
/// is stored, so that two answers at once are not both let in. `None` when it has
/// no pictures.
async fn room_for_images(
    deps: &Deps,
    next: &Entry,
) -> Result<Option<tokio::sync::MutexGuard<'static, ()>>, HarnessError> {
    let of = |entry: &Entry| image_bytes(entry.answers.as_deref().unwrap_or_default());
    let bytes = of(next);
    if bytes == 0 {
        return Ok(None);
    }
    let guard = IMAGES_LOCK.lock().await;
    let entries = all(deps).await?;
    let waiting: usize = entries
        .iter()
        .filter(|entry| entry.key() != next.key())
        .map(of)
        .sum();
    if waiting + bytes > MAX_WAITING_IMAGE_BYTES {
        return Err(invalid(
            "there is no room for these pictures while those of other answers are on their way: send them as files, or try again later",
        ));
    }
    Ok(Some(guard))
}

fn reserve(entry: &Entry, req: AnswerRequest) -> Result<Entry, HarnessError> {
    if !entry.is_open() {
        return Err(entry.already_answered());
    }
    if req.secret.is_some() {
        return Err(invalid("this question does not ask for a secret"));
    }
    if req.by.channel == Channel::Agent && !parent::asks_parent(entry) {
        return Err(invalid("the user is being asked this question now"));
    }
    if req.dismissed == req.answers.is_some() {
        return Err(invalid("provide answers or dismissed: true, exclusively"));
    }
    if req.dismissed && !entry.about.class.is_plain() {
        return Err(invalid(
            "dismissed is only allowed for scope, routine or run_health questions",
        ));
    }
    let text = if req.dismissed {
        dismiss_text(&entry.questions)
    } else {
        answer_text(entry, req.answers.as_deref().unwrap_or_default())?
    };
    let text = if req.by.channel == Channel::Agent {
        format!("{text}\n(answered by the agent that started you, not by the user)")
    } else {
        text
    };
    Ok(Entry {
        state: AskState::Answering,
        answers: req.answers,
        answer_text: Some(text),
        by: Some(req.by),
        outcome: Some(if req.dismissed {
            Outcome::Dismissed
        } else {
            Outcome::Answered
        }),
        ..entry.clone()
    })
}

pub async fn answer(deps: &Deps, req: AnswerRequest) -> Result<Entry, HarnessError> {
    check_caller_channel(&req.by)?;
    answer_as_given(deps, req).await
}

/// [`answer`] for a `by` this harness set itself.
async fn answer_as_given(deps: &Deps, req: AnswerRequest) -> Result<Entry, HarnessError> {
    // Before anything is awaited: a Stop pressed from here on came later.
    let answered_at = Some(deps.cancels.tick(None));
    loop {
        let stored = find(deps, &req.session_id, &req.question_id).await?;
        // A settlement is written under this lock. Held from the look for one
        // to the reservation, so a dismissal is seen here or finds the entry.
        let guard = match &stored {
            Some(_) => None,
            None => Some(crate::ask_settlement::lock(deps, &req.session_id).await),
        };
        let before = match &stored {
            Some(entry) => entry.clone(),
            None => match recorded(deps, &req).await? {
                Recorded::Open(entry) => *entry,
                Recorded::Sent(entry, outcome) => {
                    drop(guard);
                    keep_settlement(deps, *entry, outcome).await;
                    return Err(invalid("already answered"));
                }
            },
        };
        let reserved = match &before.secret {
            Some(card) => secret::reserve(deps, &before, card, req.clone()).await?,
            None => reserve(&before, req.clone())?,
        };
        let next = Entry {
            answered_at,
            ..reserved
        };
        let images = room_for_images(deps, &next).await?;
        let reserved = cas(deps, stored.as_ref(), &next).await?;
        drop(images);
        drop(guard);
        if reserved {
            secret::let_go(deps, &next);
            deps.ask_timers
                .cancel(&format!("ask-expiry:{}", next.key()));
            // A question without an entry was never on the Needs-you index.
            if stored.is_some() {
                crate::needs_you::note_ask(deps, &next.session_id, &next.question_id).await;
            }
            return deliver(deps, next).await;
        }
    }
}

/// Refuses to dismiss a question whose answer is given, or on its way.
pub(crate) async fn check_not_answered(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
) -> Result<(), HarnessError> {
    match find(deps, session_id, question_id).await? {
        Some(entry) if !entry.is_open() && entry.outcome == Some(Outcome::Answered) => {
            Err(entry.already_answered())
        }
        _ => Ok(()),
    }
}

/// A question asked before entries were stored, as the conversation shows it.
enum Recorded {
    Open(Box<Entry>),
    /// A later message is what its card sent, and no settlement says so.
    Sent(Box<Entry>, crate::ask_settlement::AskOutcome),
}

/// Record what the conversation showed of a question's card, and say so, so
/// that every client closes it instead of offering it again. A write that fails
/// is only logged: the next answer finds the same.
async fn keep_settlement(deps: &Deps, entry: Entry, outcome: crate::ask_settlement::AskOutcome) {
    use crate::ask_settlement::AskOutcome;
    let settlement = crate::ask_settlement::AskSettlement {
        question_id: entry.question_id.clone(),
        outcome,
        settled_at: AgentMessage::now_ms(),
    };
    let settled_at = Some(settlement.settled_at);
    if let Err(error) = crate::ask_settlement::settle(deps, &entry.session_id, settlement).await {
        tracing::warn!(session_id = %entry.session_id, question_id = %entry.question_id, %error, "an earlier answer was found in the conversation; its settlement is not kept");
        return;
    }
    let (state, outcome) = match outcome {
        AskOutcome::Answered => (AskState::Answered, Outcome::Answered),
        AskOutcome::Dismissed => (AskState::Dismissed, Outcome::Dismissed),
    };
    let closed = Entry {
        state,
        outcome: Some(outcome),
        settled_at,
        ..entry
    };
    announce(deps, crate::events::ON_ASK_SETTLED_FN, &closed).await;
}

/// The entry of a question asked before entries were stored, from the result
/// its turn recorded in the conversation. Nothing is written here: the
/// reservation of its answer is the first write, so of two answers one wins,
/// as for any other question. The caller holds the settlements' lock. Refused when
/// a settlement names it, and while nothing can take the answer, which would
/// otherwise be reserved with no way back: the harness the conversation moved
/// to is gone, or iii has no turn of it whose model an answer goes on with.
async fn recorded(deps: &Deps, req: &AnswerRequest) -> Result<Recorded, HarnessError> {
    use crate::ask_settlement::AskOutcome;
    let missing = || invalid("ask entry not found");
    let turn_id = req.turn_id.as_deref().ok_or_else(|| {
        invalid(
            "ask entry not found; for a question asked before entries were stored, send the \
             `turn_id` of its card too",
        )
    })?;
    let settled = crate::ask_settlement::list(deps, &req.session_id).await?;
    if settled.iter().any(|s| s.question_id == req.question_id) {
        return Err(invalid("already answered"));
    }
    let row = crate::ids::function_result_entry_id(turn_id, &req.question_id);
    let row = deps
        .session()
        .await
        .sent_message(&req.session_id, &row)
        .await?;
    // A copied chat shows the card of the chat it came from.
    let entry = row
        .as_ref()
        .and_then(|(message, _)| entry_in(message))
        .filter(|asked| asked.session_id == req.session_id && asked.question_id == req.question_id)
        .ok_or_else(missing)?;
    let later = rows_after(deps, &entry.session_id, &entry).await?;
    if let Some(sent) = later.iter().find(|row| delivered_for(&entry, row)) {
        let outcome = match &sent.message {
            Some(AgentMessage::User(user)) => {
                let text = crate::types::content::ContentBlock::join_text(&user.content);
                outcome_of(&entry, text.trim())
            }
            _ => AskOutcome::Answered,
        };
        return Ok(Recorded::Sent(Box::new(entry), outcome));
    }
    if let Some(outcome) = sent_through_the_chat(deps, &entry, &settled).await? {
        return Ok(Recorded::Sent(Box::new(entry), outcome));
    }
    let (route, _) =
        crate::functions::harnesses::resolve_route(deps, None, Some(&req.session_id)).await?;
    // Read as the delivery reads it: a turn whose prompt is lost fails here.
    let timeout = deps.cfg().await.session_timeout_ms;
    if matches!(route, crate::functions::harnesses::Route::Iii)
        && crate::state::get_turn(&deps.iii, &req.session_id, timeout)
            .await?
            .is_none()
    {
        return Err(invalid(
            "this chat's last turn is no longer stored, so its card cannot start a new one; \
             write to the agent in the chat instead",
        ));
    }
    Ok(Recorded::Open(Box::new(entry)))
}

/// Whether `text`, which the card of `entry` sent, answers or dismisses it.
fn outcome_of(entry: &Entry, text: &str) -> crate::ask_settlement::AskOutcome {
    if text == dismiss_text(&entry.questions) {
        crate::ask_settlement::AskOutcome::Dismissed
    } else {
        crate::ask_settlement::AskOutcome::Answered
    }
}

/// Whether `row` is what the harness delivered for the card of `entry`: its id
/// names the card.
fn delivered_for(entry: &Entry, row: &crate::clients::session::LoadedEntry) -> bool {
    row.entry_id == crate::ids::idem_user_entry_id(&format!("ask:{}", entry.key()))
}

/// The question in a function result of `harness::ask`, as an open entry.
/// `None` for any other message, a refused ask, and a worker's card with an
/// object of its own, which takes its answer only through its entry.
fn entry_in(message: &AgentMessage) -> Option<Entry> {
    let AgentMessage::FunctionResult(result) = message else {
        return None;
    };
    if result.is_error || result.function_id != crate::functions::ASK_ID {
        return None;
    }
    let asked: AskResponse = serde_json::from_value(result.details.clone()).ok()?;
    asked.card.is_empty().then(|| Entry {
        session_id: asked.session_id,
        question_id: asked.question_id,
        turn_id: asked.turn_id,
        parent_session_id: None,
        waits_on: None,
        asked_by: None,
        questions: asked.questions,
        about: asked.about,
        asked_at: result.timestamp,
        expires_in_min: None,
        expires_at: None,
        on_expiry: AskExpiry::default(),
        keep_working: asked.keep_working,
        takes_files: true,
        state: AskState::Open,
        answers: None,
        answer_text: None,
        by: None,
        outcome: None,
        answered_at: None,
        settled_at: None,
        deliver_to: None,
        card: CardObjects::default(),
        secret: None,
        relay: None,
        withdraw: None,
    })
}

/// A question of the chat without a message that names it, and what is known of
/// its card.
struct OldCard {
    entry: Entry,
    /// When it closed, as its entry or its delivered answer says.
    closed_at: Option<i64>,
    recorded: Option<crate::ask_settlement::AskOutcome>,
}

impl OldCard {
    /// Whether its card may have sent `text` at `at`: it was open then, and the
    /// words fit it, as `fits` says, and what is recorded of it.
    fn may_have_sent(&self, text: &str, at: i64, fits: fn(&Entry, &str) -> bool) -> bool {
        use crate::ask_settlement::AskOutcome;
        let dismissal = text == EARLIER_DISMISS_TEXT || text == dismiss_text(&self.entry.questions);
        (dismissal || fits(&self.entry, text))
            && self
                .recorded
                .is_none_or(|outcome| (outcome == AskOutcome::Dismissed) == dismissal)
            && self.entry.asked_at < at
            && self.closed_at.is_none_or(|closed_at| at <= closed_at)
    }
}

/// What the card of `entry` sent through the chat, by a message that names no
/// card, only what it says. Only one that no other card can have sent counts:
/// two that ask the same can't be told apart, and an earlier page let a card
/// send twice. Else the card stays open. An answer that is sent twice does less
/// harm than one that is lost.
async fn sent_through_the_chat(
    deps: &Deps,
    entry: &Entry,
    settled: &[crate::ask_settlement::AskSettlement],
) -> Result<Option<crate::ask_settlement::AskOutcome>, HarnessError> {
    let path = deps
        .session()
        .await
        .messages(&entry.session_id, false)
        .await?;
    let ours = OldCard {
        entry: entry.clone(),
        closed_at: None,
        recorded: None,
    };
    let mut said: Vec<(String, i64)> = path
        .iter()
        .filter_map(|row| message_after(row, entry.asked_at))
        .filter(|(text, at)| ours.may_have_sent(text, *at, is_card_message))
        .collect();
    for row in &path {
        if said.is_empty() {
            return Ok(None);
        }
        let Some(other) = row.message.as_ref().and_then(entry_in) else {
            continue;
        };
        // A copied chat holds cards that send to the chat they came from.
        if other.session_id != entry.session_id || other.question_id == entry.question_id {
            continue;
        }
        let stored = find(deps, &other.session_id, &other.question_id).await?;
        let delivered = path.iter().filter(|row| delivered_for(&other, row));
        let closed_at = delivered
            .filter_map(|row| match &row.message {
                Some(AgentMessage::User(user)) => Some(user.timestamp),
                _ => None,
            })
            .chain(stored.and_then(|stored| stored.settled_at))
            .min();
        let recorded = settled
            .iter()
            .find(|settlement| settlement.question_id == other.question_id)
            .map(|settlement| settlement.outcome);
        let other = OldCard {
            entry: other,
            closed_at,
            recorded,
        };
        said.retain(|(text, at)| !other.may_have_sent(text, *at, may_be_card_message));
    }
    Ok(said.first().map(|(text, _)| match text.as_str() {
        EARLIER_DISMISS_TEXT => crate::ask_settlement::AskOutcome::Dismissed,
        text => outcome_of(entry, text),
    }))
}

/// An `answering` entry has everything needed for crash replay. A missing
/// outcome denotes the block-expiry notice, which reopens as `expired`.
async fn deliver(deps: &Deps, entry: Entry) -> Result<Entry, HarnessError> {
    let result = deliver_once(deps, entry.clone()).await;
    if result.is_err() {
        retry(deps, &entry, 1);
    }
    result
}

async fn deliver_once(deps: &Deps, entry: Entry) -> Result<Entry, HarnessError> {
    let block = entry.outcome.is_none();
    let delivered = match entry.deliver_to.as_deref() {
        // A side chat's own card: its call is held here.
        Some(crate::side_chat::consult::judge::DELIVER_TO) => {
            crate::side_chat::consult::judge::answered(deps, &entry).await
        }
        // So is the one a conversation's limits ask about.
        Some(crate::limits::DELIVER_TO) => crate::limits::answered(deps, &entry).await,
        Some(namespace) => answer_worker(deps, &entry, namespace).await,
        // The agent didn't ask, and nothing was saved: it isn't told.
        None if secret::ends_unsaid(&entry) => true,
        None => send_answer(deps, &entry, block).await?,
    };
    let mut before = entry;
    loop {
        let mut closed = before.clone();
        closed.state = if block {
            AskState::Expired
        } else {
            match before.outcome {
                Some(Outcome::Dismissed) => AskState::Dismissed,
                Some(Outcome::Withdrawn) => AskState::Withdrawn,
                _ => AskState::Answered,
            }
        };
        if !delivered {
            closed.outcome = Some(Outcome::NotDelivered);
        }
        if block {
            // Only told that nobody answered: it still takes an answer.
            closed.answered_at = None;
        } else {
            closed.settled_at = Some(AgentMessage::now_ms());
            closed = closed.pared();
        }
        if cas(deps, Some(&before), &closed).await? {
            if !block {
                settled(deps, &closed).await;
            }
            crate::needs_you::note_ask(deps, &closed.session_id, &closed.question_id).await;
            // The turn a sub-agent's answer started may have ended already, held
            // by this entry.
            if closed.parent_session_id.is_some() {
                release_later(deps, &closed.session_id, None);
            }
            return Ok(closed);
        }
        let current = get(deps, &before.session_id, &before.question_id).await?;
        // The worker reported a relay state while its answer was being
        // handed over (`applying` from its handler): the same reservation,
        // closed with that state kept. Anything else closed it already.
        if !same_reservation(&current, &before) {
            return Ok(current);
        }
        before = current;
    }
}

/// `current` is still the reservation `before` was, whatever relay state a
/// worker set on it since.
fn same_reservation(current: &Entry, before: &Entry) -> bool {
    current.state == AskState::Answering
        && Entry {
            relay: None,
            ..current.clone()
        } == Entry {
            relay: None,
            ..before.clone()
        }
}

/// The user message an answer becomes: its text, and the files of its
/// questions after it, in question order.
fn answer_message(entry: &Entry) -> Value {
    let answers = entry.answers.iter().flatten();
    let files: Vec<&AnswerAttachment> = answers.flat_map(|answer| &answer.attachments).collect();
    if files.is_empty() {
        return json!(entry.answer_text);
    }
    let mut content = vec![json!({ "type": "text", "text": entry.answer_text })];
    content.extend(files.into_iter().map(|file| json!(file)));
    json!({ "role": "user", "content": content, "timestamp": AgentMessage::now_ms() })
}

/// Deliver an iii card's answer as the session's next message. `false` when
/// the session is gone, or a Stop since ended the sub-agent that asked; an
/// error is retried.
async fn send_answer(deps: &Deps, entry: &Entry, block: bool) -> Result<bool, HarnessError> {
    if entry.parent_session_id.is_some()
        && crate::turn_loop::end_if_stopped(deps, &entry.session_id, entry.answered_at).await?
    {
        return Ok(false);
    }
    let mut exists = deps.session().await.exists(&entry.session_id).await?;
    if exists {
        let request = serde_json::from_value(json!({ "session_id": entry.session_id, "message": answer_message(entry),
                "idempotency_key": format!("{}:{}", if block { "ask-expiry" } else { "ask" }, entry.key()),
                "options": { "require_existing_session": true } }))
            .map_err(|error| HarnessError::State(format!("ask delivery request: {error}")))?;
        // The person's own answer comes after a Stop pressed before it, and
        // before one pressed later, as a message they type does: a delivery
        // tried again keeps the time it was given.
        let by_person = !block
            && entry
                .by
                .as_ref()
                .is_some_and(|by| !matches!(by.channel, Channel::Expiry | Channel::Agent));
        let written_at =
            by_person.then(|| entry.answered_at.unwrap_or_else(|| deps.cancels.tick(None)));
        let sent = match parent::answer_origin(entry) {
            Some(origin) if !block => {
                crate::functions::send::handle_agent_answer(deps, request, &origin).await
            }
            _ => crate::functions::send::handle_ask(deps, request, written_at).await,
        };
        match sent {
            // Not a turn it only joined: that one has its own Stop to find.
            Ok(sent) if !by_person && sent.merged.is_none() && sent.queued.is_none() => {
                stop_overtaken(deps, entry, sent.turn_id).await?;
            }
            Ok(_) => {}
            Err(error) => {
                exists = deps.session().await.exists(&entry.session_id).await?;
                if exists {
                    return Err(HarnessError::Dependency(format!(
                        "harness::send ask: {error}"
                    )));
                }
            }
        }
    }
    Ok(exists)
}

/// A turn takes a Stop asked for after a person's message as its own by that
/// message's stamp. An answer no person gave has none: its turn `turn_id` is
/// stopped here when a Stop came after the answer. A Stop later than this look
/// finds the turn itself.
async fn stop_overtaken(deps: &Deps, entry: &Entry, turn_id: String) -> Result<(), HarnessError> {
    use crate::functions::stop::{StopRequest, stop_one_at};
    let stopped_at = deps
        .cancels
        .stopped_since(&entry.session_id, entry.answered_at);
    let Some(stopped_at) = stopped_at else {
        return Ok(());
    };
    let by = deps
        .cancels
        .stopper_since(&entry.session_id, entry.answered_at);
    let request = StopRequest {
        session_id: entry.session_id.clone(),
        turn_id: Some(turn_id),
        ..Default::default()
    };
    boxed(|| stop_one_at(deps, request, stopped_at, by.as_ref())).await?;
    Ok(())
}

/// How long `<namespace>::harness::answer` may take.
pub const WORKER_ANSWER_TIMEOUT_MS: u64 = 10_000;

/// Hand a worker's card answer to `<namespace>::harness::answer`. Any answer
/// but `delivered: true` is final: the agent request it answers ends with
/// the agent's prompt, so it is never retried and never becomes a send.
async fn answer_worker(deps: &Deps, entry: &Entry, namespace: &str) -> bool {
    let function_id = format!("{namespace}{}", crate::functions::harnesses::ANSWER_SUFFIX);
    let call = deps.iii.call(iii_sdk::protocol::CallRequest {
        function_id: function_id.clone(),
        payload: json!({
            "session_id": entry.session_id,
            "turn_id": entry.turn_id,
            "question_id": entry.question_id,
            "answers": entry.answers.clone().unwrap_or_default(),
            "answer_text": entry.answer_text,
            "dismissed": entry.outcome == Some(Outcome::Dismissed),
            // Who answered (`by.user`, the device label): the worker keeps it
            // with what it applies (permission-requests §5).
            "by": entry.by,
        }),
        action: None,
        timeout_ms: Some(WORKER_ANSWER_TIMEOUT_MS),
    });
    let timeout = std::time::Duration::from_millis(WORKER_ANSWER_TIMEOUT_MS);
    match tokio::time::timeout(timeout, call).await {
        Ok(Ok(answer)) => answer.get("delivered") == Some(&Value::Bool(true)),
        Ok(Err(error)) => {
            tracing::warn!(%function_id, %error, "a worker's question answer failed");
            false
        }
        Err(_) => {
            tracing::warn!(%function_id, "a worker's question answer timed out");
            false
        }
    }
}

/// `harness::ask::withdraw` as another worker or a turn calls it.
pub async fn withdraw_called(deps: &Deps, req: WithdrawRequest) -> Result<Entry, HarnessError> {
    let call = iii_sdk::current_invocation();
    let entry = get(deps, &req.session_id, &req.question_id).await?;
    secret::check_withdrawal(deps, &entry, call.as_ref()).await?;
    withdraw(deps, req).await
}

pub async fn withdraw(deps: &Deps, req: WithdrawRequest) -> Result<Entry, HarnessError> {
    if let Some(detail) = &req.detail {
        check_relay_text("detail", detail)?;
    }
    let withdraw = (req.reason.is_some() || req.detail.is_some()).then(|| Withdrawal {
        reason: req.reason,
        detail: req.detail.clone(),
    });
    let closed = close_quietly(deps, &req.session_id, &req.question_id, |current| {
        current
            .is_open()
            .then(|| withdrawn(current, withdraw.clone()))
    })
    .await?;
    let Some(next) = closed else {
        return Err(get(deps, &req.session_id, &req.question_id)
            .await?
            .already_answered());
    };
    // No turn ends on a worker's card.
    if is_models_own(&next) {
        release_when_free(deps, &next.session_id, None).await;
    }
    Ok(next)
}

/// `entry` closed as withdrawn.
fn withdrawn(entry: &Entry, withdraw: Option<Withdrawal>) -> Entry {
    Entry {
        state: AskState::Withdrawn,
        answers: None,
        answer_text: secret::closed_text(entry),
        by: None,
        outcome: Some(Outcome::Withdrawn),
        answered_at: None,
        settled_at: Some(AgentMessage::now_ms()),
        withdraw,
        ..entry.clone()
    }
    .pared()
}

/// A relay or withdrawal text: at most [`MAX_RELAY_TEXT_BYTES`].
fn check_relay_text(field: &str, value: &str) -> Result<(), HarnessError> {
    if value.len() > MAX_RELAY_TEXT_BYTES {
        return Err(invalid(format!(
            "{field} must be at most {MAX_RELAY_TEXT_BYTES} bytes (got {})",
            value.len()
        )));
    }
    Ok(())
}

/// A relay's `attach`: one line of at most [`MAX_ATTACH_BYTES`], with no
/// control characters. The apps run it in a terminal, so nothing else
/// rides along (and they run only commands shaped like their provider's).
fn check_attach(value: &str) -> Result<(), HarnessError> {
    if value.len() > MAX_ATTACH_BYTES {
        return Err(invalid(format!(
            "attach must be at most {MAX_ATTACH_BYTES} bytes (got {})",
            value.len()
        )));
    }
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err(invalid(
            "attach must be one line of text, with no control characters",
        ));
    }
    Ok(())
}

/// How long the lookup of the connection that calls may take ([`is_registrant`]).
const RELAY_OWNER_TIMEOUT_MS: u64 = 5_000;

/// The refusal of a relay state from anyone but the worker an answered
/// card's answer went to.
fn relay_not_owner(req: &RelayRequest, why: impl Into<String>) -> HarnessError {
    HarnessError::rejected(
        "ask.relay_not_owner",
        why,
        json!({ "session_id": req.session_id, "question_id": req.question_id }),
    )
}

/// The engine's record of the worker connected as `name` in this harness's
/// namespace: its connection id and the functions it registered
/// (`engine::workers::info`). `None` when no such worker is connected.
async fn connected_worker(
    deps: &Deps,
    name: &str,
) -> Result<Option<(String, Vec<String>)>, HarnessError> {
    let namespace = crate::clients::engine::own_namespace();
    let request = iii_sdk::protocol::CallRequest {
        function_id: "engine::workers::info".into(),
        payload: json!({ "name": name, "namespace": namespace }),
        action: None,
        timeout_ms: Some(RELAY_OWNER_TIMEOUT_MS),
    };
    let timeout = std::time::Duration::from_millis(RELAY_OWNER_TIMEOUT_MS);
    match tokio::time::timeout(timeout, deps.iii.call(request)).await {
        Ok(Ok(info)) => {
            let Some(id) = info["worker"]["id"].as_str() else {
                return Ok(None);
            };
            let functions = info["functions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|f| f["namespace"].as_str().is_none_or(|ns| ns == namespace))
                .filter_map(|f| f["function_id"].as_str().map(str::to_owned))
                .collect();
            Ok(Some((id.to_owned(), functions)))
        }
        Ok(Err(iii_sdk::errors::Error::Remote { code, .. }))
            if code.eq_ignore_ascii_case("not_found") =>
        {
            Ok(None)
        }
        Ok(Err(error)) => Err(HarnessError::Dependency(format!(
            "engine::workers::info {name}: {error}"
        ))),
        Err(_) => Err(HarnessError::Dependency(format!(
            "engine::workers::info {name} timed out"
        ))),
    }
}

/// Whether `caller` is the connection that registered `function_id` in this
/// harness's namespace: the worker the engine knows by the caller's name
/// there must be the caller's own connection (same id), and must register
/// `function_id`. A name alone is no proof: names are unique per namespace
/// only, and another namespace's worker may carry the same one.
pub(crate) async fn is_registrant(
    deps: &Deps,
    caller: &RelayCaller,
    function_id: &str,
) -> Result<bool, HarnessError> {
    let (Some(id), Some(name), false) = (
        caller.worker_id.as_deref(),
        caller.worker_name.as_deref(),
        caller.activation,
    ) else {
        return Ok(false);
    };
    Ok(connected_worker(deps, name)
        .await?
        .is_some_and(|(worker, functions)| {
            worker == id && functions.iter().any(|f| f == function_id)
        }))
}

/// `harness::ask::relay`: keep how an answered card's answer is reaching
/// the worker's agent, and announce it (`harness::on-ask-relay`), never as
/// a second settle. Only the worker the answer went to may say: the
/// engine-stamped caller must be the connection that registered the
/// entry's `<deliver_to>::harness::answer`, called by itself (not an
/// observer's activation). The card must be answered, or have its answer in delivery
/// (a worker reports `applying` from its answer handler). A failed relay
/// is something that needs the person (the Needs-you index).
pub async fn relay(
    deps: &Deps,
    req: RelayRequest,
    caller: RelayCaller,
) -> Result<Entry, HarnessError> {
    for (field, value) in [("choice", &req.choice), ("detail", &req.detail)] {
        if let Some(value) = value {
            check_relay_text(field, value)?;
        }
    }
    if let Some(attach) = &req.attach {
        check_attach(attach)?;
    }
    let first = find(deps, &req.session_id, &req.question_id)
        .await?
        .ok_or_else(|| relay_not_owner(&req, "No such question card."))?;
    let Some(namespace) = first.deliver_to.clone() else {
        return Err(relay_not_owner(
            &req,
            "This card is the iii harness's own: no worker relays its answer.",
        ));
    };
    let answer_fn = format!("{namespace}{}", crate::functions::harnesses::ANSWER_SUFFIX);
    if !is_registrant(deps, &caller, &answer_fn).await? {
        return Err(relay_not_owner(
            &req,
            format!(
                "Only the worker that registers {answer_fn} may report this card's relay state, by its own call."
            ),
        ));
    }
    // One relay write and its watch change at a time per card: an older
    // handler must not cancel or replace the watch a newer state armed.
    let watch = deps.locks.guard(&relay_watch_id(&first)).await;
    loop {
        let before = get(deps, &req.session_id, &req.question_id).await?;
        let answered = match before.state {
            AskState::Answered => true,
            AskState::Answering => before.outcome == Some(Outcome::Answered),
            _ => false,
        };
        if !answered || before.deliver_to.as_deref() != Some(namespace.as_str()) {
            return Err(relay_not_owner(
                &req,
                format!(
                    "The card is {}: only an answered card takes a relay state.",
                    serde_json::to_value(before.state)
                        .ok()
                        .and_then(|state| state.as_str().map(str::to_owned))
                        .unwrap_or_default()
                ),
            ));
        }
        let choice = req
            .choice
            .clone()
            .or_else(|| before.relay.as_ref().and_then(|relay| relay.choice.clone()))
            .or_else(|| {
                // A multi-select answer names its picks in `choices`.
                let answer = before.answers.as_ref()?.first()?;
                answer
                    .choice
                    .clone()
                    .or_else(|| answer.choices.as_ref()?.first().cloned())
            });
        let next = Entry {
            relay: Some(Relay {
                state: req.state,
                at_ms: AgentMessage::now_ms(),
                choice,
                attach: req.attach.clone(),
                detail: req.detail.clone(),
            }),
            ..before.clone()
        };
        if cas(deps, Some(&before), &next).await? {
            watch_relay(deps, &next);
            drop(watch);
            announce(deps, crate::events::ON_ASK_RELAY_FN, &next).await;
            crate::needs_you::note_ask(deps, &next.session_id, &next.question_id).await;
            return Ok(next);
        }
    }
}

/// `entry` closed: say so, and let go of a secret it asked for in vain.
async fn settled(deps: &Deps, entry: &Entry) {
    secret::let_go(deps, entry);
    announce(deps, crate::events::ON_ASK_SETTLED_FN, entry).await;
}

/// Call an ask event (`harness::on-ask`, `on-ask-settled`, `on-ask-relay`)
/// for `entry`, with the root of its session tree when the tree resolves.
/// Nothing is looked up while nobody observes the event.
async fn announce(deps: &Deps, function_id: &str, entry: &Entry) {
    // Every way a question closes comes through here.
    if function_id == crate::events::ON_ASK_SETTLED_FN && entry.waits_on.is_some() {
        parent::cancel_wake(deps, entry).await;
    }
    if !deps.events.observed(function_id) {
        return;
    }
    let root = crate::needs_you::ask_root(deps, &entry.session_id, &entry.question_id).await;
    if function_id == crate::events::ON_ASK_RELAY_FN {
        deps.events.emit_ask_relay(entry, root).await;
    } else {
        deps.events.emit_ask(function_id, entry, root).await;
    }
}

fn relay_watch_id(entry: &Entry) -> String {
    format!("ask-relay:{}", entry.key())
}

/// Watch an `applying` relay: unless its worker reports another state
/// within [`RELAY_STALE_MS`], it becomes `failed` ([`relay_went_quiet`]),
/// so the card stops spinning and the person is told. Any other state
/// ends the watch. The caller holds the card's relay lock
/// ([`relay_watch_id`]) from the write `entry` is through this call.
// ponytail: in-process, armed again from the store at boot (recover).
fn watch_relay(deps: &Deps, entry: &Entry) {
    let id = relay_watch_id(entry);
    let Some(since) = entry
        .relay
        .as_ref()
        .filter(|relay| relay.state == RelayState::Applying)
        .map(|relay| relay.at_ms)
    else {
        deps.ask_timers.cancel(&id);
        return;
    };
    let worker = deps.clone();
    let (session, question) = (entry.session_id.clone(), entry.question_id.clone());
    deps.ask_timers
        .arm(id, since.saturating_add(RELAY_STALE_MS), async move {
            fail_quiet_relay(&worker, &session, &question, since, RELAY_RETRY_FIRST).await;
        });
}

/// [`watch_relay`] for the card as it is now, read again under its relay
/// lock: a snapshot read before (boot recovery) may be older than a relay
/// state written since.
async fn rewatch_relay(deps: &Deps, entry: &Entry) -> Result<(), HarnessError> {
    let _watch = deps.locks.guard(&relay_watch_id(entry)).await;
    if let Some(current) = find(deps, &entry.session_id, &entry.question_id).await? {
        watch_relay(deps, &current);
    }
    Ok(())
}

/// The first wait before [`rewatch_later`] tries again; each next wait
/// doubles, up to [`RELAY_RETRY_MAX`].
#[cfg(not(test))]
const RELAY_REWATCH_FIRST: std::time::Duration = std::time::Duration::from_secs(1);
#[cfg(test)]
const RELAY_REWATCH_FIRST: std::time::Duration = std::time::Duration::from_millis(20);

/// [`rewatch_relay`] in the background, after `wait`, tried again with a
/// doubled wait after each state error: boot recovery goes on with the
/// card meanwhile, and each try reads the card as it is then, never the
/// listed snapshot.
fn rewatch_later(deps: &Deps, entry: &Entry, wait: std::time::Duration) {
    let worker = deps.clone();
    let entry = entry.clone();
    let at_ms = AgentMessage::now_ms().saturating_add(wait.as_millis() as i64);
    deps.ask_timers.arm(
        format!("ask-relay-rewatch:{}", entry.key()),
        at_ms,
        async move {
            if let Err(error) = rewatch_relay(&worker, &entry).await {
                tracing::warn!(%error, ?wait, "could not watch a relay again; trying again");
                rewatch_later(&worker, &entry, (wait * 2).min(RELAY_RETRY_MAX));
            }
        },
    );
}

/// The first wait before [`fail_quiet_relay`] tries again after a state
/// error; each next wait doubles, up to [`RELAY_RETRY_MAX`].
const RELAY_RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(1);
const RELAY_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(60);

/// The watch's work: [`relay_went_quiet`], tried again after a state error
/// until it answers. Each try reads the card again, so a relay a newer
/// state replaced meanwhile (or a purged card) ends it with nothing done.
// ponytail: in-process like the watch, no attempt limit; boot recovery
// watches a relay still `applying` again.
pub(crate) async fn fail_quiet_relay(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    since: i64,
    first_wait: std::time::Duration,
) {
    let mut wait = first_wait;
    while let Err(error) = relay_went_quiet(deps, session_id, question_id, since).await {
        tracing::warn!(session_id, question_id, %error, ?wait, "could not fail a relay that went quiet; trying again");
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(RELAY_RETRY_MAX);
    }
}

/// Fail the relay of a card still `applying` since `since`: `failed` with
/// [`RELAY_STALE_DETAIL`], the choice kept, no `attach` (the harness knows
/// no terminal). Announced like a worker's relay state. `None` when the
/// card moved on meanwhile.
pub(crate) async fn relay_went_quiet(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    since: i64,
) -> Result<Option<Entry>, HarnessError> {
    loop {
        let Some(before) = find(deps, session_id, question_id).await? else {
            return Ok(None);
        };
        let Some(relay) = before
            .relay
            .as_ref()
            .filter(|relay| relay.state == RelayState::Applying && relay.at_ms == since)
        else {
            return Ok(None);
        };
        let next = Entry {
            relay: Some(Relay {
                state: RelayState::Failed,
                at_ms: AgentMessage::now_ms(),
                choice: relay.choice.clone(),
                attach: None,
                detail: Some(RELAY_STALE_DETAIL.into()),
            }),
            ..before.clone()
        };
        if cas(deps, Some(&before), &next).await? {
            announce(deps, crate::events::ON_ASK_RELAY_FN, &next).await;
            crate::needs_you::note_ask(deps, session_id, question_id).await;
            return Ok(Some(next));
        }
    }
}

/// Close a question the person knows has gone stale, delivering nothing:
/// the agent is not told, no turn starts. Unlike `answer` with
/// `dismissed: true` (which tells the agent to go on with its best
/// judgement, and so is kept to low-stakes classes), any class may be
/// cleared this way, because the agent gets no decision to act on.
///
/// When that leaves the session with no open question and its last turn
/// ended on one, the turn's ask marker is cleared and the status
/// re-projected, so the chat stops reading "awaiting answer".
pub async fn dismiss(deps: &Deps, req: DismissRequest) -> Result<Entry, HarnessError> {
    check_caller_channel(&req.by)?;
    if let Some(told) = dismiss_child(deps, &req.session_id, &req.question_id, &req.by).await? {
        return Ok(told);
    }
    let before = get(deps, &req.session_id, &req.question_id).await?;
    if !before.is_open() {
        return Err(before.already_answered());
    }
    let next = Entry {
        state: AskState::Dismissed,
        answers: None,
        answer_text: secret::closed_text(&before),
        by: Some(req.by),
        outcome: Some(Outcome::Dismissed),
        settled_at: Some(AgentMessage::now_ms()),
        ..before.clone()
    }
    .pared();
    if !cas(deps, Some(&before), &next).await? {
        return Err(get(deps, &req.session_id, &req.question_id)
            .await?
            .already_answered());
    }
    deps.ask_timers
        .cancel(&format!("ask-expiry:{}", next.key()));
    settled(deps, &next).await;
    crate::needs_you::note_ask(deps, &next.session_id, &next.question_id).await;
    release_when_free(deps, &req.session_id, None).await;
    Ok(next)
}

/// Dismiss a sub-agent's question and tell it: silence would leave its parent
/// waiting for a result that never comes. Delivered like an answer, once and
/// over a restart. `None`, with nothing done, for any other question, and for
/// one that expired: that sub-agent was told already to finish without it.
async fn dismiss_child(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    by: &AnswerBy,
) -> Result<Option<Entry>, HarnessError> {
    loop {
        let before = find(deps, session_id, question_id).await?.filter(|entry| {
            entry.parent_session_id.is_some()
                && entry.state == AskState::Open
                && answered_by_next_message(entry)
        });
        let Some(before) = before else {
            return Ok(None);
        };
        let next = Entry {
            state: AskState::Answering,
            answers: None,
            answer_text: Some(child_dismiss_text(&before.questions)),
            by: Some(by.clone()),
            outcome: Some(Outcome::Dismissed),
            answered_at: Some(deps.cancels.tick(None)),
            ..before.clone()
        };
        if cas(deps, Some(&before), &next).await? {
            deps.ask_timers
                .cancel(&format!("ask-expiry:{}", next.key()));
            crate::needs_you::note_ask(deps, session_id, question_id).await;
            return deliver(deps, next).await.map(Some);
        }
    }
}

/// Withdraw every open question of the iii model in `session_id`, whose agent
/// failed or, at `stopped_at`, was stopped. That Stop also takes back an
/// answer given before it that is still on its way; a later one goes on.
pub(crate) async fn withdraw_all(
    deps: &Deps,
    session_id: &str,
    stopped_at: Option<i64>,
) -> Result<(), HarnessError> {
    let ends = |entry: &Entry| {
        entry.session_id == session_id
            && answered_by_next_message(entry)
            && (entry.is_open()
                || (entry.state == AskState::Answering && entry.answered_at < stopped_at))
    };
    for entry in all(deps).await?.into_iter().filter(|entry| ends(entry)) {
        close_quietly(deps, session_id, &entry.question_id, |current| {
            let stopped = Withdrawal {
                reason: Some(WithdrawReason::TurnStopped),
                detail: None,
            };
            ends(current).then(|| withdrawn(current, Some(stopped)))
        })
        .await?;
    }
    Ok(())
}

/// Clear the "ended on a question" marker of a terminal turn once no
/// question in the session is open any more, and re-project its status.
/// `turn_id`, when given, limits it to that turn (a card with no ask entry,
/// whose dismissal only a settlement records). Under the session lock: a
/// turn starting meanwhile owns the status.
///
/// A sub-agent whose finished turn no question holds any more has ended for
/// good, whichever step asked: its parent hears it. That it is owed goes into
/// the same write, so a crash in between leaves it to the orphan redrive.
pub(crate) async fn release_awaiting(
    deps: &Deps,
    session_id: &str,
    turn_id: Option<&str>,
) -> Result<(), HarnessError> {
    let guard = deps.locks.guard(session_id).await;
    release_locked(deps, session_id, turn_id, guard).await
}

async fn release_locked(
    deps: &Deps,
    session_id: &str,
    turn_id: Option<&str>,
    _guard: crate::locks::LockGuard,
) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some(mut record) =
        crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?
    else {
        return Ok(());
    };
    if !record.status.is_terminal() || turn_id.is_some_and(|turn| turn != record.turn_id) {
        return Ok(());
    }
    let released = record.ask_step == Some(record.step) && open_count(deps, session_id).await? == 0;
    let child_ended = crate::child_report::report_parent(&record).is_some()
        && !record.exchange_finished
        && !record.continues
        && !crate::turn_loop::child_awaits_answer(deps, &record).await?
        && !crate::bindings::session_observing(deps, &record).await;
    if !released && !child_ended {
        return Ok(());
    }
    if released {
        record.ask_step = None;
    }
    record.owes_completion |= child_ended;
    crate::state::put_turn(&deps.iii, &record, timeout).await?;
    crate::session_status::project(&deps.session().await, &record).await;
    if child_ended {
        let ended = if record.abort {
            // A Stop that a crash cut short ends it as stopped.
            boxed(|| crate::turn_loop::end_stopped_exchange(deps, &mut record))
                .await
                .map(|_| ())
        } else {
            boxed(|| crate::turn_loop::settle_unreseeded(deps, &mut record, timeout)).await
        };
        if let Err(error) = ended {
            crate::inflight::suspect_unenqueued(session_id, &record.turn_id, record.step);
            return Err(error);
        }
    }
    Ok(())
}

/// [`release_awaiting`] for a question that has just closed: never an error,
/// and never a wait. A step holds the session lock for as long as its calls
/// run, and an agent withdraws from inside its own step, so while the lock is
/// taken, or when it fails, the release goes on in the background.
async fn release_when_free(deps: &Deps, session_id: &str, turn_id: Option<&str>) {
    if let Some(guard) = deps.locks.try_guard(session_id) {
        match release_locked(deps, session_id, turn_id, guard).await {
            Ok(()) => return,
            Err(error) => {
                tracing::warn!(session_id, %error, "a question closed; its turn is not released yet");
            }
        }
    }
    release_later(deps, session_id, turn_id);
}

fn release_later(deps: &Deps, session_id: &str, turn_id: Option<&str>) {
    const RETRY_DELAYS_S: [u64; 4] = [1, 2, 4, 8];
    let (deps, session_id) = (deps.clone(), session_id.to_owned());
    let turn_id = turn_id.map(str::to_owned);
    tokio::spawn(async move {
        for delay in RETRY_DELAYS_S {
            let released = release_awaiting(&deps, &session_id, turn_id.as_deref()).await;
            let Err(error) = released else {
                return;
            };
            tracing::warn!(%session_id, %error, "a question closed; its turn is not released yet");
            tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        }
        if let Err(error) = release_awaiting(&deps, &session_id, turn_id.as_deref()).await {
            tracing::warn!(%session_id, %error, "a question closed; its turn is left to the next boot");
        }
    });
}

/// What the parent's report adds when `child`'s question was closed without a
/// word to it after its last turn `turn_id`, which ended at `ended_at`: the
/// reply it carries is from before. Empty otherwise.
pub(crate) async fn closed_note(deps: &Deps, child: &str, turn_id: &str, ended_at: i64) -> String {
    let entries = match all(deps).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(session_id = child, %error, "a report does not say whether a question was closed");
            return String::new();
        }
    };
    let asked: String = entries
        .iter()
        .filter(|entry| {
            entry.session_id == child
                && closed_unsaid(entry, turn_id)
                && entry.settled_at >= Some(ended_at)
        })
        .map(|entry| question_lines(&entry.questions))
        .collect();
    if asked.is_empty() {
        return asked;
    }
    format!("\nIt had asked this and got no answer, because the question was closed:\n{asked}")
}

/// Closed with nothing sent to its agent, whose last turn is `turn_id`. A
/// sub-agent that is told of a dismissal keeps the text it was told. One only
/// recorded as answered got the answer as a message, if at all: then a turn
/// came after the one that asked.
fn closed_unsaid(entry: &Entry, turn_id: &str) -> bool {
    match entry.state {
        AskState::Withdrawn => true,
        AskState::Dismissed => entry.answer_text.is_none(),
        AskState::Answered => {
            entry.answer_text.as_deref() == Some(LEGACY_ANSWER_TEXT) && entry.turn_id == turn_id
        }
        _ => false,
    }
}

/// Longest `answer_text` a card answered by a message keeps, in bytes.
pub const MESSAGE_ANSWER_MAX_BYTES: usize = 4_096;

/// The `answer_text` of a card `harness::ask::settle` recorded as answered:
/// the answer went as the person's message, which that call does not carry.
pub const LEGACY_ANSWER_TEXT: &str = "(answered in the chat)";

/// Whether the iii model asked it, so that its turn may have ended on it: not
/// a worker's card (a v2 object, or any `deliver_to`), nor a card for a secret
/// the person opened themselves.
fn is_models_own(entry: &Entry) -> bool {
    entry.deliver_to.is_none() && entry.card.is_empty() && !secret::is_users_own(entry)
}

/// Whether the person's next message answers `entry`: the iii model's own
/// `harness::ask` card, whose tool result tells the agent the answer
/// arrives as the person's next message. A worker's card and one that asks
/// for a secret take their answer through `harness::ask::answer` only.
fn answered_by_next_message(entry: &Entry) -> bool {
    is_models_own(entry) && entry.secret.is_none()
}

/// Whether `entry` was open when a message was sent at `sent_at`, by this
/// harness's clock. A message is matched against the cards open then: one it
/// has closed since is still the one it answered when it is tried again.
fn was_open(entry: &Entry, sent_at: i64) -> bool {
    let closed_at = entry.answered_at.or(entry.settled_at);
    entry.asked_at < sent_at && closed_at.is_none_or(|at| at >= sent_at)
}

/// Whether `entry` closed in a way no message of the person closes a card: by an
/// answer given on it, or taken back.
fn closed_without_message(entry: &Entry) -> bool {
    entry.answers.is_some() || entry.outcome == Some(Outcome::Withdrawn)
}

/// Whether the person's message `text` answers `entry`, one of the session's
/// cards `open` when it was sent. A turn that ended on its question takes any
/// message as the answer, unless the message is the answer to the card of an
/// agent that kept working. That agent may be told something else meanwhile, so
/// its card closes only on a message with a line for each question, as the apps
/// send an answer. Such a message closes one card: the one whose options it
/// names, else the one with the most questions. When two fit alike, all stay
/// open for `harness::ask::answer`, which says which one it means.
fn message_answers(open: &[&Entry], entry: &Entry, text: &str) -> bool {
    let any_named = open.iter().any(|card| is_card_answer(card, text));
    let about_working = open
        .iter()
        .any(|card| card.keep_working && has_answer_lines(card, text));
    if !about_working {
        return if has_answer_lines(entry, text) {
            is_card_answer(entry, text) || !any_named
        } else {
            !entry.keep_working
        };
    }
    let mut fits: Vec<&Entry> = open
        .iter()
        .copied()
        .filter(|card| {
            if any_named {
                is_card_answer(card, text)
            } else {
                has_answer_lines(card, text)
            }
        })
        .collect();
    let most = fits.iter().map(|card| card.questions.len()).max();
    fits.retain(|card| Some(card.questions.len()) == most);
    matches!(fits[..], [only] if only.question_id == entry.question_id)
}

/// Whether `text` holds a `Header: ` line for each question of `entry`, in
/// question order.
fn has_answer_lines(entry: &Entry, text: &str) -> bool {
    let mut lines = text.lines();
    entry.questions.iter().all(|question| {
        lines.any(|line| {
            line.strip_prefix(question.header.as_str())
                .is_some_and(|rest| rest.starts_with(": "))
        })
    })
}

/// Whom the iii model's open questions in `session_id` wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Awaited {
    Person,
    /// Only the agent that started this sub-agent.
    Agent,
}

/// `None` when no question is open. An answer on its way does not count: it
/// brings a turn of its own.
pub(crate) async fn waits_for_answer(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<Awaited>, HarnessError> {
    let mut awaited = None;
    for entry in all(deps).await? {
        if entry.session_id == session_id && entry.is_open() && is_models_own(&entry) {
            if entry.waits_on.is_none() {
                return Ok(Some(Awaited::Person));
            }
            awaited = Some(Awaited::Agent);
        }
    }
    Ok(awaited)
}

/// Whether an answer is still to come that goes on with the sub-agent
/// `session_id`: its question is open, or the answer is on its way. Not once a
/// question expired: the sub-agent was told to finish without it.
pub(crate) async fn holds_child(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    Ok(all(deps).await?.iter().any(|entry| {
        entry.session_id == session_id
            && entry.parent_session_id.is_some()
            && matches!(entry.state, AskState::Open | AskState::Answering)
            && answered_by_next_message(entry)
    }))
}

/// `text` cut to at most [`MESSAGE_ANSWER_MAX_BYTES`] on a character
/// boundary, with an ellipsis when cut.
fn message_answer_text(text: &str) -> String {
    let text = text.trim();
    if text.len() <= MESSAGE_ANSWER_MAX_BYTES {
        return text.to_owned();
    }
    let cut = text.floor_char_boundary(MESSAGE_ANSWER_MAX_BYTES - '…'.len_utf8());
    format!("{}…", &text[..cut])
}

/// Whether `text` is `entry`'s answer as a chat card sends it when the
/// person picks options: one `Header: answer` line per question, in question
/// order, each answer one of the question's option labels, or for a
/// multi-select question several of them in option order joined with `, `
/// (the apps' `formatAnswer`: Android `ui/agent/Ask.kt`, Apple
/// `UI/Agent/Ask.swift`). An Other text does not qualify: an agent's prose
/// can look like one (`Deploy: staging is live`).
fn is_formatted_answer(entry: &Entry, text: &str) -> bool {
    answers_each_question(entry, text, picks_options)
}

/// The dismissal every card sent before [`dismiss_text`] named its questions.
/// It does not say whose it is ([`sent_through_the_chat`]).
const EARLIER_DISMISS_TEXT: &str = "I dismissed your questions without answering them. Go on with your best judgement; ask again later only if you really must.";

/// Whether `text` is what a card without an entry sent for `entry` through the
/// chat: options, `(skipped)`, or a dismissal that names its questions. Text
/// of the person's own can't be told from any other message.
fn is_card_message(entry: &Entry, text: &str) -> bool {
    text == dismiss_text(&entry.questions) || is_card_answer(entry, text)
}

/// Whether `text` answers each question of `entry` with its options or
/// `(skipped)`, as its card sends that.
fn is_card_answer(entry: &Entry, text: &str) -> bool {
    answers_each_question(entry, text, |question, answer| {
        answer == "(skipped)" || picks_options(question, answer)
    })
}

/// Like [`is_card_message`], but words typed into the card count too: enough to
/// say that another card may have sent `text`, not that it did.
fn may_be_card_message(entry: &Entry, text: &str) -> bool {
    text == dismiss_text(&entry.questions)
        || answers_each_question(entry, text, |question, answer| {
            answer == "(skipped)"
                || picks_options(question, answer)
                || question.free_text && !answer.trim().is_empty()
        })
}

/// Whether `text` holds one `Header: answer` line per question, in question
/// order, each with an answer that `is_answer` takes.
fn answers_each_question(
    entry: &Entry,
    text: &str,
    is_answer: impl Fn(&AskQuestion, &str) -> bool,
) -> bool {
    let lines: Vec<&str> = text.trim().split('\n').collect();
    !entry.questions.is_empty()
        && lines.len() == entry.questions.len()
        && entry.questions.iter().zip(lines).all(|(question, line)| {
            line.strip_prefix(question.header.as_str())
                .and_then(|rest| rest.strip_prefix(": "))
                .is_some_and(|answer| is_answer(question, answer))
        })
}

/// Whether `answer` names options of `question` as its card sends them.
fn picks_options(question: &AskQuestion, answer: &str) -> bool {
    let labels: Vec<&str> = question.options.iter().map(|o| o.label.as_str()).collect();
    if question.multi_select {
        joins_in_order(&labels, answer)
    } else {
        labels.contains(&answer)
    }
}

/// Whether `answer` is one or more of `labels`, in their order, joined with
/// `, `.
fn joins_in_order(labels: &[&str], answer: &str) -> bool {
    labels.iter().enumerate().any(|(at, label)| {
        answer.strip_prefix(label).is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix(", ")
                    .is_some_and(|rest| joins_in_order(&labels[at + 1..], rest))
        })
    })
}

/// `entry` closed as answered by the person's message `text`: no answers
/// rows (the message is free text), `by.channel` `message`.
fn closed_by_message(entry: &Entry, text: &str) -> Entry {
    Entry {
        state: AskState::Answered,
        answers: None,
        answer_text: Some(message_answer_text(text)),
        by: Some(AnswerBy {
            channel: Channel::Message,
            user: None,
        }),
        outcome: Some(Outcome::Answered),
        settled_at: Some(AgentMessage::now_ms()),
        ..entry.clone()
    }
    .pared()
}

/// How many times [`close_quietly`] reads and swaps one card before it
/// gives up on writers that keep changing it (its caller tries again later).
const CLOSE_ATTEMPTS: usize = 16;

/// Close one entry with what `close` makes of it as it is now, delivering
/// nothing; `close` answers `None` to leave it (it moved on meanwhile).
/// Like every other settle: the expiry is cancelled, `harness::on-ask-settled`
/// announced and the Needs-you item noted. `None` when it was left.
async fn close_quietly(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    close: impl Fn(&Entry) -> Option<Entry>,
) -> Result<Option<Entry>, HarnessError> {
    for _ in 0..CLOSE_ATTEMPTS {
        let Some(before) = find(deps, session_id, question_id).await? else {
            return Ok(None);
        };
        let Some(next) = close(&before) else {
            return Ok(None);
        };
        if cas(deps, Some(&before), &next).await? {
            deps.ask_timers
                .cancel(&format!("ask-expiry:{}", next.key()));
            settled(deps, &next).await;
            crate::needs_you::note_ask(deps, session_id, question_id).await;
            return Ok(Some(next));
        }
    }
    tracing::warn!(
        session_id,
        question_id,
        attempts = CLOSE_ATTEMPTS,
        "the card kept changing while it was being closed"
    );
    Err(HarnessError::State(format!(
        "ask entry {session_id}/{question_id} kept changing; not closed after {CLOSE_ATTEMPTS} tries"
    )))
}

/// Settle every open card of `session_id` that the person's message `text`,
/// sent at `sent_at` (epoch ms), answers: the iii model's cards
/// ([`answered_by_next_message`]) asked before it. Nothing is delivered and
/// nothing is appended: the message itself is the answer, and it is already
/// on its way to the agent. A card asked after `sent_at` (the turn the
/// message steers posed it meanwhile) is not this message's to answer.
// ponytail: the private state accessors list a whole scope (no key prefix),
// so this reads every card; it runs after the send has answered.
pub async fn settle_by_message(
    deps: &Deps,
    session_id: &str,
    sent_at: i64,
    text: &str,
) -> Result<Vec<Entry>, HarnessError> {
    let may_answer = |entry: &Entry| {
        entry.session_id == session_id
            && answered_by_next_message(entry)
            && was_open(entry, sent_at)
    };
    let mut cards = all(deps).await?;
    cards.retain(|entry| may_answer(entry));
    let open: Vec<&Entry> = cards.iter().collect();
    let answers =
        |entry: &Entry| entry.is_open() && may_answer(entry) && message_answers(&open, entry, text);
    let mut settled = Vec::new();
    for entry in &open {
        if !answers(entry) {
            continue;
        }
        let closed = close_quietly(deps, session_id, &entry.question_id, |current| {
            answers(current).then(|| closed_by_message(current, text))
        })
        .await?;
        settled.extend(closed);
    }
    if !settled.is_empty() {
        // The turn that read the answer may have ended before its card closed.
        release_when_free(deps, session_id, None).await;
    }
    Ok(settled)
}

/// How many times a settle that fails ([`note_message`],
/// [`note_legacy_settle`]) is tried, 1 s apart doubling to 60 s, before it
/// is left to the boot heal ([`heal_answered`]).
const SETTLE_ATTEMPTS: u32 = 10;

/// [`settle_by_message`] for a send that already landed: never an error. A
/// settle that fails is tried again in the background (1 s doubling to
/// 60 s, [`SETTLE_ATTEMPTS`] tries in all); a keyed send's stamp lets the
/// boot heal settle what is still open after that, or after a restart.
pub async fn note_message(deps: &Deps, session_id: &str, sent_at: i64, text: &str) {
    if let Err(error) = settle_by_message(deps, session_id, sent_at, text).await {
        tracing::warn!(session_id, %error, "a message could not settle the cards it answers; trying again");
        let retry = MessageSettle {
            session_id: session_id.to_owned(),
            sent_at,
            text: text.to_owned(),
            attempt: 2,
        };
        settle_by_message_later(deps, retry, RELAY_RETRY_FIRST);
    }
}

/// A [`settle_by_message`] to try again: its `attempt`th try.
struct MessageSettle {
    session_id: String,
    sent_at: i64,
    text: String,
    attempt: u32,
}

impl MessageSettle {
    /// One timer per message: the session, the send's time and its text.
    fn timer_id(&self) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(self.text.as_bytes());
        let hash: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        format!("ask-message:{}:{}:{hash}", self.session_id, self.sent_at)
    }
}

fn settle_by_message_later(deps: &Deps, retry: MessageSettle, wait: std::time::Duration) {
    let worker = deps.clone();
    let at_ms = AgentMessage::now_ms().saturating_add(wait.as_millis() as i64);
    deps.ask_timers.arm(retry.timer_id(), at_ms, async move {
        let settled =
            settle_by_message(&worker, &retry.session_id, retry.sent_at, &retry.text).await;
        let Err(error) = settled else {
            return;
        };
        if retry.attempt >= SETTLE_ATTEMPTS {
            tracing::warn!(session_id = %retry.session_id, %error, attempts = retry.attempt, "a message could not settle the cards it answers; leaving them to the boot heal");
            return;
        }
        tracing::warn!(session_id = %retry.session_id, %error, ?wait, "a message could not settle the cards it answers; trying again");
        let next = MessageSettle {
            attempt: retry.attempt + 1,
            ..retry
        };
        settle_by_message_later(&worker, next, (wait * 2).min(RELAY_RETRY_MAX));
    });
}

/// `current` closed the way `harness::ask::settle` recorded its card:
/// answered (through the console's own send, whose text that call does not
/// carry) or dismissed. Only the iii model's open card; `None` otherwise.
/// Nothing is sent: a sub-agent whose question closes this way ends on the
/// reply it gave.
fn closed_by_legacy(current: &Entry, outcome: crate::ask_settlement::AskOutcome) -> Option<Entry> {
    use crate::ask_settlement::AskOutcome;
    if !current.is_open() || !answered_by_next_message(current) {
        return None;
    }
    let (state, outcome, answer_text) = match outcome {
        AskOutcome::Answered => (
            AskState::Answered,
            Outcome::Answered,
            Some(LEGACY_ANSWER_TEXT.to_owned()),
        ),
        // As `harness::ask::dismiss`: no answer text.
        AskOutcome::Dismissed => (AskState::Dismissed, Outcome::Dismissed, None),
    };
    let closed = Entry {
        state,
        answers: None,
        answer_text,
        by: Some(AnswerBy {
            channel: Channel::Chat,
            user: None,
        }),
        outcome: Some(outcome),
        settled_at: Some(AgentMessage::now_ms()),
        ..current.clone()
    };
    Some(closed.pared())
}

/// `harness::ask::settle` for a card that has an entry: the console's
/// record that its card was answered (through its own send) or dismissed
/// closes the entry too, delivering nothing. Only the iii model's own
/// card: a worker's card is answered through `harness::ask::answer`.
/// `None` when no such entry is open.
pub async fn settle_legacy(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    outcome: crate::ask_settlement::AskOutcome,
) -> Result<Option<Entry>, HarnessError> {
    close_quietly(deps, session_id, question_id, |current| {
        closed_by_legacy(current, outcome)
    })
    .await
}

/// [`settle_legacy`] once the console's record is kept, then, for a
/// dismissal that names its turn, [`release_awaiting`]: never an error. A
/// settle that fails is tried again in the background (1 s doubling to
/// 60 s, [`SETTLE_ATTEMPTS`] tries in all), the release after it; the boot
/// heal closes what is still open from the record.
pub async fn note_legacy_settle(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    outcome: crate::ask_settlement::AskOutcome,
    turn_id: Option<&str>,
) {
    let settle = LegacySettle {
        session_id: session_id.to_owned(),
        question_id: question_id.to_owned(),
        outcome,
        turn_id: turn_id.map(str::to_owned),
        attempt: 1,
    };
    if let Err(error) = settle.run(deps).await {
        tracing::warn!(session_id, question_id, %error, "ask settled; its entry stays open for now");
        let retry = LegacySettle {
            attempt: 2,
            ..settle
        };
        settle_legacy_later(deps, retry, RELAY_RETRY_FIRST);
    }
}

/// A `harness::ask::settle` whose entry is still to close: its `attempt`th
/// try.
struct LegacySettle {
    session_id: String,
    question_id: String,
    outcome: crate::ask_settlement::AskOutcome,
    turn_id: Option<String>,
    attempt: u32,
}

impl LegacySettle {
    /// Close the entry (`None` when none was open); a dismissal that names
    /// its turn then releases it.
    async fn run(&self, deps: &Deps) -> Result<Option<Entry>, HarnessError> {
        let closed = settle_legacy(deps, &self.session_id, &self.question_id, self.outcome).await?;
        if closed.is_some() {
            release_when_free(deps, &self.session_id, None).await;
        }
        if self.outcome == crate::ask_settlement::AskOutcome::Dismissed
            && let Some(turn_id) = self.turn_id.as_deref()
        {
            release_when_free(deps, &self.session_id, Some(turn_id)).await;
        }
        Ok(closed)
    }
}

fn settle_legacy_later(deps: &Deps, settle: LegacySettle, wait: std::time::Duration) {
    let worker = deps.clone();
    let at_ms = AgentMessage::now_ms().saturating_add(wait.as_millis() as i64);
    deps.ask_timers.arm(
        format!("ask-legacy:{}/{}", settle.session_id, settle.question_id),
        at_ms,
        async move {
            let Err(error) = settle.run(&worker).await else {
                return;
            };
            if settle.attempt >= SETTLE_ATTEMPTS {
                tracing::warn!(session_id = %settle.session_id, question_id = %settle.question_id, %error, attempts = settle.attempt, "ask settled; leaving its entry to the boot heal");
                return;
            }
            tracing::warn!(session_id = %settle.session_id, question_id = %settle.question_id, %error, ?wait, "ask settled; its entry stays open for now");
            let next = LegacySettle {
                attempt: settle.attempt + 1,
                ..settle
            };
            settle_legacy_later(&worker, next, (wait * 2).min(RELAY_RETRY_MAX));
        },
    );
}

/// Whether a transcript entry id is an answer or expiry notice the harness
/// delivered for a card (`ask:` / `ask-expiry:` idempotency keys): an answer
/// to that card, not the person's next message.
fn is_ask_delivery(entry_id: &str) -> bool {
    ["ask:", "ask-expiry:"]
        .iter()
        .any(|key| entry_id.starts_with(&crate::ids::idem_user_entry_id(key)))
}

/// The text of `entry` when it may be the message that answered a card
/// asked at `asked_at`: a user message with no origin (a notification, a
/// child's report and an agent worker's writes carry one), not a card's
/// delivered answer, sent after the card was asked, with text. A message
/// queued before the card was asked lands after it in the transcript but
/// keeps its earlier timestamp.
fn message_after(
    entry: &crate::clients::session::LoadedEntry,
    asked_at: i64,
) -> Option<(String, i64)> {
    let Some(AgentMessage::User(user)) = &entry.message else {
        return None;
    };
    if entry.origin.is_some() || is_ask_delivery(&entry.entry_id) || user.timestamp <= asked_at {
        return None;
    }
    let text = crate::types::attachment_names::words(&user.content);
    let text = text.trim();
    (!text.is_empty()).then(|| (text.to_owned(), user.timestamp))
}

/// Where the time person stamps began is kept, in this private scope. No
/// session id is empty, so the key names no entry and no legacy row.
const PERSON_STAMPS_KEY: &str = "/person-stamps-since";
const PERSON_STAMPS_FIELD: &str = "person_stamps_since";

/// When this harness began stamping a person's message
/// ([`crate::types::turn::IdemRecord::person`]): the first boot that asks
/// writes its own time, and every later one reads it. A message sent since
/// answers a card at heal only with its stamp; one sent before may still
/// answer it with the card's own formatted answer.
async fn person_stamps_since(deps: &Deps) -> Result<i64, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let since = |value: &Value| value.get(PERSON_STAMPS_FIELD).and_then(Value::as_i64);
    let stored = crate::state::state_get(&deps.iii, SCOPE, PERSON_STAMPS_KEY, timeout).await?;
    if let Some(at) = since(&stored) {
        return Ok(at);
    }
    let now = AgentMessage::now_ms();
    let marker = json!({ PERSON_STAMPS_FIELD: now });
    let expected = (!stored.is_null()).then_some(stored);
    match crate::state::cas_value(
        &deps.iii,
        SCOPE,
        PERSON_STAMPS_KEY,
        expected,
        marker,
        timeout,
    )
    .await?
    {
        None => Ok(now),
        Some(current) => since(&current).ok_or_else(|| {
            HarnessError::State(format!("unreadable {SCOPE}/{PERSON_STAMPS_KEY}: {current}"))
        }),
    }
}

/// Whether transcript entry `entry_id` of `session_id` is a person's own
/// message by the stamp its send left on its idempotency record
/// ([`crate::types::turn::IdemRecord::person`]); `seen` keeps the answers
/// of one pass. Nothing else on the row can tell: an agent's send to
/// another session and a side chat's summary prompt carry no origin either.
async fn stamped_by_person(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    seen: &mut std::collections::HashMap<String, bool>,
) -> Result<bool, HarnessError> {
    if let Some(known) = seen.get(entry_id) {
        return Ok(*known);
    }
    let Some(key) = crate::ids::idem_key_of(entry_id) else {
        return Ok(false);
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let person = crate::state::get_idem(&deps.iii, &key, timeout)
        .await?
        .is_some_and(|record| {
            record.person && record.session_id == session_id && record.entry_id == entry_id
        });
    seen.insert(entry_id.to_owned(), person);
    Ok(person)
}

/// The active path of `session_id` after the result entry of `first` (its
/// earliest open card), or the whole path when that entry left it (an
/// earlier message edited): one read for every open card of the session.
async fn rows_after(
    deps: &Deps,
    session_id: &str,
    first: &Entry,
) -> Result<Vec<crate::clients::session::LoadedEntry>, HarnessError> {
    let session = deps.session().await;
    let anchor = crate::ids::function_result_entry_id(&first.turn_id, &first.question_id);
    match session.messages_after(session_id, &anchor, false).await? {
        Some(after) => Ok(after),
        None => session.messages(session_id, false).await,
    }
}

/// What one pass of [`heal_answered`] did: the cards it settled, and the
/// sessions it could not check through (each logged), to try again.
#[derive(Debug, Default)]
pub struct HealPass {
    pub settled: usize,
    pub failed: std::collections::BTreeSet<String>,
}

/// Settle the open cards of the iii model that were answered while nothing
/// settled them: a harness from before a message settled the cards it
/// answers left them open, and in the Needs-you index, for good; a settle
/// cut short by a restart leaves one too. A card closes when the console's
/// `harness::ask::settle` record names it (answered or dismissed), or when a
/// message after it answers it: one stamped as a person's
/// ([`stamped_by_person`]), or one sent before stamps began whose text is
/// the card's own formatted answer ([`is_formatted_answer`]), the way the
/// apps answer a card. `only` limits the pass to some sessions. A session
/// that cannot be read is logged and skipped; the others still settle.
pub async fn heal_answered(
    deps: &Deps,
    only: Option<&std::collections::BTreeSet<String>>,
) -> Result<HealPass, HarnessError> {
    let since = person_stamps_since(deps).await?;
    let mut sessions: std::collections::BTreeMap<String, Vec<Entry>> = Default::default();
    for entry in all(deps).await? {
        if answered_by_next_message(&entry)
            && only.is_none_or(|only| only.contains(&entry.session_id))
        {
            sessions
                .entry(entry.session_id.clone())
                .or_default()
                .push(entry);
        }
    }
    sessions.retain(|_, cards| cards.iter().any(Entry::is_open));
    let mut pass = HealPass::default();
    for (session_id, cards) in sessions {
        let (settled, failed) = heal_session(deps, &session_id, cards, since).await;
        pass.settled += settled;
        if let Some(error) = failed {
            tracing::warn!(session_id, %error, "could not check whether the open cards of a session were answered");
            pass.failed.insert(session_id);
        }
    }
    Ok(pass)
}

/// [`heal_answered`] for the open ones of one session's cards: the cards it
/// settled, and the first error, after trying every card it could. `since`: when
/// person stamps began ([`person_stamps_since`]).
async fn heal_session(
    deps: &Deps,
    session_id: &str,
    cards: Vec<Entry>,
    since: i64,
) -> (usize, Option<HarnessError>) {
    let mut settled = 0;
    let mut failed = None;
    let records = match crate::ask_settlement::list(deps, session_id).await {
        Ok(records) => records,
        Err(error) => return (0, Some(error)),
    };
    let mut left = Vec::new();
    for card in cards.iter().filter(|card| card.is_open()) {
        let Some(record) = records.iter().find(|r| r.question_id == card.question_id) else {
            left.push(card);
            continue;
        };
        let settle = LegacySettle {
            session_id: session_id.to_owned(),
            question_id: card.question_id.clone(),
            outcome: record.outcome,
            turn_id: Some(card.turn_id.clone()),
            attempt: 1,
        };
        match settle.run(deps).await {
            Ok(closed) => settled += usize::from(closed.is_some()),
            Err(error) => {
                failed.get_or_insert(error);
            }
        }
    }
    left.sort_by_key(|card| card.asked_at);
    let Some(first) = left.first() else {
        return (settled, failed);
    };
    let rows = match rows_after(deps, session_id, first).await {
        Ok(rows) => rows,
        Err(error) => return (settled, failed.or(Some(error))),
    };
    // The message a card was answered with keeps its header lines, so it is held
    // against the closed cards too. By no time stamp: a message's own can be a
    // client's, or that of an edit. Only a dismissed card, which no message
    // answered, has to have been open then: one that fitted two cards alike
    // stays without an answer when one of them is dismissed afterwards.
    // One that closed without a message before `asked` was put is out of it.
    let told_at = |asked: &Entry, sent_at: i64| -> Vec<&Entry> {
        cards
            .iter()
            .filter(|card| {
                !closed_without_message(card)
                    || card.settled_at.is_none_or(|at| at >= asked.asked_at)
            })
            .filter(|card| {
                let dismissed = records.iter().find(|r| {
                    r.question_id == card.question_id
                        && r.outcome == crate::ask_settlement::AskOutcome::Dismissed
                });
                match dismissed {
                    Some(record) => card.asked_at < sent_at && record.settled_at >= sent_at,
                    None => card.outcome != Some(Outcome::Dismissed) || was_open(card, sent_at),
                }
            })
            .collect()
    };
    let mut seen = std::collections::HashMap::new();
    for card in &left {
        let anchor = crate::ids::function_result_entry_id(&card.turn_id, &card.question_id);
        let after = rows
            .iter()
            .position(|row| row.entry_id == anchor)
            .map_or(0, |at| at + 1);
        let mut answer = None;
        for row in &rows[after..] {
            let Some((text, sent_at)) = message_after(row, card.asked_at) else {
                continue;
            };
            if !message_answers(&told_at(card, sent_at), card, &text) {
                continue;
            }
            // Only a message from before stamps can go unstamped.
            let answers = if sent_at < since && is_formatted_answer(card, &text) {
                Ok(true)
            } else {
                stamped_by_person(deps, session_id, &row.entry_id, &mut seen).await
            };
            match answers {
                Ok(true) => {
                    answer = Some(Ok(text));
                    break;
                }
                Ok(false) => {}
                Err(error) => {
                    answer = Some(Err(error));
                    break;
                }
            }
        }
        let closed = match answer {
            None => continue,
            Some(Err(error)) => Err(error),
            Some(Ok(text)) => {
                close_quietly(deps, session_id, &card.question_id, |current| {
                    (current.is_open()
                        && answered_by_next_message(current)
                        && current.asked_at == card.asked_at)
                        .then(|| closed_by_message(current, &text))
                })
                .await
            }
        };
        match closed {
            Ok(closed) => settled += usize::from(closed.is_some()),
            Err(error) => {
                tracing::warn!(session_id, question_id = %card.question_id, %error, "could not settle an answered card");
                failed.get_or_insert(error);
            }
        }
    }
    if settled > 0 {
        release_when_free(deps, session_id, None).await;
    }
    (settled, failed)
}

/// How many times the boot heal ([`heal_answered`]) is tried, 1 s apart
/// doubling to 60 s, before it waits for the next boot.
const HEAL_ATTEMPTS: u32 = 10;

/// [`heal_answered`] after boot, in the background: tried again, for the
/// sessions it could not check through, while the store or a transcript
/// cannot be read.
pub async fn heal_answered_at_boot(deps: &Deps) {
    let mut wait = RELAY_RETRY_FIRST;
    let mut only = None;
    for attempt in 1..=HEAL_ATTEMPTS {
        match heal_answered(deps, only.as_ref()).await {
            Ok(pass) => {
                if pass.settled > 0 {
                    tracing::info!(
                        settled = pass.settled,
                        "settled open cards that had been answered"
                    );
                }
                if pass.failed.is_empty() {
                    return;
                }
                only = Some(pass.failed);
            }
            Err(error) => {
                tracing::warn!(attempt, %error, "could not list the open cards");
            }
        }
        if attempt < HEAL_ATTEMPTS {
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(RELAY_RETRY_MAX);
        }
    }
    tracing::warn!(
        sessions = only.as_ref().map(|only| only.len()),
        "could not check every open card; giving up until the next boot"
    );
}

pub async fn list(deps: &Deps, req: ListRequest) -> Result<ListResponse, HarnessError> {
    let limit = req.limit.unwrap_or(100);
    if !(1..=200).contains(&limit) {
        return Err(invalid("limit must be 1-200"));
    }
    let mut entries: Vec<_> = all(deps)
        .await?
        .into_iter()
        .filter(|entry| {
            req.session_id
                .as_ref()
                .is_none_or(|s| *s == entry.session_id)
                && req.state.is_none_or(|state| state == entry.state)
                && req
                    .cursor
                    .as_ref()
                    .is_none_or(|cursor| entry.key() > *cursor)
        })
        .collect();
    entries.sort_by_key(Entry::key);
    let more = entries.len() > limit;
    entries.truncate(limit);
    let cursor = more.then(|| entries.last().unwrap().key());
    let entries = entries
        .into_iter()
        .map(|entry| entry.without_image_data().without_references())
        .collect();
    Ok(ListResponse { entries, cursor })
}

pub async fn open_count(deps: &Deps, session_id: &str) -> Result<usize, HarnessError> {
    Ok(all(deps)
        .await?
        .iter()
        // An answer being delivered still holds the session: board dispatch
        // must not park a card between the reservation and the delivery.
        .filter(|entry| {
            // Nor does a card the person opened: no agent waits for it.
            let open = entry.is_open() && !secret::is_users_own(entry);
            entry.session_id == session_id && (open || entry.state == AskState::Answering)
        })
        .count())
}

/// Whether any card of the session is open or being answered, also one that no
/// agent waits for ([`open_count`]): its answer would go to whoever runs the
/// chat then.
pub(crate) async fn any_open(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    Ok(all(deps).await?.iter().any(|entry| {
        entry.session_id == session_id && (entry.is_open() || entry.state == AskState::Answering)
    }))
}

/// Whether a card the worker of `namespace` opened in the session waits for
/// the person (or its answer is on its way to that worker).
pub(crate) async fn waits_on_worker(
    deps: &Deps,
    session_id: &str,
    namespace: &str,
) -> Result<bool, HarnessError> {
    Ok(all(deps).await?.iter().any(|entry| {
        entry.session_id == session_id
            && entry.deliver_to.as_deref() == Some(namespace)
            && (entry.is_open() || entry.state == AskState::Answering)
    }))
}

/// The person's answer to each settled card of the session, by question id.
pub async fn answer_texts(
    deps: &Deps,
    session_id: &str,
) -> Result<std::collections::HashMap<String, String>, HarnessError> {
    Ok(all(deps)
        .await?
        .into_iter()
        // An undelivered reservation and a block-expiry notice carry text that
        // is not an answer.
        .filter(|entry| {
            entry.session_id == session_id
                && entry.state != AskState::Answering
                && matches!(
                    entry.outcome,
                    Some(Outcome::Answered | Outcome::Dismissed | Outcome::ExpiredDefault)
                )
        })
        .filter_map(|entry| Some((entry.question_id, entry.answer_text?)))
        .collect())
}

pub async fn purge(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    for entry in all(deps)
        .await?
        .into_iter()
        .filter(|entry| entry.session_id == session_id)
    {
        deps.ask_timers
            .cancel(&format!("ask-expiry:{}", entry.key()));
        deps.ask_timers
            .cancel(&format!("ask-retry:{}", entry.key()));
        deps.ask_timers.cancel(&relay_watch_id(&entry));
        // Its value for one use belongs to the chat, answered or not.
        secret::forget(deps, &entry);
        // Retry a racing reserve/close so session deletion never leaves a row.
        loop {
            let value = crate::state::state_get(
                &deps.iii,
                SCOPE,
                &entry.key(),
                deps.cfg().await.session_timeout_ms,
            )
            .await?;
            if value.is_null() {
                break;
            }
            let current = Entry::from_row(value.clone())
                .map_err(|error| HarnessError::State(format!("ask entry: {error}")))?;
            if current.is_open() || current.state == AskState::Answering {
                let mut settled = Entry {
                    state: match current.outcome {
                        Some(Outcome::Dismissed) => AskState::Dismissed,
                        None | Some(Outcome::Withdrawn) => AskState::Withdrawn,
                        Some(_) => AskState::Answered,
                    },
                    outcome: Some(match current.outcome {
                        None | Some(Outcome::Withdrawn) => Outcome::Withdrawn,
                        Some(_) => Outcome::NotDelivered,
                    }),
                    settled_at: Some(AgentMessage::now_ms()),
                    ..current.clone()
                }
                .pared();
                if current.outcome.is_none() {
                    settled.answers = None;
                    settled.answer_text = None;
                    settled.by = None;
                }
                if cas(deps, Some(&current), &settled).await? {
                    self::settled(deps, &settled).await;
                    crate::needs_you::note_ask(deps, &settled.session_id, &settled.question_id)
                        .await;
                }
                continue;
            }
            if crate::state::cas_value(
                &deps.iii,
                SCOPE,
                &entry.key(),
                Some(value),
                Value::Null,
                deps.cfg().await.session_timeout_ms,
            )
            .await?
            .is_none()
            {
                // A failed relay's item goes with its entry.
                crate::needs_you::note_ask(deps, &entry.session_id, &entry.question_id).await;
                break;
            }
        }
    }
    Ok(())
}

fn expiry_reservation(entry: &Entry) -> Result<Entry, HarnessError> {
    let minutes = entry
        .expires_in_min
        .ok_or_else(|| invalid("ask has no expiry"))?;
    match &entry.on_expiry {
        AskExpiry::Answer { answer } => {
            let mut next = reserve(
                entry,
                AnswerRequest {
                    session_id: entry.session_id.clone(),
                    question_id: entry.question_id.clone(),
                    answers: Some(vec![Answer {
                        header: entry.questions[0].header.clone(),
                        choice: Some(answer.clone()),
                        choices: None,
                        other: None,
                        skipped: None,
                        attachments: Vec::new(),
                    }]),
                    dismissed: false,
                    secret: None,
                    by: AnswerBy {
                        channel: Channel::Expiry,
                        user: None,
                    },
                    turn_id: None,
                },
            )?;
            next.outcome = Some(Outcome::ExpiredDefault);
            next.answer_text.as_mut().unwrap().push_str(&format!(
                " (no answer within {minutes} min; default applied)"
            ));
            Ok(next)
        }
        AskExpiry::Block(_) => Ok(Entry {
            state: AskState::Answering,
            outcome: None,
            by: Some(AnswerBy {
                channel: Channel::Expiry,
                user: None,
            }),
            answer_text: Some(format!(
                "No answer within {minutes} min to: {}. Do not decide it yourself. If you cannot go on without it, finish blocked; the answer will arrive as a message.",
                entry
                    .questions
                    .iter()
                    .map(|q| q.header.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            ..entry.clone()
        }),
    }
}

async fn expire(deps: &Deps, session: &str, question: &str, due: i64) -> Result<(), HarnessError> {
    let entry = get(deps, session, question).await?;
    if entry.state != AskState::Open || entry.expires_at.is_none_or(|at| at > due) {
        return Ok(());
    }
    let closed = if entry.secret.is_some() {
        secret::timed_out(&entry)
    } else {
        expiry_reservation(&entry)?
    };
    let next = Entry {
        answered_at: Some(deps.cancels.tick(None)),
        ..closed
    };
    if cas(deps, Some(&entry), &next).await? {
        secret::let_go(deps, &next);
        deliver_once(deps, next).await?;
    }
    Ok(())
}

fn retry(deps: &Deps, entry: &Entry, delay_secs: u64) {
    let key = format!("ask-retry:{}", entry.key());
    if deps.ask_timers.is_armed(&key) {
        return;
    }
    let worker = deps.clone();
    let entry = entry.clone();
    deps.ask_timers.arm(
        key,
        AgentMessage::now_ms() + (delay_secs * 1_000) as i64,
        async move {
            let current = match get(&worker, &entry.session_id, &entry.question_id).await {
                Ok(current) => current,
                Err(HarnessError::InvalidRequest(_)) => return, // purged
                Err(error) => {
                    tracing::warn!(%error, "ask retry read failed");
                    retry(&worker, &entry, (delay_secs * 2).min(60));
                    return;
                }
            };
            let result = if current.state == AskState::Answering {
                deliver_once(&worker, current).await.map(|_| ())
            } else if current.state == AskState::Open
                && let Some(due) = current.expires_at
            {
                expire(&worker, &current.session_id, &current.question_id, due).await
            } else {
                return;
            };
            match result {
                Ok(()) => return,
                Err(error) => tracing::warn!(%error, "ask delivery retry failed"),
            }
            // ponytail: retries live in-process, capped at 60s with no attempt limit;
            // boot recovery arms them again; use a durable scheduler for worker downtime.
            retry(&worker, &entry, (delay_secs * 2).min(60));
        },
    );
}

fn arm(deps: &Deps, entry: &Entry) {
    if entry.state != AskState::Open {
        return;
    }
    let Some(due) = entry.expires_at else {
        return;
    };
    if deps
        .ask_timers
        .is_armed(&format!("ask-expiry:{}", entry.key()))
    {
        return;
    }
    // ponytail: in-process deadlines, armed again from state at boot; use a
    // durable scheduler if expiry must run while every harness is down.
    let worker = deps.clone();
    let entry = entry.clone();
    deps.ask_timers
        .arm(format!("ask-expiry:{}", entry.key()), due, async move {
            if let Err(error) = expire(&worker, &entry.session_id, &entry.question_id, due).await {
                tracing::warn!(%error, "ask expiry failed; retrying");
                retry(&worker, &entry, 1);
            }
        });
}

pub async fn recover(deps: &Deps) -> Result<(), HarnessError> {
    for entry in all(deps).await? {
        if !deps.session().await.exists(&entry.session_id).await? {
            purge(deps, &entry.session_id).await?;
        } else {
            // Only a card with a relay can have a watch; a relay state
            // written since this read sets its own.
            // A failed read must not stop recovery (nor the boot): the
            // watch is set again later, from the card as it is then.
            if entry.relay.is_some()
                && let Err(error) = rewatch_relay(deps, &entry).await
            {
                tracing::warn!(%error, "ask recovery could not read a relay's card; watching it later");
                rewatch_later(deps, &entry, RELAY_REWATCH_FIRST);
            }
            secret::recover(deps, &entry).await;
            if entry.state == AskState::Answering {
                if let Err(error) = deliver(deps, entry).await {
                    tracing::warn!(%error, "ask recovery delivery failed; retry armed");
                }
            } else {
                arm(deps, &entry);
                if parent::asks_parent(&entry) {
                    parent::tell_parent_later(deps, &entry);
                } else if entry.is_open() && entry.parent_session_id.is_some() {
                    parent::show_waiting_later(deps, &entry.session_id);
                }
            }
        }
    }
    release_ended_children(deps).await
}

/// A restart between the close of a sub-agent's question, however it closed,
/// and the end it allows: end it now. [`release_awaiting`] leaves every other
/// turn alone.
async fn release_ended_children(deps: &Deps) -> Result<(), HarnessError> {
    let sessions: std::collections::BTreeSet<String> = all(deps)
        .await?
        .into_iter()
        .filter(|entry| {
            entry.parent_session_id.is_some()
                && !matches!(entry.state, AskState::Open | AskState::Answering)
        })
        .map(|entry| entry.session_id)
        .collect();
    for session_id in sessions {
        if let Err(error) = release_awaiting(deps, &session_id, None).await {
            tracing::warn!(%session_id, %error, "could not end a sub-agent whose question is closed");
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
