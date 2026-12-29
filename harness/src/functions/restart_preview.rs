//! `harness::restart::preview` — what stopping or restarting workers would
//! interrupt right now, for the question a person is asked before it happens.
//!
//! It reads and changes nothing. A chat that waits on the person in iii's own
//! loop is not in the answer: its card and its turn are stored, so nothing of
//! it is lost. A turn of another harness lives in that harness's worker, so it
//! is, with its open card.
//!
//! What can't be read is named in `unread` instead of being left out: "nothing
//! is interrupted" and "could not look" are not the same answer.

use std::collections::{BTreeSet, HashMap};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::harnesses::{III, Route, resolve_route};
use crate::clients::EngineClient;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::needs_you::ItemKind;
use crate::types::turn::{CallState, TurnRecord, TurnStatus};

pub const ID: &str = "harness::restart::preview";
pub const DESC: &str = "Internal: which chats and background commands stopping or restarting \
     `workers` would interrupt now, and which of the chats go on by themselves. Reads only. \
     `stop: true` asks about workers that stay down.";

/// The worker that runs agents' commands, and the list of them.
const IDE: &str = "ide";
const COMMANDS_ID: &str = "shell::list";

/// What every step of iii's own loop calls. A step repeats such a call for
/// about five seconds (`functions::turn`), then its turn fails.
const EVERY_STEP: [&str; 5] = [
    "session-manager",
    "context-manager",
    "llm-router",
    "state",
    "queue",
];

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct PreviewRequest {
    /// The workers that would stop, by name.
    pub workers: Vec<String>,
    /// They stay down, instead of coming back at once.
    #[serde(default)]
    pub stop: bool,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// The turn ends as failed. It does not go on by itself.
    Ends,
    /// The turn needs the worker for its next step, and fails when it is away
    /// for more than a few seconds.
    MayEnd,
    /// The call it is making is cut off. The agent gets an error for it and
    /// goes on.
    CallCut,
    /// It pauses, and goes on once the workers are back.
    GoesOn,
}

/// A chat with a turn under way that the workers' stop reaches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Chat {
    pub session_id: String,
    /// Empty when the chat has none yet, or it could not be read.
    pub title: String,
    /// The name of the harness it runs in ("iii", "Codex").
    pub harness: String,
    pub effect: Effect,
    /// What it asks the person: with `effect: ends` that is gone, too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<ItemKind>,
}

/// What could not be read.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Unread {
    Chats,
    Commands,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PreviewResponse {
    /// What ends first, then by title.
    pub chats: Vec<Chat>,
    /// How many background commands end. The ide gives no command lines in its
    /// list, because they can hold credentials.
    pub commands: u64,
    /// What this answer says nothing about, because it could not be read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<Unread>,
}

/// A turn of another harness: it runs in its worker, not here.
fn foreign_effect(worker_stops: bool, outlives_restart: bool, stop: bool) -> Option<Effect> {
    match (worker_stops, outlives_restart && !stop) {
        (false, _) => None,
        (true, true) => Some(Effect::GoesOn),
        (true, false) => Some(Effect::Ends),
    }
}

/// A turn of iii's own loop. `owners` maps a function to the worker that
/// registered it.
fn own_effect(
    record: &TurnRecord,
    workers: &BTreeSet<&str>,
    owners: &HashMap<String, String>,
) -> Option<Effect> {
    if workers.contains(crate::WORKER_NAME) {
        return Some(Effect::GoesOn);
    }
    let provider = record.options.provider.as_deref();
    if EVERY_STEP.iter().any(|worker| workers.contains(worker))
        || provider.is_some_and(|p| workers.contains(format!("provider-{p}").as_str()))
    {
        return Some(Effect::MayEnd);
    }
    record
        .calls
        .values()
        .filter(|call| call.state == CallState::Dispatched)
        .filter_map(|call| owners.get(call.function_id.as_deref()?))
        .any(|owner| workers.contains(owner.as_str()))
        .then_some(Effect::CallCut)
}

pub async fn handle(deps: &Deps, req: PreviewRequest) -> Result<PreviewResponse, HarnessError> {
    let workers: BTreeSet<&str> = req.workers.iter().map(String::as_str).collect();
    let mut answer = PreviewResponse::default();
    if workers.is_empty() {
        return Ok(answer);
    }
    let mut unread = BTreeSet::new();
    match foreign_chats(deps, &workers, req.stop).await {
        Ok(chats) => answer.chats.extend(chats),
        Err(error) => {
            tracing::warn!(%error, "restart preview: the turns of other harnesses are unreadable");
            unread.insert(Unread::Chats);
        }
    }
    match own_chats(deps, &workers).await {
        Ok(chats) => answer.chats.extend(chats),
        Err(error) => {
            tracing::warn!(%error, "restart preview: the running turns are unreadable");
            unread.insert(Unread::Chats);
        }
    }
    if workers.contains(IDE) {
        match running_commands(deps).await {
            Ok(count) => answer.commands = count,
            Err(error) => {
                tracing::warn!(%error, "restart preview: the background commands are unreadable");
                unread.insert(Unread::Commands);
            }
        }
    }
    answer.chats.sort_by(|a, b| {
        (a.effect, &a.title, &a.session_id).cmp(&(b.effect, &b.title, &b.session_id))
    });
    answer.unread = unread.into_iter().collect();
    Ok(answer)
}

async fn foreign_chats(
    deps: &Deps,
    workers: &BTreeSet<&str>,
    stop: bool,
) -> Result<Vec<Chat>, HarnessError> {
    let mut chats = Vec::new();
    for record in super::ext_turn::list_records(deps).await? {
        let stops = workers.contains(record.worker.as_str());
        if record.status != TurnStatus::Running || !stops {
            continue;
        }
        // A harness whose description can't be read now is not known to keep
        // its turns over a restart.
        let outlives = !stop
            && matches!(
                resolve_route(deps, Some(&record.harness), None).await,
                Ok((Route::Foreign(target), _)) if target.outlives_restart
            );
        let Some(effect) = foreign_effect(stops, outlives, stop) else {
            continue;
        };
        chats.push(chat(deps, record.session_id, record.name, effect).await);
    }
    Ok(chats)
}

async fn own_chats(deps: &Deps, workers: &BTreeSet<&str>) -> Result<Vec<Chat>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut records = Vec::new();
    for (session_id, harness) in deps.session().await.working_sessions().await? {
        if harness.is_some_and(|harness| harness != III) {
            continue;
        }
        let record = crate::state::get_turn_unhydrated(&deps.iii, &session_id, timeout).await?;
        records.extend(record.filter(|r| {
            matches!(
                r.status,
                TurnStatus::Running | TurnStatus::AwaitingFunctions
            )
        }));
    }
    let calling = records.iter().any(|r| {
        r.calls
            .values()
            .any(|call| call.state == CallState::Dispatched)
    });
    let owners = if calling {
        owners(&deps.engine().await).await?
    } else {
        HashMap::new()
    };
    let mut chats = Vec::new();
    for record in records {
        if let Some(effect) = own_effect(&record, workers, &owners) {
            chats.push(chat(deps, record.session_id, III.into(), effect).await);
        }
    }
    Ok(chats)
}

async fn owners(engine: &EngineClient) -> Result<HashMap<String, String>, HarnessError> {
    engine.function_owners().await.ok_or_else(|| {
        HarnessError::Dependency("engine::functions::list: the functions are unreadable".into())
    })
}

async fn chat(deps: &Deps, session_id: String, harness: String, effect: Effect) -> Chat {
    // Without its title the chat still counts.
    let title = match deps.session().await.summary(&session_id).await {
        Ok(summary) => summary.map(|s| s.title).unwrap_or_default(),
        Err(error) => {
            tracing::debug!(session_id, %error, "restart preview: a chat's title is unreadable");
            String::new()
        }
    };
    let waiting = deps
        .needs_you
        .list(&crate::needs_you::ListRequest {
            root_session_id: None,
            session_id: Some(session_id.clone()),
        })
        .items
        .first()
        .map(|item| item.kind);
    Chat {
        session_id,
        title,
        harness,
        effect,
        waiting,
    }
}

async fn running_commands(deps: &Deps) -> Result<u64, HarnessError> {
    let answer = deps
        .session()
        .await
        .call_raw(COMMANDS_ID, json!({}))
        .await?;
    let jobs = answer["jobs"].as_array().ok_or_else(|| {
        HarnessError::Dependency(format!("{COMMANDS_ID} answered without its jobs"))
    })?;
    Ok(jobs.iter().filter(|job| job["status"] == "running").count() as u64)
}

#[cfg(test)]
#[path = "restart_preview_tests.rs"]
mod tests;
