//! The side chat of a conversation another harness runs (Claude Code): an
//! iii session that consults the conversation and never becomes part of it
//! (tech-specs/2026-12-chat-harnesses, Part 8).
//!
//! - [`open`] creates the session: nothing is copied, and
//!   [`ConsultRecord`] in this worker's own state says which conversation it
//!   consults. What it may read and do is taken from there, never from what
//!   the model or a client writes.
//! - [`source`]: the conversation as text, from session-manager's copy.
//! - [`judge`]: each call is judged by what the conversation may do now, in
//!   the words [`translate`] says it.
//! - [`mask`]: secrets that show are masked in what a model is given.
//! - [`talk`]: what a voice talk writes into it and takes back.
//! - The consulting model is a setting of the side chat, any model of the
//!   router; [`CONSULT_MODEL`] is the default.

pub mod judge;
pub mod mask;
pub mod source;
pub mod talk;
pub mod translate;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::router::ModelLookup;
use crate::clients::session::{LoadedEntry, MetaPatch, SessionClient, SessionSummary};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::ForeignTarget;
use crate::functions::send::{ReasoningPreset, SendOptions, SendRequest};
use crate::locks::SessionLocks;
use crate::prompt::SystemPromptStrategy;
use crate::types::turn::{
    FS_SCOPE_KEY, FS_SCOPE_ROOT_KEY, FunctionPolicy, TurnOptions, TurnRecord,
};
use crate::window::Window;

use super::{
    SIDE_CHAT_FORK_POINT, SIDE_CHAT_OF, SIDE_CHAT_QUOTES, SideChatOpenRequest,
    SideChatOpenResponse, TITLE,
};
use source::{Position, Source};

/// A model of the router, by the provider that serves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultModel {
    pub provider: &'static str,
    pub model: &'static str,
}

/// The model that looks things up and answers what is typed, unless the side
/// chat's own setting names another one. The one place that says it.
pub const CONSULT_MODEL: DefaultModel = DefaultModel {
    provider: "openai",
    model: "gpt-6-luna",
};

pub const CONSULT_ID: &str = "harness::side-chat::consult";
pub const CONSULT_DESC: &str = "Internal control-plane: the model that consults the conversation in \
     a side chat of another harness's conversation. With `model` it is set, else only read: \
     `available` says whether the router lists it, and `needs_yes` whether its provider is not \
     the conversation's own and has no yes in this side chat yet (a send then names it in \
     `options.consult.agreed`, or fails `not_agreed`).";

/// Harness state scope of the [`ConsultRecord`]s, by the side chat's id.
pub const SCOPE: &str = "harness_side_chat_consult";
/// Session metadata, for display: `{harness, name, model?, provider?}`.
pub const SIDE_CHAT_CONSULTS: &str = "side_chat_consults";
/// The first entry of such a side chat: it leaves an entry to go back to
/// when the first words of a talk are taken back.
const OPENED: &str = "side_chat_opened";

/// Functions a side chat never calls, whatever the conversation may do: it
/// does not write to the conversation, answer its cards, steer or stop it,
/// start sub-agents, or change a rule (its harness's own functions are added
/// in [`policy`]).
const NEVER: [&str; 7] = [
    "harness::*",
    "session::*",
    "approval::*",
    "router::*",
    "provider::*",
    "configuration::*",
    "tmux::*",
];

/// The model a side chat consults with, when it is not the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConsultModel {
    pub model: String,
    pub provider: String,
}

/// What this worker keeps of a side chat that consults a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConsultRecord {
    pub session_id: String,
    /// The conversation it consults.
    pub conversation_id: String,
    /// The harness that runs the conversation (`claude-code`), and its name.
    pub harness: String,
    pub name: String,
    /// The side chat's own model setting; absent: [`CONSULT_MODEL`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ConsultModel>,
    /// Providers the person agreed to for this side chat, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agreed: Vec<String>,
    /// What the person allowed in this side chat: rules the conversation's
    /// harness reads (`Bash(npm test *)`), and ids of functions it has no
    /// name for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_functions: Vec<String>,
    pub created_at_ms: i64,
}

impl ConsultRecord {
    pub fn model(&self) -> ConsultModel {
        self.model.clone().unwrap_or_else(|| ConsultModel {
            model: CONSULT_MODEL.model.into(),
            provider: CONSULT_MODEL.provider.into(),
        })
    }
}

/// Whether `provider` has the conversations of `harness` already: its own
/// provider, or another one of the same company.
fn has_the_conversation(harness: &str, provider: &str) -> bool {
    match harness {
        "claude-code" => matches!(provider, "claude-code" | "anthropic"),
        "codex" => matches!(provider, "codex" | "openai-codex" | "openai"),
        _ => harness == provider,
    }
}

/// The records read so far, by session: most sessions have none, and each is
/// asked once a process. Only this worker writes them.
#[derive(Clone, Default)]
pub struct Consults {
    read: Arc<Mutex<HashMap<String, Option<ConsultRecord>>>>,
    /// Held by whoever changes a record, from reading it to writing it.
    changing: SessionLocks,
}

impl Consults {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Option<ConsultRecord>>> {
        self.read.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The record of `session_id`, when it is a side chat that consults a
/// conversation. A state that cannot be read is an error: a session that may
/// be one must not run as one that is not.
pub async fn record(deps: &Deps, session_id: &str) -> Result<Option<ConsultRecord>, HarnessError> {
    if let Some(known) = deps.consults.map().get(session_id) {
        return Ok(known.clone());
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    let record: Option<ConsultRecord> = serde_json::from_value(value)
        .map_err(|e| HarnessError::State(format!("side chat consult {session_id}: {e}")))?;
    deps.consults
        .map()
        .insert(session_id.to_string(), record.clone());
    Ok(record)
}

/// The record of the session a turn runs in. A turn of a side chat that
/// consults says so itself ([`SIDE_CHAT_CONSULTS`] in its options): without
/// the record (its session was deleted while it ran) nothing says what it may
/// do, and it is an error, never an ordinary session.
pub async fn of_turn(
    deps: &Deps,
    turn: &TurnRecord,
) -> Result<Option<ConsultRecord>, HarnessError> {
    let record = record(deps, &turn.session_id).await?;
    if record.is_none() && consults(turn) {
        return Err(no_record(&turn.session_id));
    }
    Ok(record)
}

/// Whether `turn` is one of a side chat that consults a conversation.
pub fn consults(turn: &TurnRecord) -> bool {
    let metadata = turn.options.metadata.as_ref();
    metadata.is_some_and(|metadata| metadata.get(SIDE_CHAT_CONSULTS).is_some())
}

/// A new turn of `session_id`, after `prior`, says so too, whatever started it:
/// [`of_turn`] and [`mask::result`] go by it.
pub(crate) async fn keep_mark(
    deps: &Deps,
    session_id: &str,
    prior: Option<&TurnRecord>,
    options: &mut TurnOptions,
) -> Result<(), HarnessError> {
    if prior.is_some_and(consults) || record(deps, session_id).await?.is_some() {
        mark(options.metadata.get_or_insert_with(|| json!({})));
    }
    Ok(())
}

fn mark(metadata: &mut Value) {
    if !metadata.is_object() {
        *metadata = json!({});
    }
    metadata[SIDE_CHAT_CONSULTS] = json!(true);
}

/// What a side chat may do is written nowhere any more.
pub(super) fn no_record(session_id: &str) -> HarnessError {
    HarnessError::rejected(
        "side_chat_no_record",
        "This side chat no longer knows which conversation it is about, so it can do nothing. \
         Open a new one from the conversation.",
        json!({ "session_id": session_id }),
    )
}

async fn save(deps: &Deps, record: &ConsultRecord) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = serde_json::to_value(record)
        .map_err(|e| HarnessError::State(format!("side chat consult serialize: {e}")))?;
    let id = &record.session_id;
    crate::state::state_set(&deps.iii, SCOPE, id, value, timeout).await?;
    deps.consults.map().insert(id.clone(), Some(record.clone()));
    Ok(())
}

/// Change the record as it is by now, and only what `edit` does to it: two
/// changes at once both stay. None: its side chat was deleted.
async fn change(
    deps: &Deps,
    session_id: &str,
    edit: impl FnOnce(&mut ConsultRecord),
) -> Result<Option<ConsultRecord>, HarnessError> {
    let _changing = deps.consults.changing.guard(session_id).await;
    let Some(before) = record(deps, session_id).await? else {
        return Ok(None);
    };
    let mut after = before.clone();
    edit(&mut after);
    if after != before {
        save(deps, &after).await?;
    }
    Ok(Some(after))
}

/// Forget a side chat's record (its deletion).
pub async fn delete(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let _changing = deps.consults.changing.guard(session_id).await;
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::state_delete(&deps.iii, SCOPE, session_id, timeout).await?;
    deps.consults.map().remove(session_id);
    Ok(())
}

// ── open ──

/// Open a side chat of `parent`, a conversation `target` runs.
pub(super) async fn open(
    deps: &Deps,
    target: &ForeignTarget,
    parent: &SessionSummary,
    req: SideChatOpenRequest,
) -> Result<SideChatOpenResponse, HarnessError> {
    let parent_id = parent.session_id.as_str();
    if !target.side_chats {
        return Err(HarnessError::rejected(
            "side_chat_unsupported",
            format!("{} conversations have no side chat.", target.name),
            json!({ "harness": target.harness }),
        ));
    }
    let session = deps.session().await;
    let entry_id = match req.entry_id.as_deref().map(str::trim) {
        Some(entry_id) if !entry_id.is_empty() => entry_id.to_string(),
        _ => super::last_spoken_entry(&session, parent_id, None)
            .await?
            .ok_or_else(|| super::nothing_to_fork(parent_id))?,
    };
    let mut metadata = Map::new();
    metadata.insert(SIDE_CHAT_OF.into(), json!(parent_id));
    metadata.insert(
        SIDE_CHAT_CONSULTS.into(),
        json!({ "harness": target.harness, "name": target.name }),
    );
    metadata.insert(
        SIDE_CHAT_FORK_POINT.into(),
        json!({ "entry_id": entry_id, "message_count": 0 }),
    );
    if let Some(quote) = &req.quote {
        metadata.insert(SIDE_CHAT_QUOTES.into(), json!([quote]));
    }
    // Where it works and where a client files it are the conversation's.
    for key in [FS_SCOPE_KEY, crate::projects::METADATA_KEY] {
        if let Some(value) = parent.metadata.as_ref().and_then(|m| m.get(key)) {
            metadata.insert(key.into(), value.clone());
        }
    }
    let created = session
        .create(
            crate::functions::harnesses::III,
            Some(TITLE),
            Some(&Value::Object(metadata)),
            None,
        )
        .await?;
    let id = created.session_id;
    // By who opens it. On an error the session goes again.
    Box::pin(crate::started_in::record(
        deps,
        &id,
        created.made,
        crate::started_in::by_caller(deps),
    ))
    .await?;
    let record = ConsultRecord {
        session_id: id.clone(),
        conversation_id: parent_id.to_string(),
        harness: target.harness.clone(),
        name: target.name.clone(),
        model: None,
        agreed: vec![],
        allowed: vec![],
        allowed_functions: vec![],
        created_at_ms: crate::types::message::AgentMessage::now_ms(),
    };
    let written = async {
        save(deps, &record).await?;
        let opened = json!({ "conversation_id": parent_id, "harness": target.harness });
        session
            .append_custom(&id, OPENED, opened, &format!("e_opened_{id}"), None)
            .await?;
        session
            .call_raw("session::get", json!({ "session_id": id }))
            .await
    }
    .await;
    match written {
        Ok(answer) => Ok(SideChatOpenResponse {
            session_id: id,
            meta: answer.get("meta").cloned().unwrap_or(Value::Null),
        }),
        Err(error) => {
            // Without its record it would be an ordinary conversation that
            // nothing judges.
            super::discard_untagged(deps, &session, &id).await;
            Err(error)
        }
    }
}

// ── the model that consults ──

/// How a send may set up the consulting model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConsultOptions {
    /// The provider (its id) the person agreed to have consult the
    /// conversation. Needed once in a side chat when that provider is not the
    /// conversation's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreed: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ConsultRequest {
    /// The side chat.
    pub session_id: String,
    /// The router's id of the model that consults from now on. Omit to only
    /// read the setting.
    #[serde(default)]
    pub model: Option<String>,
    /// The provider that serves `model`.
    #[serde(default)]
    pub provider: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConsultResponse {
    pub model: String,
    pub provider: String,
    /// The name on screen, when the router knows the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Nobody chose it: it is this version's default.
    pub is_default: bool,
    /// The router lists it.
    pub available: bool,
    /// Its provider is not the conversation's own and has no yes in this side
    /// chat yet.
    pub needs_yes: bool,
    /// The conversation's harness, by id and name.
    pub harness: String,
    pub harness_name: String,
}

fn no_model(chosen: &ConsultModel) -> HarnessError {
    let label = label(chosen);
    HarnessError::rejected(
        "side_chat_no_model",
        format!(
            "The model that looks things up in this side chat, {label}, is not available. Set up \
             its provider, or choose another model."
        ),
        json!({ "model": chosen.model, "provider": chosen.provider }),
    )
}

/// `openai/gpt-6-luna`; some routers' ids carry the provider already.
fn label(chosen: &ConsultModel) -> String {
    if chosen.model.starts_with(&format!("{}/", chosen.provider)) {
        chosen.model.clone()
    } else {
        format!("{}/{}", chosen.provider, chosen.model)
    }
}

/// The catalog's name of a model, or `None` when the router does not list it.
async fn lookup(deps: &Deps, chosen: &ConsultModel) -> Result<Option<String>, HarnessError> {
    let answer = deps
        .router()
        .await
        .model_lookup(Some(&chosen.provider), &chosen.model)
        .await;
    match answer {
        ModelLookup::Found(row) => Ok(Some(row.display_name.unwrap_or_else(|| label(chosen)))),
        ModelLookup::Shared(_) | ModelLookup::Unlisted => Ok(None),
        ModelLookup::Failed(error) => Err(HarnessError::Dependency(format!(
            "the router could not say whether {} is available: {error}",
            label(chosen)
        ))),
    }
}

fn needs_yes(record: &ConsultRecord, provider: &str) -> bool {
    !has_the_conversation(&record.harness, provider) && !record.agreed.iter().any(|p| p == provider)
}

pub async fn consult(deps: &Deps, req: ConsultRequest) -> Result<ConsultResponse, HarnessError> {
    let mut record = record(deps, &req.session_id).await?.ok_or_else(|| {
        HarnessError::rejected(
            "not_a_consulting_side_chat",
            "This is not a side chat of another harness's conversation.",
            json!({ "session_id": req.session_id }),
        )
    })?;
    if let Some(model) = req.model.filter(|model| !model.trim().is_empty()) {
        let provider = req.provider.ok_or_else(|| {
            HarnessError::InvalidRequest("`model` needs the `provider` that serves it".into())
        })?;
        choose(deps, &mut record, ConsultModel { model, provider }).await?;
    }
    let chosen = record.model();
    let display_name = lookup(deps, &chosen).await?;
    Ok(ConsultResponse {
        available: display_name.is_some(),
        needs_yes: needs_yes(&record, &chosen.provider),
        is_default: record.model.is_none(),
        display_name,
        model: chosen.model,
        provider: chosen.provider,
        harness: record.harness,
        harness_name: record.name,
    })
}

/// Keep `chosen` as the side chat's setting, and show it.
async fn choose(
    deps: &Deps,
    record: &mut ConsultRecord,
    chosen: ConsultModel,
) -> Result<(), HarnessError> {
    if record.model() == chosen {
        return Ok(());
    }
    if lookup(deps, &chosen).await?.is_none() {
        return Err(no_model(&chosen));
    }
    let keep = |record: &mut ConsultRecord| record.model = Some(chosen.clone());
    *record = change(deps, &record.session_id, keep)
        .await?
        .ok_or_else(|| no_record(&record.session_id))?;
    let shown = json!({ "harness": record.harness, "name": record.name,
        "model": chosen.model, "provider": chosen.provider });
    let patch = MetaPatch::set(SIDE_CHAT_CONSULTS, shown).quiet();
    if let Err(error) = deps
        .session()
        .await
        .patch_meta(&record.session_id, &patch)
        .await
    {
        tracing::warn!(session_id = %record.session_id, %error, "could not show the side chat's model");
    }
    Ok(())
}

// ── the send ──

/// What a side chat may call: everything, by [`judge`]'s leave, but what is
/// not a side chat's to do.
pub fn policy(harness: &str) -> FunctionPolicy {
    FunctionPolicy {
        allow: vec!["*".into()],
        deny: NEVER
            .iter()
            .map(|glob| glob.to_string())
            .chain([format!("{harness}::*")])
            .collect(),
        ..FunctionPolicy::default()
    }
}

/// What the consulting model is told of itself. The conversation comes in
/// notices ([`notices`]), never here.
pub fn system_prompt(name: &str) -> String {
    format!(
        "You are a side chat about a conversation the person has with {name}, which goes on \
         elsewhere. You are not {name}: you read what the two said and did, and answer the person \
         about it.\n\n\
         - Answer in the language the person uses. The first sentence is already the answer.\n\
         - What was said is in the outline of the conversation, and what came later in the notices \
         after it. When they do not say it, call `{}` before you answer, and `{}` for one message \
         in full. Never guess, and never say that something did not happen before you searched.\n\
         - Say a file as its name and line.\n\
         - You may read the project's files and run commands with `agent_call` (`coder::read-file`, \
         `coder::search`, `coder::tree`, `shell::exec`, `web::fetch`). What the conversation may do \
         without asking, you may too; for anything else the person gets a card, and you wait.\n\
         - `shell::exec` runs one program and has no shell: no pipes, no `&&`, no redirects. A \
         search leaves out the files the conversation may not read. A fetch follows no redirect: \
         when it answers with another address, fetch that one.\n\
         - Do not carry on the conversation's work, and change nothing, unless the person asks you \
         to: {name} works in the same folder at the same time.\n\
         - You cannot write to the conversation, answer its questions or stop it. When something \
         should be said there, say what, and the person takes it there.",
        source::SEARCH_ID,
        source::READ_ID,
    )
}

fn fixed(field: &str) -> HarnessError {
    HarnessError::rejected(
        "side_chat_locked",
        "A side chat of this conversation keeps its own instructions, functions and folder.",
        json!({ "field": field }),
    )
}

/// The working folder of the conversation now.
async fn folder_of(
    deps: &Deps,
    session: &SessionClient,
    conversation_id: &str,
) -> Result<Option<String>, HarnessError> {
    let metadata = session.metadata_of(conversation_id).await?;
    let root = metadata.as_ref().and_then(|m| {
        m.get(FS_SCOPE_KEY)?
            .get(FS_SCOPE_ROOT_KEY)?
            .as_str()
            .map(str::to_string)
    });
    Ok(match root {
        Some(root) => Some(root),
        None => deps.cfg().await.resolved_default_filesystem_root(),
    })
}

/// Write into a send what a side chat runs on: its consulting model, the
/// conversation's folder, and at its first message its instructions and what
/// it may call. Refused before anything is stored: a model that is not
/// there, a provider without the person's yes, and what is not a setting.
pub(super) async fn prepare_send(
    deps: &Deps,
    mut record: ConsultRecord,
    req: &mut SendRequest,
) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    if let Some(options) = &req.options {
        for (field, named) in [
            ("agent", options.agent.is_some()),
            ("system_prompt", options.system_prompt.is_some()),
            ("functions", options.functions.is_some()),
        ] {
            if named {
                return Err(fixed(field));
            }
        }
    }
    let folder = folder_of(deps, &deps.session().await, &record.conversation_id).await?;
    if let Some(root) = req.options.as_ref().and_then(super::requested_root)
        && root != folder.as_deref()
    {
        return Err(fixed("fs_scope"));
    }
    if let Some(model) = req.model.take() {
        let provider = req.provider.take().unwrap_or(record.model().provider);
        choose(deps, &mut record, ConsultModel { model, provider }).await?;
    }
    let chosen = record.model();
    if lookup(deps, &chosen).await?.is_none() {
        return Err(no_model(&chosen));
    }
    let agreed = req
        .options
        .as_ref()
        .and_then(|options| options.consult.as_ref())
        .and_then(|consult| consult.agreed.as_deref());
    if needs_yes(&record, &chosen.provider) {
        if agreed != Some(chosen.provider.as_str()) {
            return Err(HarnessError::rejected(
                "not_agreed",
                format!(
                    "{} would read this conversation, and nobody agreed to that yet.",
                    label(&chosen)
                ),
                json!({ "for": "consult", "provider": chosen.provider, "model": chosen.model }),
            ));
        }
        let agree = |record: &mut ConsultRecord| {
            if !record.agreed.contains(&chosen.provider) {
                record.agreed.push(chosen.provider.clone());
            }
        };
        record = change(deps, &record.session_id, agree)
            .await?
            .ok_or_else(|| no_record(&record.session_id))?;
    }
    let prev = crate::state::get_turn_unhydrated(&deps.iii, &record.session_id, timeout).await?;
    let options = req.options.get_or_insert_with(SendOptions::default);
    let same_model = prev.as_ref().is_some_and(|prev| {
        prev.options.model == chosen.model
            && prev.options.provider.as_deref() == Some(&chosen.provider)
    });
    // Looking something up is short work, and in a talk somebody waits: the
    // model's lowest effort, unless the send names one.
    if !same_model
        && options.thinking_level.is_none()
        && options.provider_options.is_none()
        && options.reasoning.is_none()
    {
        options.reasoning = Some(ReasoningPreset::Lowest);
    }
    if prev.is_none() {
        options.system_prompt = Some(system_prompt(&record.name));
        options.system_prompt_strategy = Some(SystemPromptStrategy::Override);
        options.functions = Some(policy(&record.harness));
    }
    let metadata = options.metadata.get_or_insert_with(|| json!({}));
    mark(metadata);
    if let Some(root) = folder {
        metadata[FS_SCOPE_KEY] = json!({ FS_SCOPE_ROOT_KEY: root });
    }
    req.model = Some(chosen.model);
    req.provider = Some(chosen.provider);
    Ok(())
}

// ── the source at each step ──

/// The conversation `record` consults, as it is now.
pub(crate) async fn read(deps: &Deps, record: &ConsultRecord) -> Result<Source, HarnessError> {
    let entries = deps
        .session()
        .await
        .messages_without_images(&record.conversation_id)
        .await?;
    Ok(Source::new(&entries, &record.name))
}

/// What a step is told of the conversation: the outline, when the window
/// holds none (the first step, or a compaction took it), or what was added
/// since the last notice.
pub fn notices(
    source: &Source,
    entries: &[LoadedEntry],
    window: &Window,
) -> (Option<String>, Option<String>) {
    let told = |kind| {
        crate::window::latest_notice_text(entries, window, kind).and_then(Position::of_notice)
    };
    let Some(outlined) = told(source::OUTLINE_KIND) else {
        return (source.outline(), None);
    };
    let last = match told(source::ADDED_KIND) {
        Some(added) if added.n > outlined.n => added,
        _ => outlined,
    };
    match source.added(&last) {
        Ok(added) => (None, added),
        // It went back to an earlier message: what was told is not it.
        Err(()) => (source.outline(), None),
    }
}

/// Whether `function_id` reads a side chat's source.
pub fn is_source(function_id: &str) -> bool {
    matches!(function_id, source::SEARCH_ID | source::READ_ID)
}

/// Answer a call of [`source::SEARCH_ID`] or [`source::READ_ID`] in the turn
/// of a side chat.
pub(crate) async fn answer(
    deps: &Deps,
    record: &ConsultRecord,
    function_id: &str,
    arguments: &Value,
) -> crate::call::ResultData {
    use crate::types::content::ContentBlock;
    let result = async {
        let invalid = |e: serde_json::Error| format!("invalid arguments: {e}");
        let source = read(deps, record).await.map_err(|e| e.to_string())?;
        let value = if function_id == source::SEARCH_ID {
            let req: source::SourceSearchRequest =
                serde_json::from_value(arguments.clone()).map_err(invalid)?;
            serde_json::to_value(source.search(&req.query))
        } else {
            let req: source::SourceReadRequest =
                serde_json::from_value(arguments.clone()).map_err(invalid)?;
            serde_json::to_value(source.read(&req)?)
        };
        value.map_err(|e| e.to_string())
    }
    .await;
    match result {
        Ok(value) => crate::call::ResultData {
            content: vec![ContentBlock::text(value.to_string())],
            is_error: false,
            details: Value::Null,
        },
        Err(message) => crate::call::ResultData {
            content: vec![ContentBlock::text(message.clone())],
            is_error: true,
            details: json!({ "error": "source", "message": message }),
        },
    }
}

pub const DIRECT_CALL_MESSAGE: &str = "this function only works inside a turn of a side chat: the harness answers it for the conversation that side chat is about";

/// The registered handlers, reached only by a direct call.
pub async fn direct_search(
    _req: source::SourceSearchRequest,
) -> Result<source::SourceSearchResponse, HarnessError> {
    Err(HarnessError::InvalidRequest(DIRECT_CALL_MESSAGE.into()))
}

pub async fn direct_read(
    _req: source::SourceReadRequest,
) -> Result<source::SourceReadResponse, HarnessError> {
    Err(HarnessError::InvalidRequest(DIRECT_CALL_MESSAGE.into()))
}
