//! Which chats an agent may change.
//!
//! An agent changes its own chat and those of the sub-agents it started. Every
//! other chat only when the person lets agents manage chats
//! (`agents_manage_chats` in the chat settings, off by default). Off is a
//! refusal in every mode, never a question: it is checked before the hooks
//! that ask a person, and again on the arguments as they left them.
//!
//! Reading a chat is not covered.

use iii_sdk::IIIClient;
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::{COMPACT_ID, SEND_ID, STOP_ID, chat_settings};

/// Who started a sub-agent: `harness_started_by/<its session>` is
/// `{ session_id, child }`. A private scope: only the harness writes it.
pub const SCOPE: &str = "harness_started_by";

/// How many sub-agents of sub-agents are followed up to the caller.
const MOST_STEPS: usize = 64;

/// The setting's key in the chat settings and in the harness's chat entry.
pub const SETTING: &str = "agents_manage_chats";

/// The `session::*` functions that change nothing. One that is not here counts
/// as a change.
const READS: &[&str] = &[
    "session::attachments::mention::get",
    "session::attachments::mention::search",
    "session::config-status",
    "session::get",
    "session::get-attachment",
    "session::get-message",
    "session::list",
    "session::list-attachments",
    "session::mention::get",
    "session::mention::search",
    "session::messages",
    "session::messages-range",
    "session::messages-tail",
    "session::read-attachment",
    "session::search",
    "session::sizes",
    "session::upload-status",
];

/// The harness's functions that change the chat `session_id` names.
const CHANGES: &[&str] = &[
    STOP_ID,
    COMPACT_ID,
    "harness::filesystem::grant",
    "harness::filesystem::revoke",
    "harness::retry",
    "harness::side-chat::close",
    "harness::side-chat::keep",
    "harness::side-chat::open",
    "harness::side-chat::settle",
    "harness::side-chat::summarize",
    "harness::side-chat::take-back",
    "harness::turn",
];

const ASSIGN_ID: &str = "harness::projects::assign";

/// What a call changes.
#[derive(Debug, PartialEq)]
enum Change<'a> {
    Nothing,
    /// It starts a chat that is nobody's sub-agent.
    Starts,
    Chats(Vec<&'a str>),
    /// A chat, but not one that can be told from the arguments.
    Unnamed,
}

/// What a call changes, also of a function named with its machine before it
/// (`laptop::session::archive`): a chat there is none this harness knows.
fn change<'a>(function_id: &str, arguments: &'a Value) -> Change<'a> {
    let here = change_here(function_id, arguments);
    let elsewhere = || {
        function_id
            .match_indices("::")
            .map(|(at, _)| &function_id[at + 2..])
            .any(|tail| change_here(tail, arguments) != Change::Nothing)
    };
    if here == Change::Nothing && elsewhere() {
        return Change::Unnamed;
    }
    here
}

fn change_here<'a>(function_id: &str, arguments: &'a Value) -> Change<'a> {
    let text = |value: &'a Value| value.as_str().filter(|id| !id.is_empty());
    let named = || match text(&arguments["session_id"]) {
        Some(id) => Change::Chats(vec![id]),
        None => Change::Unnamed,
    };
    match function_id {
        SEND_ID if arguments["session_id"].is_null() || arguments["session_id"] == "" => {
            Change::Starts
        }
        "session::create" => Change::Starts,
        SEND_ID => named(),
        ASSIGN_ID => arguments["session_ids"]
            .as_array()
            .and_then(|ids| ids.iter().map(text).collect::<Option<Vec<_>>>())
            .map_or(Change::Unnamed, Change::Chats),
        id if CHANGES.contains(&id) => named(),
        id if id.starts_with("session::") && !READS.contains(&id) => named(),
        _ => Change::Nothing,
    }
}

/// Whether a call would switch the setting on: agents never do, whoever may
/// write the settings otherwise.
fn switches_on(function_id: &str, arguments: &Value) -> bool {
    let written: &[&str] = match function_id {
        chat_settings::SET_ID => &["/patch"],
        "configuration::set"
        | "configuration::ensure"
        | "configuration::register"
        | "configuration::migrate" => &["/value", "/initial_value"],
        _ => return false,
    };
    written
        .iter()
        .filter_map(|at| arguments.pointer(at)?.get(SETTING))
        .any(|value| !matches!(value, Value::Null | Value::Bool(false)))
}

/// The first step of an `fp::pipe` or `fp::batch` that changes a chat. Which one
/// can come out of the step before it. fp refuses such a step itself.
fn changing_step<'a>(function_id: &str, arguments: &'a Value) -> Option<&'a str> {
    let steps = match function_id {
        "fp::pipe" => &arguments["through"],
        "fp::batch" => &arguments["calls"],
        _ => return None,
    };
    steps.as_array()?.iter().find_map(|step| {
        let function = step["function"].as_str()?;
        let payload = &step["payload"];
        (change(function, payload) != Change::Nothing || switches_on(function, payload))
            .then_some(function)
    })
}

/// Why an agent in the chat `caller` may not make this call, in words for it;
/// `None` when it may, or when the call changes no chat.
pub(crate) async fn refusal(
    deps: &Deps,
    function_id: &str,
    arguments: &Value,
    caller: &str,
) -> Option<String> {
    if let Some(step) = changing_step(function_id, arguments)
        && !deps.cfg().await.agents_manage_chats
    {
        return Some(refused(&format!(
            "{step} changes a chat, and a step of {function_id} doesn't say for certain which"
        )));
    }
    let change = change(function_id, arguments);
    let switches_on = switches_on(function_id, arguments);
    if change == Change::Nothing && !switches_on {
        return None;
    }
    let cfg = deps.cfg().await;
    if cfg.agents_manage_chats {
        return None;
    }
    if switches_on {
        return Some(
            "Only the person lets agents manage chats, in Settings, General. An agent can't \
             switch it on."
                .into(),
        );
    }
    let chats = match change {
        Change::Starts => {
            return Some(refused(
                "it would start a chat of its own. Start a sub-agent with harness::spawn instead",
            ));
        }
        Change::Chats(chats) => chats,
        Change::Nothing | Change::Unnamed => {
            return Some(refused("the call doesn't say which chat it changes"));
        }
    };
    for chat in chats {
        match is_own(&deps.iii, caller, chat, cfg.session_timeout_ms).await {
            Ok(true) => {}
            Ok(false) => return Some(refused(&format!("{chat} is another chat"))),
            Err(error) => {
                tracing::warn!(chat, %error, "could not read who started a chat");
                return Some(refused(&format!(
                    "whose sub-agent {chat} is could not be read just now"
                )));
            }
        }
    }
    None
}

fn refused(why: &str) -> String {
    format!(
        "Not done: {why}. An agent changes only its own chat and the sub-agents it started, unless \
         the person switches on \"Let agents manage chats\" in Settings, General. Don't look for \
         another way. If it is needed, tell the person."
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
    for _ in 0..MOST_STEPS {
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
mod tests;
