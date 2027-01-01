//! A handover that counts with the next message (`harness::switch` with
//! `when: "next_message"`).
//!
//! A pick is checked as a switch is, and then only stored: the agent that has
//! the chat is not let go. What the person picked is kept in the harness's own
//! state ([`SCOPE`]), and the chat's metadata shows it to every client
//! (`session::on-meta-updated`). It counts while both say the same. The person's
//! next message hands the chat over and goes to the picked agent, both under
//! one hold of the chat's lock ([`send`]). Everything else that reaches the
//! chat meanwhile goes to the agent that has it.
//!
//! Two locks. [`Deps::picks`] is held by whatever may change a pick or move the
//! chat, from its first read on, so a message sent right after a pick waits for
//! it. The chat's own lock is taken after it, and only for the checks and the
//! move: a slow agent worker never holds up a running turn's reports or Stop.
//!
//! What is on disk decides after a stop at any point. Until `session::set-harness`
//! the chat is with its old agent, the pick stands and the message was written
//! nowhere: the client has no answer and sends it again. That one write moves
//! the chat and takes the pick out of its metadata, so from then on the same
//! message finds no pick and goes to the new agent, with the model the chat got
//! ([`fitted`]). Its entry id comes from its idempotency key, and the turn that
//! took it is found by it, so it is there once.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::ext_turn;
use super::handover_rights::{NeedsYes, Rights};
use super::harnesses::{III, ModelRow, Route, models, resolve_route, session_harness};
use super::send::{SendRequest, SendResponse};
use super::stop::StopRequest;
use super::switch::{self, SwitchRequest, SwitchResponse, Target, Yes, target_error};
use super::switch_iii;
use crate::clients::session::{MetaPatch, StoredSession};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;
use crate::types::model::ThinkingLevel;
use crate::types::turn::{FS_SCOPE_KEY, FS_SCOPE_ROOT_KEY, IdemRecord};

/// The harness's own record of each chat's pick, by session id.
pub const SCOPE: &str = "harness_pending_handover";
/// The session metadata key that shows the pick. session-manager drops it from
/// a copy of the chat and from a chat that is archived.
pub const PENDING_KEY: &str = "pending_handover";

/// The harness a person picked for a chat's next message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PendingHandover {
    pub harness: String,
    /// The harness's name, for a person.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_options: Option<Value>,
    /// Epoch milliseconds.
    pub picked_at: i64,
    /// What the handover changes about what the chat asks before it acts, in a
    /// sentence for the person; absent when nothing changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<String>,
    /// The person has to say yes first: a message is refused until the pick was
    /// made once more with `confirmed` as this `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_yes: Option<NeedsYes>,
}

/// The row in [`SCOPE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Row {
    pick: PendingHandover,
    /// The chat moves although its old agent's worker is gone. Only here: it is
    /// the person's yes to a loss.
    #[serde(default)]
    anyway: bool,
    /// The question the person said yes to, by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    yes: Option<String>,
}

/// How much of a chat goes along to its next agent, counted as
/// `harness::handoff::render` does it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EarlierCount {
    pub messages: usize,
    pub calls: usize,
    /// Items left out for size.
    pub left_out: usize,
}

impl Row {
    /// The pick that counts: `row` holds it and the chat's metadata shows the
    /// same. One for the harness the chat runs in is over.
    fn counting(row: &Value, chat: &StoredSession) -> Option<Self> {
        let shown = PendingHandover::deserialize(chat.metadata.get(PENDING_KEY)?).ok()?;
        let row = Self::deserialize(row).ok()?;
        (row.pick == shown && shown.harness != runs_in(chat)).then_some(row)
    }

    /// The row of `pick` in a chat that asks as `rights` say. A `yes` counts
    /// only for the question there is.
    fn judged(
        mut pick: PendingHandover,
        anyway: bool,
        rights: Option<&Rights>,
        yes: Option<&str>,
    ) -> Self {
        let question = rights.and_then(Rights::question);
        pick.permissions = rights.and_then(Rights::sentence);
        pick.needs_yes = rights.and_then(|rights| rights.unanswered(yes));
        Self {
            yes: question
                .filter(|_| pick.needs_yes.is_none())
                .map(|question| question.id),
            pick,
            anyway,
        }
    }

    /// The question the person was shown last, answered or not.
    fn shown(&self) -> Option<&str> {
        let open = self.pick.needs_yes.as_ref();
        self.yes
            .as_deref()
            .or(open.map(|question| question.id.as_str()))
    }
}

impl PendingHandover {
    /// What was picked for the new harness, under the keys the chat's metadata
    /// has for it.
    fn chosen(&self) -> Map<String, Value> {
        let text = |value: &Option<String>| value.clone().map(Value::String);
        [
            ("model", text(&self.model)),
            ("thinking_level", text(&self.thinking_level)),
            ("speed", text(&self.speed)),
            ("model_options", self.model_options.clone()),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_string(), value?)))
        .collect()
    }
}

/// The provider and the id of a model as metadata names it, `<provider>::<id>`.
pub(super) fn split_model(model: &str) -> (Option<&str>, &str) {
    match model.split_once("::") {
        Some((provider, id)) if !provider.is_empty() && !id.is_empty() => (Some(provider), id),
        _ => (None, model),
    }
}

/// Put the model and the effort that were chosen for the chat's agent into
/// `req`. What was left open is the send's to say when it names the harness; one
/// that names none may mean another agent's model.
fn apply(req: &mut SendRequest, model: Option<&str>, level: Option<&str>) {
    let knows = names(req).is_some();
    if let Some((provider, id)) = model.map(split_model) {
        req.provider = provider.map(str::to_string);
        req.model = Some(id.to_string());
    } else if !knows {
        (req.provider, req.model) = (None, None);
    }
    let options = req.options.get_or_insert_default();
    match level {
        // One that only a client's metadata knows leaves the send's own.
        Some(level) => {
            if let Ok(level) = serde_json::from_value::<ThinkingLevel>(json!(level)) {
                options.thinking_level = Some(level);
            }
        }
        None if !knows => options.thinking_level = None,
        None => {}
    }
}

/// Drop what a send names for another agent's model beside its effort, and only
/// iii's own loop would read: it did not know that the chat is iii's.
fn drop_foreign_options(req: &mut SendRequest) {
    if let Some(options) = &mut req.options {
        options.provider_options = None;
        options.reasoning = None;
    }
}

/// The harness a chat runs in.
fn runs_in(chat: &StoredSession) -> String {
    session_harness(chat.harness.as_deref(), Some(&chat.metadata))
}

/// The harness a send names.
fn names(req: &SendRequest) -> Option<&str> {
    req.harness.as_deref().filter(|harness| !harness.is_empty())
}

/// The chat's row as it is stored, null for none.
async fn read(deps: &Deps, id: &str) -> Result<Value, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::state_get(&deps.iii, SCOPE, id, timeout).await
}

async fn write(deps: &Deps, id: &str, row: Value) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::state_set(&deps.iii, SCOPE, id, row, timeout).await
}

/// Drop the harness's record of a pick, if there is one.
pub(super) async fn forget(deps: &Deps, id: &str) -> Result<(), HarnessError> {
    if read(deps, id).await?.is_null() {
        return Ok(());
    }
    write(deps, id, Value::Null).await
}

/// Take the pick back: out of what clients see first, so that a stop in between
/// leaves no pick that counts.
async fn take_back(deps: &Deps, id: &str, chat: &StoredSession) -> Result<(), HarnessError> {
    if chat.metadata.contains_key(PENDING_KEY) {
        let patch = MetaPatch::unset(PENDING_KEY).quiet();
        deps.session().await.patch_meta(id, &patch).await?;
    }
    if let Err(error) = forget(deps, id).await {
        tracing::warn!(session_id = id, %error, "a pick that no longer counts was not removed");
    }
    Ok(())
}

/// Store a pick. When the chat can't show it, the one before counts again.
async fn store(deps: &Deps, id: &str, row: &Row) -> Result<(), HarnessError> {
    let before = read(deps, id).await?;
    write(deps, id, json!(row)).await?;
    let patch = MetaPatch::set(PENDING_KEY, json!(row.pick)).quiet();
    let shown = deps.session().await.patch_meta(id, &patch).await;
    if shown.is_err()
        && let Err(error) = write(deps, id, before).await
    {
        tracing::warn!(session_id = id, %error, "a pick that was not shown was not removed");
    }
    shown.map(|_| ())
}

/// A handover to `rights`' harness stopped at a question nobody had been shown:
/// the pick that waits for it shows it. Best effort: the refusal has it too.
pub(super) async fn ask_again(deps: &Deps, id: &str, chat: &StoredSession, rights: &Rights) {
    let shown = async {
        let row = Row::counting(&read(deps, id).await?, chat);
        match row.filter(|row| row.pick.harness == rights.to()) {
            Some(row) => {
                let row = Row::judged(row.pick, row.anyway, Some(rights), None);
                store(deps, id, &row).await
            }
            None => Ok(()),
        }
    };
    if let Err(error) = shown.await {
        tracing::warn!(session_id = id, %error, "what a pick needs a yes to was not stored");
    }
}

/// `harness::switch` with `when: "next_message"`.
pub(super) async fn pick(deps: &Deps, req: SwitchRequest) -> Result<SwitchResponse, HarnessError> {
    let id = req.session_id.as_str();
    let picks = deps.picks.guard(id).await;
    let chat = switch::chat(deps, id).await?;
    let from = runs_in(&chat);
    // Before the target is looked at: the chat can always stay where it is.
    if from == req.harness {
        take_back(deps, id, &chat).await?;
        return Ok(SwitchResponse {
            session_id: req.session_id,
            from,
            to: req.harness,
            pending: None,
            earlier: None,
        });
    }
    let target = switch::target(deps, id, &req.harness, None).await?;
    let pick = PendingHandover {
        harness: req.harness,
        name: target.entry.name.clone(),
        model: req.model.filter(|model| !model.is_empty()),
        thinking_level: req.thinking_level.filter(|level| !level.is_empty()),
        speed: req.speed.filter(|speed| !speed.is_empty()),
        model_options: req.model_options,
        picked_at: AgentMessage::now_ms(),
        permissions: None,
        needs_yes: None,
    };
    check_model(deps, id, &pick, &target).await?;
    let row = {
        let _guard = deps.locks.guard(id).await;
        let chat = switch::chat(deps, id).await?;
        // Looked at and let go again: only the next message moves the chat.
        let mut ready = switch::check(deps, id, chat, &target, None, req.anyway).await?;
        let yes = req.confirmed.as_deref();
        if let Some(rights) = &mut ready.rights {
            rights.recall(yes);
        }
        let row = Row::judged(pick, req.anyway, ready.rights.as_ref(), yes);
        store(deps, id, &row).await?;
        row
    };
    // A message that waited for the pick need not wait for the count.
    drop(picks);
    let earlier = crate::handoff::count(deps, id)
        .await
        .inspect_err(|error| tracing::warn!(session_id = id, %error, "how much would go along was not counted"))
        .ok();
    Ok(SwitchResponse {
        from,
        to: row.pick.harness.clone(),
        pending: Some(row.pick),
        earlier,
        session_id: req.session_id,
    })
}

/// Refuse a picked model the harness no longer lists, and an effort that model
/// does not offer. A harness that lists none, or does not answer, takes both on
/// trust, as any send does.
async fn check_model(
    deps: &Deps,
    id: &str,
    pick: &PendingHandover,
    target: &Target,
) -> Result<(), HarnessError> {
    let Some((provider, model)) = pick.model.as_deref().map(split_model) else {
        return Ok(());
    };
    let request = super::harnesses::HarnessModelsRequest {
        harness: Some(pick.harness.clone()),
    };
    let Ok(list) = models(deps, request).await else {
        return Ok(());
    };
    let name = &target.entry.name;
    let mut rows = list.models.iter();
    let row = rows
        .find(|row| row.id == model && provider.is_none_or(|provider| provider == row.provider));
    if let Some(row) = row {
        return match &pick.thinking_level {
            Some(level) if !offers(row, level) => Err(target_error(
                "unknown_effort",
                format!(
                    "{name} has no effort \"{level}\" for {}. Pick another one, then try again.",
                    row.display_name.as_ref().unwrap_or(&row.id)
                ),
                id,
                &pick.harness,
            )),
            _ => Ok(()),
        };
    }
    if list.models.is_empty() {
        return Ok(());
    }
    Err(target_error(
        "unknown_model",
        format!("{name} has no model \"{model}\" any more. Pick another one, then try again."),
        id,
        &pick.harness,
    ))
}

/// Whether a model can be run with the effort `level`, as far as its row says.
fn offers(row: &ModelRow, level: &str) -> bool {
    let efforts = row.reasoning_efforts.as_deref().unwrap_or_default();
    efforts.is_empty()
        || efforts.iter().any(|effort| effort["effort"] == level)
        || level == "off" && row.supports_thinking_off == Some(true)
}

/// What became of a person's message in [`send`].
pub(super) enum Met {
    /// It handed the chat over, or was known already.
    Sent(SendResponse),
    /// It is for the agent that has the chat, as any send.
    Goes(Box<SendRequest>, Option<StoredSession>),
}

/// The person's own message to an existing chat. When a pick counts, the chat is
/// handed over and the message goes to the picked agent; a refusal leaves the
/// chat, the pick and the transcript as they were.
pub(super) async fn send(
    deps: &Deps,
    req: SendRequest,
    id: &str,
    written_at: Option<i64>,
) -> Result<Met, HarnessError> {
    // Somebody picks or hands over right now: the chat may be another one after
    // that than the one the message was written in.
    let (_picks, before) = match deps.picks.try_guard(id) {
        Some(picks) => (picks, None),
        None => {
            let before = seen(deps, id).await?;
            (deps.picks.guard(id).await, before)
        }
    };
    let session = deps.session().await;
    let (chat, row) = tokio::join!(session.stored(id), read(deps, id));
    let Some(chat) = chat? else {
        return Ok(Met::Goes(Box::new(req), None));
    };
    let row = match row {
        Ok(row) => row,
        // Nobody can say whether the pick the chat shows counts.
        Err(error) if chat.metadata.contains_key(PENDING_KEY) => return Err(error),
        Err(error) => {
            tracing::debug!(session_id = id, %error, "the chat's pick was not read; it shows none");
            Value::Null
        }
    };
    let Some(picked) = Row::counting(&row, &chat) else {
        if (chat.metadata.contains_key(PENDING_KEY) || !row.is_null())
            && let Err(error) = take_back(deps, id, &chat).await
        {
            tracing::warn!(session_id = id, %error, "a pick that does not count was not removed");
        }
        let req = fitted(deps, req, id, &chat, before).await?;
        return Ok(Met::Goes(Box::new(req), Some(chat)));
    };
    let (pick, anyway) = (&picked.pick, picked.anyway);
    let from = runs_in(&chat);
    // Sent before the pick, and only its answer was lost: the old agent has it.
    if let Some(first) = known_send(deps, &req, id, &from).await? {
        return Ok(Met::Sent(ext_turn::deduplicated(first)));
    }
    // What a person typed in the old agent's own terminal already runs there.
    if from != III
        && let Ok((Route::Foreign(has_it), _)) = resolve_route(deps, None, Some(id)).await
        && ext_turn::from_own_worker(&has_it)
    {
        return Ok(Met::Goes(Box::new(req), Some(chat)));
    }
    if from == III
        && names(&req).is_none_or(|named| named == III || named == pick.harness)
        && super::send::person_text(true, &req).is_some()
        && crate::ask_store::waits_for_message(deps, id).await?
    {
        let req = answer_to_iii(req, pick);
        return Ok(Met::Goes(Box::new(req), Some(chat)));
    }
    if let Some(named) = names(&req).filter(|named| *named != pick.harness) {
        return Err(HarnessError::rejected(
            "harness_mismatch",
            format!(
                "{} is picked for this chat's next message, not {named:?}. Send the message again to hand the chat over, or take the pick back in the harness selector.",
                pick.name
            ),
            json!({ "session_id": id, "harness": from, "requested": named, "pending": pick.harness }),
        ));
    }
    // iii reads no words said aloud as a command.
    let to_iii = pick.harness == III;
    if !to_iii {
        super::send::refuse_spoken_command(&req, &pick.harness, &pick.name)?;
    }
    let target = switch::target(deps, id, &pick.harness, Some(&pick.name)).await?;
    check_model(deps, id, pick, &target).await?;
    // Before the chat moves: once it has, the message would be refused there.
    if to_iii && !has_model(deps, &req, pick, &chat).await {
        return Err(target_error(
            "no_model",
            "Pick a model for iii first: it isn't known which one this chat last had there, and new chats have no default one. Then send the message again.".into(),
            id,
            III,
        ));
    }
    let functions = req.options.as_ref().and_then(|o| o.functions.as_ref());
    if let Some(limits) = functions.filter(|functions| functions.asks())
        && let Route::Foreign(to) = resolve_route(deps, Some(&pick.harness), None).await?.0
    {
        ext_turn::refuse_unheld(deps, &to, Some(limits)).await?;
    }

    let guard = deps.locks.guard(id).await;
    let chat = switch::chat(deps, id).await?;
    // Again under the lock: the first send with this key may have held it.
    if let Some(first) = known_send(deps, &req, id, &from).await? {
        return Ok(Met::Sent(ext_turn::deduplicated(first)));
    }
    let mut ready = switch::check(deps, id, chat, &target, sent_folder(&req), anyway).await?;
    if let Some(rights) = &mut ready.rights {
        rights.recall(picked.shown());
    }
    // The mode as it is now: a yes to another one does not count.
    let yes = picked.yes.as_deref();
    let now = Row::judged(pick.clone(), anyway, ready.rights.as_ref(), yes);
    if let Some(needs_yes) = &now.pick.needs_yes {
        // Else no client shows what there is to say yes to.
        if now != picked
            && let Err(error) = store(deps, id, &now).await
        {
            tracing::warn!(session_id = id, %error, "what a pick needs a yes to was not stored");
        }
        return Err(switch::needs_yes(needs_yes, "", (id, &from, &pick.harness)));
    }
    let stopped = |moved: bool| match deps.cancels.stopped_since(id, written_at) {
        Some(_) => Err(stopped(
            id,
            if moved { &pick.harness } else { &from },
            pick,
            moved,
        )),
        None => Ok(()),
    };
    stopped(false)?;
    let says_yes = Yes {
        anyway,
        confirmed: now.yes.as_deref(),
    };
    crate::stack::boxed(|| switch::hand_over(deps, id, &target, ready, says_yes, pick.chosen()))
        .await?;
    stopped(true)?;
    // Still under the lock, so nothing else reaches the new agent first.
    let mut req = req;
    if to_iii && names(&req).is_none() {
        drop_foreign_options(&mut req);
    }
    apply(
        &mut req,
        pick.model.as_deref(),
        pick.thinking_level.as_deref(),
    );
    req.harness = Some(pick.harness.clone());
    if to_iii {
        // What the pick leaves open it takes from the chat's metadata. A stop
        // that comes now finds this message's turn by its time.
        let _held = guard;
        let sent = crate::stack::boxed(|| super::send::start_here(deps, req, written_at)).await?;
        return Ok(Met::Sent(sent));
    }
    let (route, chat) = resolve_route(deps, None, Some(id)).await?;
    let Route::Foreign(to) = route else {
        return Err(HarnessError::State(format!(
            "session `{id}` moved to {} and runs in iii",
            pick.harness
        )));
    };
    let person = !super::send::spoken(&req);
    let sent = ext_turn::send(deps, req, to, chat, person, None, Some(guard));
    let sent = Box::pin(sent).await?;
    // One that came just now found no turn yet, and noted itself first.
    if deps.cancels.stopped_since(id, written_at).is_some() {
        let stop = StopRequest {
            session_id: id.into(),
            turn_id: Some(sent.turn_id.clone()),
            quiet_deadlines: false,
        };
        let by = deps.cancels.stopper_since(id, written_at);
        if let Err(error) = Box::pin(ext_turn::stop(deps, &stop, by.as_ref())).await {
            tracing::warn!(session_id = id, %error, "a turn stopped during the handover goes on");
        }
    }
    Ok(Met::Sent(sent))
}

/// Whether iii knows a model for the message that brings the chat there.
async fn has_model(
    deps: &Deps,
    req: &SendRequest,
    pick: &PendingHandover,
    chat: &StoredSession,
) -> bool {
    pick.model.is_some()
        || (names(req).is_some() && req.model.is_some())
        || !switch_iii::last_choice(deps, &chat.metadata)
            .await
            .is_empty()
}

/// A Stop came while the message was handing the chat over: it starts nothing.
fn stopped(id: &str, has_it: &str, pick: &PendingHandover, moved: bool) -> HarnessError {
    let name = &pick.name;
    let message = if moved {
        format!("Stopped: the chat is with {name} now, and your message was not sent.")
    } else {
        format!("Stopped: your message was not sent, and the chat did not go to {name} yet.")
    };
    let extra = json!({ "session_id": id, "harness": has_it });
    HarnessError::rejected("send_stopped", message, extra)
}

/// The answer to a question of iii's own: for iii, whatever harness the client
/// has picked, and without the model and effort meant for that one.
fn answer_to_iii(mut req: SendRequest, pick: &PendingHandover) -> SendRequest {
    if names(&req) == Some(pick.harness.as_str()) {
        (req.provider, req.model) = (None, None);
        if let Some(options) = &mut req.options {
            options.thinking_level = None;
            options.provider_options = None;
            options.reasoning = None;
        }
    }
    req.harness = None;
    req
}

/// What a message that has to wait could know of its chat.
struct Seen {
    harness: String,
    fresh: bool,
}

async fn seen(deps: &Deps, id: &str) -> Result<Option<Seen>, HarnessError> {
    let Some(chat) = deps.session().await.stored(id).await? else {
        return Ok(None);
    };
    let harness = runs_in(&chat);
    let fresh = is_fresh(deps, id, &harness).await?;
    Ok(Some(Seen { harness, fresh }))
}

/// Whether the chat went to `harness` and had no turn there yet.
async fn is_fresh(deps: &Deps, id: &str, harness: &str) -> Result<bool, HarnessError> {
    let had_a_turn = if harness == III {
        let timeout = deps.cfg().await.session_timeout_ms;
        let turn = crate::state::get_turn_unhydrated(&deps.iii, id, timeout).await?;
        turn.is_some()
    } else {
        ext_turn::get_record(deps, id).await?.is_some()
    };
    Ok(!had_a_turn && crate::handover::went_to(deps, id, harness).await)
}

/// The model and the effort of a chat that moved, for a send whose writer can't
/// know them: it was on its way during the move, or it is the first one after
/// it (the message that moved the chat and lost its answer, say). What a send
/// that names the new harness says itself stays.
async fn fitted(
    deps: &Deps,
    mut req: SendRequest,
    id: &str,
    chat: &StoredSession,
    before: Option<Seen>,
) -> Result<SendRequest, HarnessError> {
    let harness = runs_in(chat);
    let knows = names(&req).is_some();
    let options = req.options.as_ref();
    let own_model = knows && req.model.is_some();
    let own_level = knows && options.is_some_and(|options| options.thinking_level.is_some());
    // A send for another harness is refused as it is.
    let elsewhere = names(&req).is_some_and(|named| named != harness);
    // Most chats of iii's own never had another agent.
    let always_here = harness == III && !crate::handover::came_to(&chat.metadata, III);
    if always_here || elsewhere || own_model && own_level {
        return Ok(req);
    }
    let unseen = before.is_some_and(|before| before.fresh || before.harness != harness);
    if unseen || is_fresh(deps, id, &harness).await? {
        let of_chat = |key: &str, own: bool| chat.metadata.get(key)?.as_str().filter(|_| !own);
        let (model, level) = (
            of_chat("model", own_model),
            of_chat("thinking_level", own_level),
        );
        if harness == III && !knows {
            // Nothing is known of what the chat runs on in iii, so the send's
            // own model counts, with its effort and options: without one there
            // is no turn at all.
            if model.is_none() {
                return Ok(req);
            }
            drop_foreign_options(&mut req);
        }
        apply(&mut req, model, level);
    }
    Ok(req)
}

/// The folder the send names for its turn; without one, the chat's own.
fn sent_folder(req: &SendRequest) -> Option<&str> {
    let metadata = req.options.as_ref()?.metadata.as_ref()?;
    metadata.get(FS_SCOPE_KEY)?.get(FS_SCOPE_ROOT_KEY)?.as_str()
}

/// The earlier send with the same key, in whichever harness has the chat.
async fn known_send(
    deps: &Deps,
    req: &SendRequest,
    id: &str,
    from: &str,
) -> Result<Option<IdemRecord>, HarnessError> {
    let Some(key) = req.idempotency_key.as_deref() else {
        return Ok(None);
    };
    let known = if from == III {
        let timeout = deps.cfg().await.session_timeout_ms;
        let turn = crate::state::get_turn_unhydrated(&deps.iii, id, timeout).await?;
        super::send::known_send(deps, key, turn.as_ref(), timeout).await?
    } else {
        ext_turn::known_send(deps, key, Some(id)).await?
    };
    if let Some(first) = &known {
        super::send::validate_idempotency_session(first, Some(id))?;
    }
    Ok(known)
}

#[cfg(test)]
#[path = "pending_handover_tests.rs"]
mod tests;
