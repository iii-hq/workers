//! The card of `harness::ask::secret`: opened by the turn loop, answered by a
//! client that has already given the value to the `secrets` worker, closed by
//! a stop, an archive, a deletion, a withdrawal or its deadline.
//!
//! No value passes here. The harness asks the `secrets` worker what is saved
//! under the card's `request_id` instead of believing the client, and tells it
//! to forget that id when the card closes without an answer.

use std::collections::BTreeMap;
use std::time::Duration;

use super::*;
use crate::ask_secret::failed_call::{self, FailedCallRequest};
use crate::ask_secret::{
    CLOSED_TEXT, DECLINED_TEXT, NO_PERSON_MESSAGE, NO_SHELL_MESSAGE, ONCE_PREFIX, ONE_OPEN_MESSAGE,
    SecretCall, SecretCard, SecretCardRequest, SecretCardResponse, SecretRequest, SecretResponse,
    SecretTitle, TIMED_OUT_TEXT, UNAVAILABLE_MESSAGE, USERS_CARD_MESSAGE,
};
use crate::clients::session::{SessionClient, StoredSession};
use crate::functions::harnesses::{III, session_harness};
use crate::types::turn::TurnRecord;

const ONCE_STATUS_ID: &str = "secrets::once::status";
const ONCE_FORGET_ID: &str = "secrets::once::forget";
const SHELL_EXEC_ID: &str = "shell::exec";
/// How long another worker may take to answer.
const WORKER_TIMEOUT_MS: u64 = 5_000;
/// The longest a value for one use may live there (`expires_in_s`).
const ONCE_MAX_MS: i64 = 24 * 60 * 60 * 1_000;

/// What a client without this card shows in its place.
const ELSEWHERE_TEXT: &str = "Open this chat in the console to enter it.";

/// Open the card of `record`'s call `question_id`, or say why not. A call that
/// is run again keeps the card it has.
pub(crate) async fn open(
    deps: &Deps,
    record: &TurnRecord,
    question_id: &str,
    req: SecretRequest,
) -> Result<Result<Entry, String>, HarnessError> {
    let session_id = record.session_id.as_str();
    if let Some(kept) = find(deps, session_id, question_id).await? {
        arm(deps, &kept);
        return Ok(Ok(kept));
    }
    let _one = one_at_a_time(deps, session_id).await;
    let opened = open_new(deps, session_id, &record.turn_id, question_id, req, None).await?;
    Ok(opened.map_err(|why| why.to_agent().into()))
}

/// A chat has one open card: whoever opens one looks and stores in one go.
async fn one_at_a_time(deps: &Deps, session_id: &str) -> crate::locks::LockGuard {
    deps.locks.guard(&format!("secret-card:{session_id}")).await
}

/// Why a chat gets no card now.
#[derive(Debug, Clone, Copy)]
enum Refused {
    NoPerson,
    OneOpen,
    /// The open one is the person's own.
    UsersOpen,
    NoShell,
    NoSecrets,
}

impl Refused {
    fn to_agent(self) -> &'static str {
        match self {
            Self::NoPerson => NO_PERSON_MESSAGE,
            Self::OneOpen => ONE_OPEN_MESSAGE,
            Self::UsersOpen => USERS_CARD_MESSAGE,
            Self::NoShell => NO_SHELL_MESSAGE,
            Self::NoSecrets => UNAVAILABLE_MESSAGE,
        }
    }

    fn to_person(self) -> &'static str {
        match self {
            Self::NoPerson => {
                "This chat can't take a secret: it's a sub-agent's, a side chat or an automation's."
            }
            Self::OneOpen | Self::UsersOpen => {
                "Another card for a secret is open in this chat. Answer or close it first."
            }
            Self::NoShell => "No worker here runs commands with a secret.",
            Self::NoSecrets => "The secrets worker isn't running, or is too old for this.",
        }
    }
}

/// `harness::ask::secret-for`: the person opens the card for a command that
/// failed for want of a credential. A card of that call that is open already is
/// the answer; one that closed is not, so each click can open one again.
pub async fn open_for(deps: &Deps, req: FailedCallRequest) -> Result<SecretResponse, HarnessError> {
    let session_id = req.session_id.as_str();
    let session = deps.session().await;
    let stored = session.stored(session_id).await?;
    let stored = stored.ok_or_else(|| invalid("this chat does not exist"))?;
    if !runs_iii(&stored) {
        return Err(no_card(OTHER_AGENT));
    }
    if is_archived(&stored.metadata) {
        return Err(no_card("This chat is archived. Bring it back first."));
    }
    let path = session.messages(session_id, false).await?;
    let (turn_id, request) =
        failed_call::request_for(&path, &req.function_call_id).map_err(no_card)?;
    // Only from here: a long chat takes a while to read.
    let _one = one_at_a_time(deps, session_id).await;
    let of_call = |entry: &Entry| {
        entry.session_id == session_id
            && entry.turn_id == turn_id
            && entry
                .secret
                .as_ref()
                .is_some_and(|card| card.for_call.as_deref() == Some(req.function_call_id.as_str()))
    };
    let entries = all(deps).await?;
    let before: Vec<&Entry> = entries.iter().filter(|entry| of_call(entry)).collect();
    if let Some(kept) = before.iter().find(|entry| entry.is_open()) {
        arm(deps, kept);
        // Its row may have been lost to a restart.
        put_row(&session, kept).await?;
        return shown((*kept).clone());
    }
    let question_id = format!(
        "secret_for_{turn_id}_{}_{}",
        req.function_call_id,
        before.len() + 1
    );
    let call = Some(req.function_call_id.clone());
    let entry = open_new(deps, session_id, &turn_id, &question_id, request, call)
        .await?
        .map_err(|why| no_card(why.to_person()))?;
    put_row(&session, &entry).await?;
    shown(entry)
}

/// The reference is for iii's own agent: another one that runs the chat now could
/// do nothing with it.
const OTHER_AGENT: &str =
    "Another agent runs this chat now, and it can't use a secret entered here.";

fn runs_iii(stored: &StoredSession) -> bool {
    session_harness(stored.harness.as_deref(), Some(&stored.metadata)) == III
}

/// Why the person gets no card, in words for them.
fn no_card(why: impl Into<String>) -> HarnessError {
    HarnessError::rejected("ask.no_secret_card", why, json!({}))
}

/// The row of `entry`'s card in the chat. It says which card stands there and
/// nothing else. Written again, it stays one row.
async fn put_row(session: &SessionClient, entry: &Entry) -> Result<(), HarnessError> {
    let row = json!({ "session_id": entry.session_id, "question_id": entry.question_id });
    let row_id = crate::ids::secret_card_entry_id(&entry.question_id);
    session
        .append_custom(&entry.session_id, SECRET_CARD_ENTRY, row, &row_id, None)
        .await
}

fn shown(entry: Entry) -> Result<SecretResponse, HarnessError> {
    details(entry).ok_or_else(|| invalid("this question does not ask for a secret"))
}

/// Whether the person opened `entry`'s card themselves. No turn ended on it and
/// no agent waits for it.
pub(super) fn is_users_own(entry: &Entry) -> bool {
    let card = entry.secret.as_ref();
    card.is_some_and(|card| card.for_call.is_some())
}

/// Whether `entry` closes without a word to the agent: a card the person opened
/// and saved nothing on.
pub(super) fn ends_unsaid(entry: &Entry) -> bool {
    is_users_own(entry) && entry.outcome != Some(Outcome::Answered)
}

/// Store and show a new card, for the agent or for the failed call `for_call`.
async fn open_new(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    question_id: &str,
    req: SecretRequest,
    for_call: Option<String>,
) -> Result<Result<Entry, Refused>, HarnessError> {
    if !has_person(deps, session_id).await? {
        return Ok(Err(Refused::NoPerson));
    }
    let waiting = |entry: &Entry| {
        entry.session_id == session_id
            && entry.secret.is_some()
            && (entry.is_open() || entry.state == AskState::Answering)
    };
    if let Some(open) = all(deps).await?.iter().find(|entry| waiting(entry)) {
        let whose = if is_users_own(open) {
            Refused::UsersOpen
        } else {
            Refused::OneOpen
        };
        return Ok(Err(whose));
    }
    let Some(reader) = shell_worker(deps).await else {
        return Ok(Err(Refused::NoShell));
    };
    let request_id = uuid::Uuid::new_v4().simple().to_string();
    if !takes_values(deps, &request_id).await {
        return Ok(Err(Refused::NoSecrets));
    }
    let ask = AskRequest {
        questions: vec![AskQuestion {
            header: req.label.clone(),
            question: format!("{ELSEWHERE_TEXT} {}", req.reason),
            multi_select: false,
            // A client that does not know the card has nothing to offer.
            options: Vec::new(),
            free_text: false,
        }],
        about: AskAbout {
            class: AskClass::Security,
            ..Default::default()
        },
        expires_in_min: Some(req.timeout_min),
        on_expiry: AskExpiry::default(),
        keep_working: req.keep_working,
        takes_files: false,
    };
    let card = CardObjects::default();
    let asker = Asking {
        session_id,
        turn_id,
        question_id,
        parent_session_id: None,
        waits_on: None,
    };
    let entry = new_entry(deps, asker, &ask, &card, None).await?;
    // Set above, so it is always there.
    let expires_at = entry.expires_at.unwrap_or(entry.asked_at);
    let entry = Entry {
        takes_files: false,
        secret: Some(SecretCard {
            for_call,
            ..req.into_card(request_id, reader, expires_at)
        }),
        ..entry
    };
    store_new(deps, entry).await.map(Ok)
}

/// The result `details` of an opened card.
pub(crate) fn details(entry: Entry) -> Option<SecretResponse> {
    Some(SecretResponse {
        secret: SecretTitle {
            label: entry.secret?.label,
        },
        status: crate::ask::AskStatus::AwaitingAnswer,
        question_id: entry.question_id,
        session_id: entry.session_id,
        turn_id: entry.turn_id,
        keep_working: entry.keep_working,
    })
}

/// `harness::ask::secret-card`: what the console saves the value of an open
/// card with.
pub async fn card(deps: &Deps, req: SecretCardRequest) -> Result<SecretCardResponse, HarnessError> {
    let entry = get(deps, &req.session_id, &req.question_id).await?;
    let Some(card) = &entry.secret else {
        return Err(invalid("this question does not ask for a secret"));
    };
    check_open(&entry)?;
    let Some(SecretCall {
        request_id,
        command,
    }) = card.call.clone()
    else {
        return Err(HarnessError::State("the card has no command".into()));
    };
    Ok(SecretCardResponse {
        request_id,
        command,
        reader: shell_worker(deps).await,
        expires_at: card.expires_at,
    })
}

/// Whether somebody reads the chat: not a sub-agent's, a side chat, or one
/// that an automation runs.
async fn has_person(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    let Some(session) = deps.session().await.summary(session_id).await? else {
        return Ok(false);
    };
    Ok(session.kind.as_deref() != Some("automation")
        && session.meta_str("parent_session_id").is_none()
        && session.meta_str(crate::side_chat::SIDE_CHAT_OF).is_none())
}

/// Whether the `secrets` worker runs and keeps values for one use: it knows
/// nothing of the new `request_id` yet.
async fn takes_values(deps: &Deps, request_id: &str) -> bool {
    if deps.function_known_absent(ONCE_STATUS_ID).await {
        return false;
    }
    let status = ask_worker(deps, ONCE_STATUS_ID, json!({ "request_id": request_id })).await;
    status.is_some_and(|status| status["state"] == "unknown")
}

/// The worker behind the `shell::exec` an agent's call reaches now, by the name
/// the engine gives its connection; `None` when there is none, it takes no
/// `secret_env`, or the engine does not say.
async fn shell_worker(deps: &Deps) -> Option<String> {
    let namespace = crate::clients::engine::resolve_namespace(SHELL_EXEC_ID, None);
    let query = json!({ "function_ids": [SHELL_EXEC_ID], "namespace": namespace });
    let info = ask_worker(deps, "engine::functions::info", query).await?;
    let shell = info["functions"].as_array()?.first()?;
    if shell["request_schema"]["properties"]["secret_env"].is_null() {
        return None;
    }
    shell["worker_name"].as_str().map(str::to_owned)
}

/// Refuse to withdraw `entry`'s card unless a turn of its own chat does it,
/// which is a call this harness makes itself.
pub(super) async fn check_withdrawal(
    deps: &Deps,
    entry: &Entry,
    call: Option<&iii_sdk::InvocationCtx>,
) -> Result<(), HarnessError> {
    if entry.secret.is_none() {
        return Ok(());
    }
    let stamp = crate::clients::engine::session_stamp(&entry.session_id);
    let caller = call
        // The person's own card is not the agent's to close.
        .filter(|_| !is_users_own(entry))
        .filter(|call| call.activation.is_none() && call.metadata.as_ref() == Some(&stamp))
        .and_then(|call| call.caller.as_ref()?.worker_id.as_deref());
    if let Some(caller) = caller {
        let this = connected_worker(deps, &crate::engine_worker_name()).await?;
        if this.is_some_and(|(id, _)| id == caller) {
            return Ok(());
        }
    }
    Err(refused(
        entry,
        "ask.secret_not_withdrawn",
        "A card for a secret cannot be withdrawn from here: it closes by itself when its time is up.",
    ))
}

/// Call another worker; `None` when it does not answer. Its error is not
/// passed on or logged: nobody here can tell what it repeats.
async fn ask_worker(deps: &Deps, function_id: &str, payload: Value) -> Option<Value> {
    let call = deps.iii.call(iii_sdk::protocol::CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(WORKER_TIMEOUT_MS),
    });
    let timeout = Duration::from_millis(WORKER_TIMEOUT_MS);
    let answer = tokio::time::timeout(timeout, call).await.ok()?.ok();
    if answer.is_none() {
        tracing::warn!(function_id, "a call for a secret's card failed");
    }
    answer
}

fn refused(entry: &Entry, code: &str, message: &str) -> HarnessError {
    HarnessError::rejected(
        code,
        message,
        json!({ "session_id": entry.session_id, "question_id": entry.question_id }),
    )
}

/// Refuse unless `entry`'s card still takes its answer.
fn check_open(entry: &Entry) -> Result<(), HarnessError> {
    let timed_out = entry
        .withdraw
        .as_ref()
        .is_some_and(|w| w.reason == Some(WithdrawReason::Expired));
    let over = entry.is_open()
        && entry
            .expires_at
            .is_some_and(|at| at <= AgentMessage::now_ms());
    if timed_out || over {
        return Err(refused(
            entry,
            "ask.secret_timed_out",
            "The time for this secret is up, and nothing was saved.",
        ));
    }
    if !entry.is_open() {
        return Err(entry.already_answered());
    }
    Ok(())
}

/// `entry` with its answer on the way: saved, or declined (`dismissed`).
/// Anything else is refused, and not repeated.
pub(super) async fn reserve(
    deps: &Deps,
    entry: &Entry,
    card: &SecretCard,
    req: AnswerRequest,
) -> Result<Entry, HarnessError> {
    check_caller_channel(&req.by)?;
    check_open(entry)?;
    let (card, outcome, text) = match (&req.secret, &req.answers, req.dismissed) {
        (Some(given), None, false) if given.saved => {
            // The chat may have moved to another agent since the click.
            if is_users_own(entry) {
                let stored = deps.session().await.stored(&entry.session_id).await?;
                if !stored.is_some_and(|stored| runs_iii(&stored)) {
                    return Err(refused(entry, "ask.secret_other_agent", OTHER_AGENT));
                }
            }
            let card = SecretCard {
                refs: saved_refs(deps, entry, card).await?,
                ..card.clone()
            };
            let text = card.saved_text();
            (card, Outcome::Answered, text)
        }
        (None, None, true) => (card.clone(), Outcome::Dismissed, DECLINED_TEXT.into()),
        _ => {
            return Err(refused(
                entry,
                "ask.secret_only",
                "This card takes no answer here: open the chat in the console to enter the secret. \
                 The answer was not used.",
            ));
        }
    };
    Ok(Entry {
        state: AskState::Answering,
        answer_text: Some(text),
        by: Some(req.by),
        outcome: Some(outcome),
        secret: Some(card),
        ..entry.clone()
    })
}

/// The references of what is saved for `card`, as the `secrets` worker gives
/// them.
async fn saved_refs(
    deps: &Deps,
    entry: &Entry,
    card: &SecretCard,
) -> Result<BTreeMap<String, String>, HarnessError> {
    let query = json!({ "request_id": card.call.as_ref().map(|call| &call.request_id) });
    let status = ask_worker(deps, ONCE_STATUS_ID, query).await;
    let status = status.ok_or_else(|| {
        HarnessError::Dependency(
            "the secrets worker did not say whether the secret is saved; try again".into(),
        )
    })?;
    if status["state"] != "saved" {
        return Err(refused(
            entry,
            "ask.secret_not_saved",
            "The secrets worker has nothing saved for this card.",
        ));
    }
    once_refs(card, &status["refs"]).ok_or_else(|| {
        HarnessError::Dependency(
            "the secrets worker's references do not fit the card's fields".into(),
        )
    })
}

/// One reference for each field of `card`, the optional ones aside, and none
/// for anything else.
fn once_refs(card: &SecretCard, refs: &Value) -> Option<BTreeMap<String, String>> {
    let refs: BTreeMap<String, String> = serde_json::from_value(refs.clone()).ok()?;
    let is_once = |reference: &String| {
        reference
            .strip_prefix(ONCE_PREFIX)
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let fits = !refs.is_empty()
        && refs.values().all(is_once)
        && refs
            .keys()
            .all(|name| card.fields.iter().any(|field| field.name == *name))
        && card
            .fields
            .iter()
            .all(|field| field.optional || refs.contains_key(&field.name));
    fits.then_some(refs)
}

/// `entry` closed at its deadline, with what the agent is told on the way.
pub(super) fn timed_out(entry: &Entry) -> Entry {
    Entry {
        state: AskState::Answering,
        by: Some(AnswerBy {
            channel: Channel::Expiry,
            user: None,
        }),
        answer_text: Some(TIMED_OUT_TEXT.into()),
        outcome: Some(Outcome::Withdrawn),
        withdraw: Some(Withdrawal {
            reason: Some(WithdrawReason::Expired),
            detail: None,
        }),
        ..entry.clone()
    }
}

/// The `answer_text` of a card that closes without telling the agent; `None`
/// for a question.
pub(super) fn closed_text(entry: &Entry) -> Option<String> {
    entry.secret.as_ref().map(|_| CLOSED_TEXT.into())
}

/// A card that closes unanswered lets go of what is saved under it: also when
/// nothing seems to be saved, since a client may still be saving, and an id that
/// is forgotten takes nothing any more. Done as soon as it takes no answer, not
/// only once the agent has been told, and harmless twice.
pub(super) fn let_go(deps: &Deps, entry: &Entry) {
    if entry.outcome != Some(Outcome::Answered) {
        forget(deps, entry);
    }
}

/// Tell the `secrets` worker to forget what `entry`'s card was saved under, in
/// the background, again until it answers (1 s apart doubling to 60 s,
/// [`SETTLE_ATTEMPTS`] tries).
pub(super) fn forget(deps: &Deps, entry: &Entry) {
    let card = entry.secret.as_ref();
    if let Some(call) = card.and_then(|card| card.call.as_ref()) {
        forget_after(deps, call.request_id.clone(), Duration::ZERO, 1);
    }
}

fn forget_after(deps: &Deps, request_id: String, wait: Duration, attempt: u32) {
    let worker = deps.clone();
    let at_ms = AgentMessage::now_ms().saturating_add(wait.as_millis() as i64);
    let timer = format!("ask-secret-forget:{request_id}");
    deps.ask_timers.arm(timer, at_ms, async move {
        let query = json!({ "request_id": request_id });
        if ask_worker(&worker, ONCE_FORGET_ID, query).await.is_some() {
            return;
        }
        if attempt >= SETTLE_ATTEMPTS {
            tracing::warn!(
                attempt,
                "the secrets worker did not forget a closed card's value; it expires there"
            );
            return;
        }
        let wait = (wait * 2).clamp(RELAY_RETRY_FIRST, RELAY_RETRY_MAX);
        forget_after(&worker, request_id, wait, attempt + 1);
    });
}

/// Why the cards of a chat close with nobody answering them.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Closing {
    /// The chat was stopped at `asked_at`: a turn the person began since, and
    /// its card, go on. A value whose answer was given before and has not
    /// reached the agent goes too, so that no later delivery hands over one that
    /// still works. Only a restart before `secrets` has heard of it leaves it.
    Stopped { asked_at: i64 },
    /// The harness heard at `heard_at` that the chat was archived: what it saved
    /// for one use goes too. A card asked since, in a chat that was brought
    /// back, stays.
    Archived { heard_at: i64 },
}

/// Close the open secret cards of `session_id`, in the background: the caller
/// waits for nothing. Tried again a few times; the deadline closes what is
/// left.
pub(crate) fn close_later(deps: &Deps, session_id: &str, why: Closing) {
    const RETRY_DELAYS_S: [u64; 4] = [1, 2, 4, 8];
    let (deps, session_id) = (deps.clone(), session_id.to_owned());
    tokio::spawn(async move {
        for delay in RETRY_DELAYS_S {
            let Err(error) = close(&deps, &session_id, why).await else {
                return;
            };
            tracing::warn!(%session_id, %error, "could not close a chat's secret cards; trying again");
            tokio::time::sleep(Duration::from_secs(delay)).await;
        }
        if let Err(error) = close(&deps, &session_id, why).await {
            tracing::warn!(%session_id, %error, "a chat's secret cards are left to their deadline");
        }
    });
}

pub(super) async fn close(deps: &Deps, session_id: &str, why: Closing) -> Result<(), HarnessError> {
    let mut cards = all(deps).await?;
    cards.retain(|entry| {
        entry.session_id == session_id
            && entry.secret.is_some()
            && match why {
                Closing::Stopped { .. } => true,
                Closing::Archived { heard_at } => entry.asked_at <= heard_at,
            }
    });
    if cards.is_empty() {
        return Ok(());
    }
    let goes_on = match why {
        Closing::Stopped { asked_at } => {
            let timeout = deps.cfg().await.session_timeout_ms;
            crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout)
                .await?
                .filter(|turn| turn.began_after(asked_at))
                .map(|turn| turn.turn_id)
        }
        Closing::Archived { .. } => None,
    };
    let withdraw = match why {
        Closing::Stopped { .. } => Withdrawal {
            reason: Some(WithdrawReason::TurnStopped),
            detail: None,
        },
        Closing::Archived { .. } => Withdrawal {
            reason: Some(WithdrawReason::Other),
            detail: Some("archived".into()),
        },
    };
    let given_before = |card: &Entry| match why {
        Closing::Stopped { asked_at } => {
            card.state == AskState::Answering && card.answered_at.is_none_or(|at| at <= asked_at)
        }
        Closing::Archived { .. } => false,
    };
    let mut closed = false;
    for card in &cards {
        if matches!(why, Closing::Archived { .. }) || given_before(card) {
            forget(deps, card);
        }
        let close = |current: &Entry| {
            // Again, of the card as it is now: its answer may have been given
            // before the stop and reserved since it was read.
            if given_before(current) {
                forget(deps, current);
            }
            // The person's own card belongs to no turn: one opened since goes on.
            let opened_since = match why {
                Closing::Stopped { asked_at } => {
                    is_users_own(current) && current.asked_at > asked_at
                }
                Closing::Archived { .. } => false,
            };
            (current.is_open() && !opened_since && goes_on.as_ref() != Some(&current.turn_id))
                .then(|| withdrawn(current, Some(withdraw.clone())))
        };
        closed |= close_quietly(deps, session_id, &card.question_id, close)
            .await?
            .is_some();
    }
    if closed {
        release_when_free(deps, session_id, None).await;
    }
    Ok(())
}

/// After a restart: a card whose chat was archived meanwhile closes, and what it
/// saved goes, answered or not. One that closed lately, or whose end the agent
/// has not been told yet, lets go of its value again, which the restart may have
/// cut short.
pub(super) async fn recover(deps: &Deps, entry: &Entry) {
    if entry.secret.is_none() {
        return;
    }
    if !entry.is_open() {
        let day_ago = AgentMessage::now_ms() - ONCE_MAX_MS;
        if entry.settled_at.is_some_and(|at| at <= day_ago) {
            return;
        }
        let_go(deps, entry);
        if entry.outcome != Some(Outcome::Answered) {
            return;
        }
    }
    match deps.session().await.metadata_of(&entry.session_id).await {
        Ok(Some(metadata)) if is_archived(&metadata) => {
            let heard_at = AgentMessage::now_ms();
            close_later(deps, &entry.session_id, Closing::Archived { heard_at });
        }
        Ok(_) => {}
        Err(error) => {
            tracing::warn!(session_id = %entry.session_id, %error, "could not read whether a chat with a secret card is archived");
        }
    }
}

pub(crate) fn is_archived(metadata: &serde_json::Map<String, Value>) -> bool {
    metadata.get("archived_at").is_some_and(Value::is_number)
}
