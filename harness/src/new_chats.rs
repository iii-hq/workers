//! The model new chats start with, as a person picks it in Settings: one for
//! the engine, and one a project may set instead. Not the `default_model`
//! beside it, which is what was picked last.
//!
//! A send that names no model is filled in here before its harness is chosen
//! ([`fill`]), so iii's own loop, Codex and Claude Code all read it as if the
//! client had sent it. The console asks the same rule
//! (`harness::new-chat-model`, [`read`]).
//!
//! The shape is T3 Code's model selection: a harness, a model, and the picks
//! from the model's `option_descriptors`.
//!
//! What a send calls here hands out a box made in its own frame. A send runs deep
//! in a turn's stack, and a debug build makes room in the caller's frame for a
//! future it only boxes, also when no default is set.
use futures_util::future::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::session::StoredSession;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::{self, HarnessModelsRequest, HarnessState, III};
use crate::functions::model_options::{EFFORT, ModelOptionPick};
use crate::functions::send::{SendOptions, SendRequest};
use crate::projects::Project;

mod fit;
pub mod modes;
pub mod setting;

use fit::{Fitted, fit};
use modes::take_modes;
use setting::{NewChats, Selection, own_default};

pub const READ_ID: &str = "harness::new-chat-model";
pub const READ_DESC: &str = "Internal control-plane: the model a new chat starts with, { project_id?, root?, harness? } -> \
     { selection, source, person_only, skipped }. `selection` ({ harness, model: \"<provider>::<id>\", \
     options: [{ id, value }] }, null when none is set or none can run) is what harness::send uses when \
     a send names no model: the project's default, else the global one, without the options the model \
     does not have. `source` is project or global. `person_only` names its options that a chat \
     started by a schedule or an agent does not get. `skipped` lists the defaults passed over, \
     each with why: no_model, signed_out, no_harness, other_harness when `harness` named another, or \
     unreadable (its `selection` is null, and the global default is not used instead).";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Project,
    Global,
}

/// Why a default was passed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// Its harness does not list the model now.
    NoModel,
    /// Its provider or its agent needs a sign-in or a key.
    SignedOut,
    /// Its harness is not on this engine.
    NoHarness,
    /// The chat runs in another harness.
    OtherHarness,
    /// The project's setting is not one this harness can read.
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Skipped {
    /// `null` for one that cannot be read.
    pub selection: Option<Selection>,
    pub source: Source,
    pub why: Why,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct NewChatModelRequest {
    /// The chat's project; `"none"` for a chat kept out of any.
    #[serde(default)]
    pub project_id: Option<String>,
    /// The chat's folder, which tells the project where `project_id` is
    /// absent; the default folder of new chats when left out.
    #[serde(default)]
    pub root: Option<String>,
    /// Only a default on this harness.
    #[serde(default)]
    pub harness: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NewChatModelResponse {
    pub selection: Option<Selection>,
    pub source: Option<Source>,
    /// The ids of the selection's options that count only in a chat a person
    /// writes in: what an agent asks before it acts, and a level at which it
    /// goes on by itself (`keeps_going` in its row). A chat a schedule or an
    /// agent starts has the model's own there.
    pub person_only: Vec<String>,
    pub skipped: Vec<Skipped>,
}

/// The project of a chat: the one named, else that of its folder.
fn project_of<'a>(
    named: Option<&str>,
    root: Option<&str>,
    projects: &'a [Project],
) -> Option<&'a Project> {
    match named.filter(|id| !id.is_empty()) {
        Some(crate::projects::NONE) => None,
        Some(id) => projects.iter().find(|project| project.id == id),
        None => crate::projects::project_of(root?, projects),
    }
}

/// [`fit`], with what the engine says now. What cannot be read is no reason to
/// pass a default over: the send tells what is wrong.
async fn runs(deps: &Deps, selection: &Selection) -> Result<Fitted, Why> {
    let list = if selection.harness == III {
        harnesses::models(deps, HarnessModelsRequest::default()).await
    } else {
        let (snapshot, described) = harnesses::describe_all(deps).await;
        // For the send, which looks its route up next.
        let routes = harnesses::targets(&described);
        deps.routes.remember(&snapshot, routes);
        let found = harnesses::find_described(&selection.harness, described);
        let Some((function_id, entry)) = found else {
            // Its worker is there and did not answer.
            return match harnesses::has_describer(&snapshot, &selection.harness) {
                true => Ok(Fitted::unread(selection)),
                false => Err(Why::NoHarness),
            };
        };
        match entry.state {
            HarnessState::SignIn => return Err(Why::SignedOut),
            HarnessState::Install => return Err(Why::NoHarness),
            HarnessState::Soon => return Ok(Fitted::unread(selection)),
            HarnessState::Ready => {}
        }
        harnesses::described_models(deps, &function_id, entry).await
    };
    match list {
        Ok(list) => fit(selection, &list),
        Err(error) => {
            tracing::warn!(%error, model = %selection.model, "the default model could not be checked");
            Ok(Fitted::unread(selection))
        }
    }
}

/// The first default that can run: the project's, else the global one, with
/// [`Fitted::modes`]. `only` passes over those on another harness. A project's
/// that cannot be read is not passed over: nobody knows what was picked there.
async fn choose(
    deps: &Deps,
    project: Option<&Project>,
    global: &NewChats,
    only: Option<&str>,
) -> (NewChatModelResponse, Option<Vec<String>>) {
    let own = match project.and_then(own_default).transpose() {
        Ok(own) => own.map(|own| (own, Source::Project)),
        Err(error) => {
            tracing::warn!(%error, "a project's default model could not be read");
            let unread = Skipped {
                selection: None,
                source: Source::Project,
                why: Why::Unreadable,
            };
            let answer = NewChatModelResponse {
                skipped: vec![unread],
                ..Default::default()
            };
            return (answer, None);
        }
    };
    let global = global.default.clone().map(|own| (own, Source::Global));
    let mut skipped = Vec::new();
    for (selection, source) in own.into_iter().chain(global) {
        let other = only.is_some_and(|only| only != selection.harness);
        let judged = match other {
            true => Err(Why::OtherHarness),
            false => runs(deps, &selection).await,
        };
        match judged {
            Ok(fitted) => {
                let answer = NewChatModelResponse {
                    selection: Some(fitted.selection),
                    source: Some(source),
                    person_only: fitted.person_only,
                    skipped,
                };
                return (answer, fitted.modes);
            }
            Err(why) => skipped.push(Skipped {
                selection: Some(selection),
                source,
                why,
            }),
        }
    }
    let none = NewChatModelResponse {
        skipped,
        ..Default::default()
    };
    (none, None)
}

/// The setting and the projects. Projects that cannot be read have no default
/// of their own.
async fn stored(deps: &Deps) -> (NewChats, Vec<Project>) {
    let (global, path) = {
        let cfg = deps.cfg().await;
        (cfg.new_chats.clone(), cfg.projects_file_path.clone())
    };
    let projects = match deps.projects.list(&path).await {
        Ok(document) => document.projects,
        Err(error) => {
            tracing::warn!(%error, "the projects' default models could not be read");
            Vec::new()
        }
    };
    (global, projects)
}

/// `harness::new-chat-model`.
pub async fn read(
    deps: &Deps,
    request: NewChatModelRequest,
) -> Result<NewChatModelResponse, HarnessError> {
    let (global, projects) = stored(deps).await;
    let home = deps.cfg().await.resolved_default_filesystem_root();
    let root = request.root.as_deref().filter(|root| !root.is_empty());
    let project = project_of(
        request.project_id.as_deref(),
        root.or(home.as_deref()),
        &projects,
    );
    let only = request.harness.as_deref().filter(|id| !id.is_empty());
    Ok(choose(deps, project, &global, only).await.0)
}

/// What a harness other than iii does not take from a send, or takes without
/// keeping to it: a default must not move such a chat there.
fn needs_iii(options: Option<&SendOptions>) -> bool {
    options.is_some_and(|o| {
        o.agent.is_some()
            || o.functions.is_some()
            || o.skills.is_some()
            || o.output.is_some()
            || o.system_prompt.is_some()
            || o.system_prompt_strategy.is_some()
            || o.max_turns.is_some()
            || o.max_output_tokens.is_some()
            || o.max_total_tokens.is_some()
            || o.max_cost_usd.is_some()
            || o.budget_ledger.is_some()
            || o.reasoning.is_some()
            || o.max_validation_retries.is_some()
            || o.parallel.is_some()
    })
}

/// Whether the send says itself what the model is to run with.
fn names_options(options: Option<&SendOptions>) -> bool {
    options.is_some_and(|o| {
        o.model_options.is_some()
            || o.thinking_level.is_some()
            || o.provider_options.is_some()
            || o.reasoning.is_some()
    })
}

/// Writes `selection` into the send, as a client that picked it would. Its
/// options count only where the send says nothing about them; without any, the
/// model starts on its own.
fn write(req: &mut SendRequest, selection: Selection) {
    let (provider, model) = selection.route();
    req.provider = Some(provider.to_string());
    req.model = Some(model.to_string());
    if selection.harness != III {
        req.harness = Some(selection.harness.clone());
    }
    let silent = !names_options(req.options.as_ref());
    let options = req.options.get_or_insert_with(SendOptions::default);
    if silent && !selection.options.is_empty() {
        options.model_options = Some(selection.options);
    }
}

fn cannot_run(skipped: &Skipped) -> HarnessError {
    let why = match skipped.why {
        Why::NoModel => "it is not listed now",
        Why::SignedOut => "it needs a sign-in or a key",
        Why::NoHarness | Why::OtherHarness => "its harness is not on this engine",
        Why::Unreadable => "the project's setting cannot be read",
    };
    let selection = skipped.selection.as_ref();
    let model = selection.map(|own| own.model.as_str());
    let named = model.map(|model| format!(", {model},")).unwrap_or_default();
    HarnessError::rejected(
        "default_model_unavailable",
        format!(
            "The default model for new chats{named} cannot run: {why}. Pick another in Settings, or name a model."
        ),
        json!({ "model": model, "harness": selection.map(|own| &own.harness),
            "source": skipped.source, "why": skipped.why }),
    )
}

fn text<'a>(metadata: Option<&'a Value>, path: &str) -> Option<&'a str> {
    let text = metadata?.pointer(path)?.as_str()?;
    (!text.is_empty()).then_some(text)
}

/// The project a send's chat belongs to, or will.
fn project_of_send<'a>(
    req: &SendRequest,
    stored: Option<&Value>,
    home: Option<&str>,
    projects: &'a [Project],
) -> Option<&'a Project> {
    let init = req.session.as_ref().and_then(|init| init.metadata.as_ref());
    let sent = req.options.as_ref().and_then(|o| o.metadata.as_ref());
    let id = format!("/{}", crate::projects::METADATA_KEY);
    let root = "/fs_scope/root";
    let named = text(stored, &id).or_else(|| text(init, &id));
    let root = text(sent, root)
        .or_else(|| text(init, root))
        .or_else(|| text(stored, root))
        .or(home);
    project_of(named, root, projects)
}

/// Whether the chat is not a new one, though it may have had no turn here: a
/// side chat or a sub-agent, which runs on its conversation's model, a fork, an
/// imported chat, or one with messages.
fn has_a_past(session: &StoredSession) -> bool {
    let keys = [crate::side_chat::SIDE_CHAT_OF, "parent_session_id"];
    let metadata = &session.metadata;
    let child = |key: &&str| metadata.get(*key).is_some_and(Value::is_string);
    session.has_history || metadata.contains_key("external_source") || keys.iter().any(child)
}

/// Whether the chat had a turn, whose model it goes on with.
async fn has_a_turn(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let own = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    let foreign = crate::functions::ext_turn::get_record(deps, session_id);
    Ok(own.is_some() || foreign.await?.is_some())
}

/// Who a send without a model comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sender {
    /// Somebody wrote it.
    Person,
    /// An observer nobody's agent made, such as a schedule.
    Schedule,
    /// An agent, a worker, or a call that does not say whose it is. Another
    /// harness's agent works with its own permissions, so a default there does
    /// not count.
    Other,
}

/// [`fill`] for a chat on an agent profile without a model. `effort`: the
/// profile has one, which counts before the default's.
pub(crate) fn fill_for_profile<'a>(
    deps: &'a Deps,
    req: &'a mut SendRequest,
    sender: Sender,
    effort: bool,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        let picks = |options: &SendOptions| options.model_options.is_some();
        let named = req.options.as_ref().is_some_and(picks);
        fill(deps, req, sender).await?;
        if effort
            && !named
            && let Some(options) = &mut req.options
            && let Some(mut picks) = options.model_options.take()
        {
            picks.retain(|pick| pick.id != EFFORT);
            options.model_options = Some(picks).filter(|picks| !picks.is_empty());
        }
        Ok(())
    })
}

/// Fills in the model of a send that starts a chat and names neither a model
/// nor a provider. Answers the default's modes, for [`modes::set_modes`] once the chat is there. An error only where the
/// send has nothing else to run on.
pub(crate) fn fill<'a>(
    deps: &'a Deps,
    req: &'a mut SendRequest,
    sender: Sender,
) -> BoxFuture<'a, Result<Vec<ModelOptionPick>, HarnessError>> {
    Box::pin(async move {
        let existing = |options: &SendOptions| options.require_existing_session;
        if req.model.is_some()
            || req.provider.is_some()
            || req.options.as_ref().is_some_and(existing)
        {
            return Ok(Vec::new());
        }
        let (global, projects) = stored(deps).await;
        if global.default.is_none() && !projects.iter().any(|p| own_default(p).is_some()) {
            return Ok(Vec::new());
        }
        // A repeat gets the first one's answer, whatever the default is by now.
        if let Some(key) = &req.idempotency_key {
            let timeout = deps.cfg().await.session_timeout_ms;
            if crate::state::get_idem(&deps.iii, key, timeout)
                .await?
                .is_some()
            {
                return Ok(Vec::new());
            }
        }
        let session: Option<StoredSession> = match &req.session_id {
            Some(id) => deps.session().await.stored(id).await?,
            None => None,
        };
        if let (Some(id), Some(session)) = (&req.session_id, &session)
            && (has_a_past(session) || has_a_turn(deps, id).await?)
        {
            return Ok(Vec::new());
        }
        let sent = req.harness.clone().filter(|id| !id.is_empty());
        let kept = session.as_ref().map(|session| {
            let harness = session.harness.clone().filter(|id| !id.is_empty());
            harness.unwrap_or_else(|| III.to_string())
        });
        let bound = sender == Sender::Other || needs_iii(req.options.as_ref());
        let bound = bound.then(|| III.to_string());
        let only = sent.or(kept).or(bound);
        let metadata = session.map(|session| Value::Object(session.metadata));
        let home = deps.cfg().await.resolved_default_filesystem_root();
        let project = project_of_send(req, metadata.as_ref(), home.as_deref(), &projects);
        let (answer, modes) = choose(deps, project, &global, only.as_deref()).await;
        if let Some(mut selection) = answer.selection {
            // Not known to be modes, they count like any other option.
            let own = modes.is_none() && names_options(req.options.as_ref());
            let mut modes = take_modes(
                &mut selection,
                modes.as_deref(),
                &answer.person_only,
                sender == Sender::Person,
            );
            if own {
                modes.clear();
            }
            write(req, selection);
            return Ok(modes);
        }
        // Another harness starts on its own model.
        if only.is_some_and(|only| only != III) {
            return Ok(Vec::new());
        }
        let mut skipped = answer.skipped.iter();
        match skipped.find(|skipped| skipped.why != Why::OtherHarness) {
            Some(skipped) => Err(cannot_run(skipped)),
            None => Ok(Vec::new()),
        }
    })
}

#[cfg(test)]
mod tests;
