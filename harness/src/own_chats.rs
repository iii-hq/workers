//! Which chats an agent may send to, start, stop, retry and archive.
//!
//! Its own and those of the sub-agents it started. Every other chat only when
//! the person lets agents manage chats (`agents_manage_chats` in the chat
//! settings, off by default). Off is a refusal in every mode, never a question:
//! it is checked before the hooks that ask a person, and again on the arguments
//! as they left them.
//!
//! What a chat holds is the person's either way
//! ([`crate::limits::persons_only`], asked first). Reading a chat is not
//! covered.

use iii_sdk::IIIClient;
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::limits::{calls_inside, function_of};

/// Who started a sub-agent: `harness_started_by/<its session>` is
/// `{ session_id, child }`. A private scope: only the harness writes it.
pub const SCOPE: &str = "harness_started_by";

/// How many sub-agents of sub-agents are followed up to the caller.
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
    /// Something, to a chat that can't be told from what the call is given.
    Unnamed,
}

/// What a call does to a chat, also one named with its machine before it
/// (`laptop::session::archive`).
fn change(function_id: &str, arguments: &Value) -> Change {
    let harness = function_of("harness::", function_id);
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

/// Everything a call does to chats, itself and by the calls in what it is given
/// (a pipe's steps, an `iii call` in a shell).
fn changes(function_id: &str, arguments: &Value) -> Vec<Change> {
    let inside = calls_inside(function_id, arguments).into_iter();
    let inside =
        inside.map(
            |(function_id, arguments, open)| match change(&function_id, &arguments) {
                Change::Chat(_) if open => Change::Unnamed,
                change => change,
            },
        );
    std::iter::once(change(function_id, arguments))
        .chain(inside)
        .filter(|change| *change != Change::Nothing)
        .collect()
}

/// Why an agent in the chat `caller` may not make this call, in words for it;
/// `None` when it may, or when the call does nothing to a chat.
pub(crate) async fn refusal(
    deps: &Deps,
    function_id: &str,
    arguments: &Value,
    caller: &str,
) -> Option<String> {
    let changes = changes(function_id, arguments);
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
                    "it would start a chat of its own. Start a sub-agent with harness::spawn instead",
                ));
            }
            Change::Unnamed => return Some(refused("the call doesn't say for certain which chat")),
            Change::Chat(chat) => chat,
        };
        match is_own(&deps.iii, caller, &chat, cfg.session_timeout_ms).await {
            Ok(true) => {}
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
    format!(
        "Not done: {why}. An agent sends to, stops, retries and archives only its own chat and the \
         sub-agents it started, unless the person switches on \"Let agents manage chats\" in \
         Settings, General. Don't look for another way. If it is needed, tell the person."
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
pub(crate) mod tests;
