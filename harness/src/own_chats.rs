//! Which chats an agent may send to, start, stop, retry and archive.
//!
//! Its own and those of the sub-agents it started. Every other chat only when
//! the person lets agents manage chats (`agents_manage_chats` in the chat
//! settings, off by default). Its own are in this harness: a call to another
//! namespace reaches none of them. Off is a refusal in every mode, never a question:
//! it is checked before the hooks that ask a person, and again on the arguments
//! as they left them.
//!
//! What a chat holds is the person's either way
//! ([`crate::limits::persons_only`], asked first). Reading a chat is not
//! covered, and neither are messages between agents: [`crate::tell`] judges them.

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::call_card::is_here;
use crate::clients::engine::resolve_namespace;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::limits::{calls_inside, function_of};

/// Who started a sub-agent: `harness_started_by/<its session>` is
/// `{ session_id, child }`. A private scope: only the harness writes it.
pub const SCOPE: &str = "harness_started_by";

/// How many sub-agents of sub-agents are followed up to the caller: as deep as
/// `max_depth` can be set.
const MOST_STEPS: usize = 64;

/// The setting's key in the chat settings and in the harness's chat entry.
pub const SETTING: &str = "agents_manage_chats";

/// What a call does to a chat.
#[derive(Debug, PartialEq)]
enum Change {
    Nothing,
    /// It starts a chat that is nobody's sub-agent.
    Starts,
    Chat(String),
    /// It gives another prompt to the chat this schedule keeps for itself.
    Schedule(String),
    /// It makes a schedule under an id of its own choice.
    ChosenId,
    /// Something, to a chat that can't be told from what the call is given.
    Unnamed,
    /// Something, to a chat of another namespace or another machine.
    Elsewhere,
}

/// What a call does to a chat, also one named with its machine before it
/// (`laptop::session::archive`).
fn change(function_id: &str, arguments: &Value) -> Change {
    let harness = function_of("harness::", function_id);
    if let Some(how @ ("create" | "update")) = function_of("cron::schedules::", function_id) {
        return change_by_schedule(how, arguments);
    }
    // Not a conversation of Devin's cloud.
    let session = function_of("session::", function_id)
        .filter(|_| function_of("devin::session::", function_id).is_none());
    let id = &arguments["session_id"];
    if harness == Some("send") && (id.is_null() || id == "") {
        return Change::Starts;
    }
    if !matches!(harness, Some("send" | "stop" | "retry" | "turn"))
        && !matches!(session, Some("archive" | "unarchive"))
    {
        return Change::Nothing;
    }
    match id.as_str() {
        Some(id) if !id.is_empty() => Change::Chat(id.into()),
        _ => Change::Unnamed,
    }
}

/// What a schedule with a prompt does to chats: it writes to the one it names, or
/// to one of its own.
fn change_by_schedule(how: &str, arguments: &Value) -> Change {
    if how == "create" && !arguments["id"].is_null() {
        return Change::ChosenId;
    }
    let agent = &arguments["target"]["agent"];
    if agent.is_null() {
        return Change::Nothing;
    }
    match (&agent["session_id"], &arguments["id"]) {
        (Value::String(chat), _) if !chat.is_empty() => Change::Chat(chat.clone()),
        (Value::Null, _) if how == "create" => Change::Nothing,
        (Value::Null, Value::String(id)) => Change::Schedule(id.clone()),
        _ => Change::Unnamed,
    }
}

/// What a call inside another one does to chats: these four count for the chat
/// they name.
fn change_inside(function_id: &str, arguments: &Value) -> Vec<Change> {
    let harness = function_of("harness::", function_id);
    let named = |field: &str| {
        let id = arguments[field].as_str().filter(|id| !id.is_empty());
        id.map(|id| Change::Chat(id.into()))
    };
    match harness {
        Some("spawn") => {
            let chat = named("session_id").unwrap_or(Change::Starts);
            // The one that gets its report.
            let parent = named("parent_session_id");
            std::iter::once(chat).chain(parent).collect()
        }
        Some("observe" | "unobserve" | "ask::withdraw") => {
            vec![named("session_id").unwrap_or(Change::Unnamed)]
        }
        _ => vec![change(function_id, arguments)],
    }
}

/// Everything a call in `namespace` does to chats, itself and by the calls in
/// what it is given (a pipe's steps, an `iii call` in a shell).
fn changes(function_id: &str, namespace: &str, arguments: &Value) -> Vec<Change> {
    let inside = calls_inside(function_id, namespace, arguments).into_iter();
    let inside = inside.flat_map(|made| {
        let changes = change_inside(&made.function_id, &made.payload).into_iter();
        changes.map(move |change| match change {
            Change::Chat(_) | Change::Schedule(_) if made.open => Change::Unnamed,
            change => placed(change, &made.function_id, &made.namespace),
        })
    });
    let own = change(function_id, arguments);
    std::iter::once(placed(own, function_id, namespace))
        .chain(inside)
        .filter(|change| *change != Change::Nothing)
        .collect()
}

/// `change`, told apart by where the call runs: the same id is another chat in
/// another namespace, and this harness knows only its own.
fn placed(change: Change, function_id: &str, namespace: &str) -> Change {
    let families = ["harness::", "session::", "cron::"];
    let here = is_here(function_id, namespace)
        && families
            .iter()
            .any(|family| function_id.starts_with(family));
    match change {
        Change::Chat(_) | Change::Schedule(_) if !here => Change::Elsewhere,
        change => change,
    }
}

/// Why an agent in the chat `caller` may not make this call, in words for it;
/// `None` when it may, or when the call does nothing to a chat. `namespace` is
/// the one the call names, if any.
pub(crate) async fn refusal(
    deps: &Deps,
    function_id: &str,
    namespace: Option<&str>,
    arguments: &Value,
    caller: &str,
) -> Option<String> {
    let namespace = resolve_namespace(function_id, namespace);
    let changes = changes(function_id, &namespace, arguments);
    if changes.is_empty() {
        return None;
    }
    let cfg = deps.cfg().await;
    if cfg.agents_manage_chats {
        return None;
    }
    for change in changes {
        let chat = match change {
            Change::Nothing => continue,
            Change::Starts => {
                return Some(refused(
                    "it would start a chat of its own. Start a sub-agent with a direct call of \
                     harness::spawn instead",
                ));
            }
            Change::ChosenId => {
                return Some(refused(
                    "a schedule gets its id, and the chat that goes with it, from cron. Leave \
                     `id` out",
                ));
            }
            Change::Unnamed => return Some(refused("the call doesn't say for certain which chat")),
            Change::Elsewhere => {
                return Some(refused("a chat of another namespace is another chat"));
            }
            Change::Schedule(id) => {
                let own = match owner_of_schedule(deps, &id, cfg.session_timeout_ms).await {
                    Ok(Some(chat)) => {
                        is_own(&deps.iii, caller, &chat, cfg.session_timeout_ms).await
                    }
                    Ok(None) => Ok(false),
                    Err(error) => Err(error),
                };
                match own {
                    Ok(true) => continue,
                    Ok(false) => {
                        return Some(refused(&format!("schedule {id} is not this chat's")));
                    }
                    Err(error) => {
                        tracing::warn!(schedule = %id, %error, "could not read whose a schedule is");
                        return Some(refused(&format!(
                            "whose schedule {id} is could not be read just now"
                        )));
                    }
                }
            }
            Change::Chat(chat) => chat,
        };
        match is_own(&deps.iii, caller, &chat, cfg.session_timeout_ms).await {
            Ok(true) => {}
            Ok(false) if function_id == crate::functions::SEND_ID => {
                let tell = crate::tell::TELL_ID;
                let instead = format!("To write to that chat's agent, use {tell}");
                return Some(refused_but(&format!("{chat} is another chat"), &instead));
            }
            Ok(false) => return Some(refused(&format!("{chat} is another chat"))),
            Err(error) => {
                tracing::warn!(%chat, %error, "could not read who started a chat");
                return Some(refused(&format!(
                    "whose sub-agent {chat} is could not be read just now"
                )));
            }
        }
    }
    None
}

fn refused(why: &str) -> String {
    refused_but(why, "Don't look for another way")
}

fn refused_but(why: &str, instead: &str) -> String {
    format!(
        "Not done: {why}. An agent sends to, stops, retries and archives only its own chat and the \
         sub-agents it started, unless the person switches on \"Let agents manage chats\" in \
         Settings, General. {instead}. If it is needed, tell the person."
    )
}

/// Whether `chat` is the caller's own, or was started by it or by one of its
/// sub-agents.
async fn is_own(
    iii: &IIIClient,
    caller: &str,
    chat: &str,
    timeout_ms: u64,
) -> Result<bool, HarnessError> {
    let mut chat = chat.to_string();
    for _ in 0..=MOST_STEPS {
        if chat == caller {
            return Ok(true);
        }
        let row = crate::state::state_get(iii, SCOPE, &chat, timeout_ms).await?;
        match row["session_id"].as_str() {
            Some(by) => chat = by.to_string(),
            None => return Ok(false),
        }
    }
    Ok(false)
}

/// The chat whose agent made a saved schedule; `None` for one of a person's.
async fn owner_of_schedule(
    deps: &Deps,
    id: &str,
    timeout_ms: u64,
) -> Result<Option<String>, HarnessError> {
    let answer = deps
        .iii
        .call(CallRequest {
            function_id: "cron::schedules::get".into(),
            payload: json!({ "id": id }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .map_err(|error| HarnessError::Dependency(format!("cron::schedules::get: {error}")))?;
    let owner = answer.pointer("/schedule/owner/session_id");
    Ok(owner.and_then(Value::as_str).map(str::to_string))
}

/// Keep that `parent` started the sub-agent `child`, before its first turn: one
/// that is not kept does not start.
pub(crate) async fn started(deps: &Deps, parent: &str, child: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let row = json!({ "session_id": parent, "child": child });
    crate::state::state_set(&deps.iii, SCOPE, child, row, timeout).await
}

/// The chat is gone: it is nobody's sub-agent, and has none, so that a later
/// chat of the same id gets neither.
pub(crate) async fn forget(deps: &Deps, chat: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = crate::state::state_list(&deps.iii, SCOPE, timeout).await?;
    let rows: Vec<Value> = crate::state::parse_list(&rows);
    let kept = rows.iter().filter_map(|row| {
        let child = row["child"].as_str()?;
        (child == chat || row["session_id"] == chat).then_some(child)
    });
    for child in kept {
        crate::state::state_delete(&deps.iii, SCOPE, child, timeout).await?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
