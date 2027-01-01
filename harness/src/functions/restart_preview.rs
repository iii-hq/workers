//! `harness::restart::preview` — what stopping or restarting workers would
//! interrupt right now, for the question a person is asked before it happens.
//!
//! It reads and changes nothing. A chat that waits on the person in iii's own
//! loop is not in the answer: its card and its turn are stored, so nothing of
//! it is lost. A turn of another harness lives in that harness's worker, so it
//! is, with its open card.
//!
//! What can't be read in time is named in `unread` instead of being left out:
//! "nothing is interrupted" and "could not look" are not the same answer. A
//! worker is often restarted because it hangs, so no part waits for another.
//!
//! Not seen: a call another worker makes for the agent (code-runner calling the
//! ide, say). The chat then counts for the worker the agent called.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::time::Duration;

use futures_util::future::join_all;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::harnesses::{III, describe_all, targets};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::needs_you::ItemKind;
use crate::types::turn::{CallCheckpoint, CallState, TurnRecord, TurnStatus};

/// The worker that registered each function, by (namespace, function id).
type Owners = HashMap<(String, String), String>;

pub const ID: &str = "harness::restart::preview";
pub const DESC: &str = "Internal: which chats, background commands and terminals stopping or \
     restarting `workers` would interrupt now, and which of the chats go on by themselves. Reads only. \
     `stop: true` asks about workers that stay down.";

/// The worker that runs agents' commands and the terminals, and its lists.
const IDE: &str = "ide";
const COMMANDS_ID: &str = "shell::list";
const TERMINALS_ID: &str = "shell::pty::sessions";

/// The person waits for the question, so no single read may hold it up. At
/// most four follow each other; the page waits five seconds.
const READ_TIMEOUT: Duration = Duration::from_millis(1_000);

/// What every step of iii's own loop calls. A step repeats such a call for
/// about five seconds (`functions::turn`), and saves a finished answer for about a
/// minute (`save_reply`), then its turn fails.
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
    /// The turn may fail without a worker it needs or lose access to calls
    /// when the approval gate stays down.
    MayEnd,
    /// The call it is making is cut off. The agent gets an error for it, or
    /// that its result is unknown, and goes on.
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
    Terminals,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PreviewResponse {
    /// What ends first, then by title.
    pub chats: Vec<Chat>,
    /// How many background commands end or lose their controls. The ide gives no command lines in its
    /// list, because they can hold credentials.
    pub commands: u64,
    /// How many open terminals close.
    pub terminals: u64,
    /// What this answer says nothing about, because it could not be read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<Unread>,
}

/// What the stop of `workers` does to a turn of iii's own loop. `owners` maps a
/// function (namespace, id) to the worker that registered it.
fn own_effect(
    record: &TurnRecord,
    workers: &BTreeSet<&str>,
    owners: &Owners,
    stop: bool,
) -> Option<Effect> {
    let running = record.status == TurnStatus::Running;
    // A restart can finish within the gate's grace period. A stop cannot.
    if running && stop && workers.contains("approval-gate") {
        return Some(Effect::MayEnd);
    }
    // Under way when the harness stops, a call's result is unknown afterwards.
    let harness = workers.contains(crate::WORKER_NAME);
    let cut = record
        .calls
        .values()
        .filter(|call| call.state == CallState::Dispatched)
        .any(|call| harness || workers.iter().any(|worker| owned_by(call, worker, owners)));
    if harness {
        return match (cut, running) {
            (true, _) => Some(Effect::CallCut),
            (false, true) => Some(Effect::GoesOn),
            // It waits on the person or a sub-agent, and that is stored.
            (false, false) => None,
        };
    }
    if running && needs(record, workers, owners) {
        return Some(Effect::MayEnd);
    }
    cut.then_some(Effect::CallCut)
}

fn owned_by(call: &CallCheckpoint, worker: &str, owners: &Owners) -> bool {
    let Some(function_id) = call.function_id.as_deref() else {
        return false;
    };
    let namespace =
        crate::clients::engine::resolve_namespace(function_id, call.namespace.as_deref());
    owners
        .get(&(namespace, function_id.to_string()))
        .is_some_and(|owner| owner == worker)
}

/// Whether the turn's next step, or the answer it streams now, needs one of
/// `workers`.
fn needs(record: &TurnRecord, workers: &BTreeSet<&str>, owners: &Owners) -> bool {
    EVERY_STEP.iter().any(|worker| workers.contains(worker))
        || runs_provider(record.options.provider.as_deref(), workers, owners)
}

/// Whether one of `workers` runs `provider`. The router calls
/// `provider::<id>::stream` by its id, so the worker that registered it counts,
/// whatever its name: Cursor's is `cursor`. `None`: the router picked the
/// provider and the turn does not say which, so any worker with one counts.
fn runs_provider(provider: Option<&str>, workers: &BTreeSet<&str>, owners: &Owners) -> bool {
    let mut registered = owners
        .iter()
        .filter(|((_, function_id), _)| {
            let id = function_id
                .strip_prefix("provider::")
                .and_then(|rest| rest.strip_suffix("::stream"));
            id.is_some_and(|id| provider.is_none_or(|provider| provider == id))
        })
        .map(|(_, worker)| worker.as_str())
        .peekable();
    if registered.peek().is_some() {
        return registered.any(|worker| workers.contains(worker));
    }
    // Nobody has it registered now, or the list could not be read.
    match provider {
        // `opencode_go` runs in `provider-opencode-go`.
        Some(provider) => {
            workers.contains(format!("provider-{}", provider.replace('_', "-")).as_str())
        }
        None => workers.iter().any(|worker| worker.starts_with("provider-")),
    }
}

/// `read`, or `None` when it fails or takes too long, with a line in the log.
async fn in_time<T>(what: &str, read: impl Future<Output = Result<T, HarnessError>>) -> Option<T> {
    match tokio::time::timeout(READ_TIMEOUT, read).await {
        Ok(Ok(value)) => Some(value),
        Ok(Err(error)) => {
            tracing::warn!(%error, "restart preview: {what} unreadable");
            None
        }
        Err(_) => {
            tracing::warn!("restart preview: {what} not read in time");
            None
        }
    }
}

pub async fn handle(deps: &Deps, req: PreviewRequest) -> Result<PreviewResponse, HarnessError> {
    let workers: BTreeSet<&str> = req.workers.iter().map(String::as_str).collect();
    if workers.is_empty() {
        return Ok(PreviewResponse::default());
    }
    let ide = workers.contains(IDE);
    let live = if ide {
        deps.background.live_shell_jobs()
    } else {
        BTreeSet::new()
    };
    let ((foreign, all_foreign), (own, all_own), commands, terminals) = tokio::join!(
        foreign_chats(deps, &workers, req.stop),
        own_chats(deps, &workers, req.stop),
        count(deps, ide, COMMANDS_ID, "jobs", |job| {
            if job["status"] == "running" {
                return true;
            }
            // A caller-chosen id has its start time appended in the Chat.
            let (Some(id), Some(start)) = (job["id"].as_str(), job["started_at_ms"].as_u64())
            else {
                return false;
            };
            live.contains(&(id.to_string(), start))
                || live.contains(&(format!("{id}@{start}"), start))
        }),
        count(deps, ide, TERMINALS_ID, "sessions", |_| true),
    );
    let mut chats = join_all(
        foreign
            .into_iter()
            .chain(own)
            .map(|(session_id, harness, effect)| chat(deps, session_id, harness, effect)),
    )
    .await;
    chats.sort_by(|a, b| {
        (a.effect, &a.title, &a.session_id).cmp(&(b.effect, &b.title, &b.session_id))
    });
    let unread = [
        (Unread::Chats, all_foreign && all_own),
        (Unread::Commands, commands.is_some()),
        (Unread::Terminals, terminals.is_some()),
    ];
    Ok(PreviewResponse {
        chats,
        commands: commands.unwrap_or_default(),
        terminals: terminals.unwrap_or_default(),
        unread: unread
            .into_iter()
            .filter(|(_, read)| !read)
            .map(|(what, _)| what)
            .collect(),
    })
}

/// (session id, harness name, effect)
type Found = (String, String, Effect);

/// The turns of other harnesses that `workers` run, and whether every record
/// was read.
async fn foreign_chats(deps: &Deps, workers: &BTreeSet<&str>, stop: bool) -> (Vec<Found>, bool) {
    let what = "the turns of other harnesses";
    let Some((records, all)) = in_time(what, super::ext_turn::read_records(deps)).await else {
        return (Vec::new(), false);
    };
    let reached: Vec<_> = records
        .into_iter()
        .filter(|r| r.status == TurnStatus::Running && workers.contains(r.worker.as_str()))
        .collect();
    // A harness that does not describe itself now is not known to keep its
    // turns over a restart; one that stays away has its turns ended.
    let harnesses = if stop || reached.is_empty() {
        HashMap::new()
    } else {
        let described = async { Ok(targets(&describe_all(deps).await.1)) };
        in_time("the harnesses", described)
            .await
            .unwrap_or_default()
    };
    let found = reached
        .into_iter()
        .map(|record| {
            let outlives = harnesses
                .get(&record.harness)
                .is_some_and(|target| target.outlives_restart);
            let effect = if outlives {
                Effect::GoesOn
            } else {
                Effect::Ends
            };
            (record.session_id, record.name, effect)
        })
        .collect();
    (found, all)
}

/// The turns of iii's own loop that `workers` reach, and whether everything
/// that tells was read.
async fn own_chats(deps: &Deps, workers: &BTreeSet<&str>, stop: bool) -> (Vec<Found>, bool) {
    let session = deps.session().await;
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some(sessions) = in_time("the chats at work", session.working_sessions()).await else {
        return (Vec::new(), false);
    };
    let own = sessions
        .into_iter()
        .filter(|(_, harness)| harness.as_deref().is_none_or(|harness| harness == III));
    let records = join_all(own.map(|(session_id, _)| async move {
        let read = crate::state::get_turn_unhydrated(&deps.iii, &session_id, timeout);
        in_time("a running turn", read).await
    }))
    .await;
    let mut all = records.iter().all(Option::is_some);
    let records: Vec<TurnRecord> = records.into_iter().flatten().flatten().collect();
    // A running turn needs its provider's worker, a call under way its function's.
    let at_work = records.iter().any(|record| {
        record.status == TurnStatus::Running
            || record
                .calls
                .values()
                .any(|call| call.state == CallState::Dispatched)
    });
    let mut owners = Owners::new();
    if at_work {
        let engine = deps.engine().await;
        let read = async {
            engine.function_owners().await.ok_or_else(|| {
                HarnessError::Dependency("engine::functions::list failed".to_string())
            })
        };
        match in_time("who registered the functions", read).await {
            Some(read) => owners = read,
            None => all = false,
        }
    }
    let found = records
        .into_iter()
        .filter(|r| {
            matches!(
                r.status,
                TurnStatus::Running | TurnStatus::AwaitingFunctions
            )
        })
        .filter_map(|record| {
            let effect = own_effect(&record, workers, &owners, stop)?;
            Some((record.session_id, III.to_string(), effect))
        })
        .collect();
    (found, all)
}

async fn chat(deps: &Deps, session_id: String, harness: String, effect: Effect) -> Chat {
    // Without its title the chat still counts.
    let session = deps.session().await;
    let summary = in_time("a chat's title", session.summary(&session_id)).await;
    let title = summary.flatten().map(|s| s.title).unwrap_or_default();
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

/// How many rows of the ide's list `function_id` match; `Some(0)` when the ide
/// does not stop.
async fn count(
    deps: &Deps,
    ide_stops: bool,
    function_id: &str,
    rows: &str,
    matches: impl Fn(&serde_json::Value) -> bool,
) -> Option<u64> {
    if !ide_stops {
        return Some(0);
    }
    let session = deps.session().await;
    let read = async {
        let answer = session.call_raw(function_id, json!({})).await?;
        let listed = answer[rows].as_array().ok_or_else(|| {
            HarnessError::Dependency(format!("{function_id} answered without its {rows}"))
        })?;
        Ok(listed.iter().filter(|row| matches(row)).count() as u64)
    };
    in_time(function_id, read).await
}

#[cfg(test)]
#[path = "restart_preview_tests.rs"]
mod tests;
