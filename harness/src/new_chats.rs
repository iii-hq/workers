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
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::session::StoredSession;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::{
    self, HarnessModelsRequest, HarnessModelsResponse, HarnessState, III,
};
use crate::functions::model_options::{EFFORT, ModelOptionPick, PickValue};
use crate::functions::send::{SendOptions, SendRequest};
use crate::projects::Project;

pub mod modes;
pub mod setting;

use modes::take_modes;
use setting::{NewChats, Selection, own_default};

pub const READ_ID: &str = "harness::new-chat-model";
pub const READ_DESC: &str = "Internal control-plane: the model a new chat starts with, { project_id?, root?, harness? } -> \
     { selection, source, person_only, skipped }. `selection` ({ harness, model: \"<provider>::<id>\", \
     options: [{ id, value }] }, null when none is set or none can run) is what harness::send uses when \
     a send names no model: the project's default, else the global one, without the options the model \
     does not have. `source` is project or global. `person_only` names its options that a chat \
     started by a schedule or an agent does not get. `skipped` lists the defaults passed over, \
     each with why: no_model, signed_out, no_harness, or other_harness when `harness` named another.";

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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Skipped {
    pub selection: Selection,
    pub source: Source,
    pub why: Why,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct NewChatModelRequest {
    /// The chat's project; `"none"` for a chat kept out of any.
    #[serde(default)]
    pub project_id: Option<String>,
    /// The chat's folder, which tells the project where `project_id` is absent.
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

/// A default that can run: what its model has of it.
#[derive(Debug, PartialEq)]
struct Fitted {
    selection: Selection,
    /// The ids of its modes, which decide what an agent asks before it acts.
    modes: Vec<String>,
    /// [`NewChatModelResponse::person_only`].
    person_only: Vec<String>,
}

impl Fitted {
    /// As it was picked, where nothing says what the model has. An option of
    /// another harness can then be anything, so none counts unwatched.
    fn unread(selection: &Selection) -> Self {
        let options = selection.options.iter();
        let foreign = options.filter(|_| selection.harness != III);
        Self {
            selection: selection.clone(),
            modes: Vec::new(),
            person_only: foreign.map(|pick| pick.id.clone()).collect(),
        }
    }
}

/// `selection` held against its harness's list: what the model has of it, or
/// why it cannot run. A list with no models says nothing.
fn fit(selection: &Selection, list: &HarnessModelsResponse) -> Result<Fitted, Why> {
    if list.models.is_empty() {
        return Ok(Fitted::unread(selection));
    }
    let (provider, id) = selection.route();
    let group = list.providers.iter().find(|group| group.id == provider);
    if group.is_some_and(|group| group.configured == Some(false)) {
        return Err(Why::SignedOut);
    }
    if group.is_some_and(|group| group.available == Some(false)) {
        return Err(Why::NoModel);
    }
    let mut rows = list.models.iter();
    let row = rows
        .find(|row| row.provider == provider && row.id == id)
        .ok_or(Why::NoModel)?;
    // An older router describes nothing: then the model's provider judges.
    let described = row.extra.get("option_descriptors");
    let Some(described) = described.and_then(Value::as_array) else {
        return Ok(Fitted::unread(selection));
    };
    let mut fitted = Fitted::unread(selection);
    fitted.person_only.clear();
    fitted.selection.options.retain(|pick| {
        let mut options = described.iter();
        let option = options.find(|option| option["id"] == pick.id.as_str());
        let Some(option) = option.filter(|option| has(option, &pick.value)) else {
            return false;
        };
        let mode = option["role"] == "mode";
        if mode {
            fitted.modes.push(pick.id.clone());
        }
        if mode || keeps_going(option, &pick.value) {
            fitted.person_only.push(pick.id.clone());
        }
        true
    });
    Ok(fitted)
}

/// Whether the described `option` can have `value`.
fn has(option: &Value, value: &PickValue) -> bool {
    match value {
        PickValue::Switch(_) => option["type"] == "boolean",
        PickValue::Choice(choice) => chosen(option, choice).is_some(),
    }
}

/// The row of `choice` in the described `option`.
fn chosen<'a>(option: &'a Value, choice: &str) -> Option<&'a Value> {
    let mut choices = option["options"].as_array()?.iter();
    choices.find(|own| own["id"] == choice)
}

/// Whether the model goes on by itself at `value`, as its harness says.
fn keeps_going(option: &Value, value: &PickValue) -> bool {
    let PickValue::Choice(choice) = value else {
        return false;
    };
    chosen(option, choice).is_some_and(|own| own["keeps_going"] == true)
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
        let (function_id, entry) = found.ok_or(Why::NoHarness)?;
        match entry.state {
            HarnessState::SignIn => return Err(Why::SignedOut),
            HarnessState::Install | HarnessState::Soon => return Err(Why::NoHarness),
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
/// the ids of its modes. `only` passes over those on another harness.
async fn choose(
    deps: &Deps,
    project: Option<&Project>,
    global: &NewChats,
    only: Option<&str>,
) -> (NewChatModelResponse, Vec<String>) {
    let own = project
        .and_then(own_default)
        .map(|own| (own, Source::Project));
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
                selection,
                source,
                why,
            }),
        }
    }
    let none = NewChatModelResponse {
        skipped,
        ..Default::default()
    };
    (none, Vec::new())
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
    let project = project_of(
        request.project_id.as_deref(),
        request.root.as_deref(),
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
    let options = req.options.get_or_insert_with(SendOptions::default);
    let silent = options.model_options.is_none()
        && options.thinking_level.is_none()
        && options.provider_options.is_none()
        && options.reasoning.is_none();
    if silent && !selection.options.is_empty() {
        options.model_options = Some(selection.options);
    }
}

fn cannot_run(skipped: &Skipped) -> HarnessError {
    let why = match skipped.why {
        Why::NoModel => "it is not listed now",
        Why::SignedOut => "it needs a sign-in or a key",
        Why::NoHarness | Why::OtherHarness => "its harness is not on this engine",
    };
    HarnessError::rejected(
        "default_model_unavailable",
        format!(
            "The default model for new chats, {}, cannot run: {why}. Pick another in Settings, or name a model.",
            skipped.selection.model
        ),
        json!({ "model": skipped.selection.model, "harness": skipped.selection.harness, "why": skipped.why }),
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

/// A side chat or a sub-agent: it runs on its conversation's model.
fn is_a_child(metadata: &serde_json::Map<String, Value>) -> bool {
    let keys = [crate::side_chat::SIDE_CHAT_OF, "parent_session_id"];
    keys.iter()
        .any(|key| metadata.get(*key).is_some_and(Value::is_string))
}

/// Whether the chat had a turn, whose model it goes on with.
async fn has_a_turn(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let own = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    let foreign = crate::functions::ext_turn::get_record(deps, session_id);
    Ok(own.is_some() || foreign.await?.is_some())
}

/// [`fill`] for a chat on an agent profile without a model. `effort`: the
/// profile has one, which counts before the default's.
pub(crate) async fn fill_for_profile(
    deps: &Deps,
    req: &mut SendRequest,
    person: bool,
    effort: bool,
) -> Result<(), HarnessError> {
    let picks = |options: &SendOptions| options.model_options.is_some();
    let named = req.options.as_ref().is_some_and(picks);
    fill(deps, req, person).await?;
    if effort
        && !named
        && let Some(options) = &mut req.options
        && let Some(mut picks) = options.model_options.take()
    {
        picks.retain(|pick| pick.id != EFFORT);
        options.model_options = Some(picks).filter(|picks| !picks.is_empty());
    }
    Ok(())
}

/// Fills in the model of a send that starts a chat and names neither a model
/// nor a provider. `person`: somebody wrote it. Answers the default's modes,
/// for [`modes::set_modes`] once the chat is there. An error only where the
/// send has nothing else to run on.
pub(crate) async fn fill(
    deps: &Deps,
    req: &mut SendRequest,
    person: bool,
) -> Result<Vec<ModelOptionPick>, HarnessError> {
    let existing = |options: &SendOptions| options.require_existing_session;
    if req.model.is_some() || req.provider.is_some() || req.options.as_ref().is_some_and(existing) {
        return Ok(Vec::new());
    }
    let (global, projects) = stored(deps).await;
    if global.default.is_none() && !projects.iter().any(|p| own_default(p).is_some()) {
        return Ok(Vec::new());
    }
    let session: Option<StoredSession> = match &req.session_id {
        Some(id) => deps.session().await.stored(id).await?,
        None => None,
    };
    if let (Some(id), Some(session)) = (&req.session_id, &session)
        && (is_a_child(&session.metadata) || has_a_turn(deps, id).await?)
    {
        return Ok(Vec::new());
    }
    let sent = req.harness.clone().filter(|id| !id.is_empty());
    let kept = session.as_ref().map(|session| {
        let harness = session.harness.clone().filter(|id| !id.is_empty());
        harness.unwrap_or_else(|| III.to_string())
    });
    let bound = needs_iii(req.options.as_ref()).then(|| III.to_string());
    let only = sent.or(kept).or(bound);
    let metadata = session.map(|session| Value::Object(session.metadata));
    let home = deps.cfg().await.resolved_default_filesystem_root();
    let project = project_of_send(req, metadata.as_ref(), home.as_deref(), &projects);
    let (answer, modes) = choose(deps, project, &global, only.as_deref()).await;
    if let Some(mut selection) = answer.selection {
        let modes = take_modes(&mut selection, &modes, &answer.person_only, person);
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
}

#[cfg(test)]
mod tests;
