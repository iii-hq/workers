//! Tools for the chats on this engine: list projects and chats, read one,
//! wait until it needs somebody. Each is a few calls to `session-manager` and
//! the harness, shaped for an agent that knows neither.
//!
//! What a caller may see is its endpoint's to say ([`May`]): it is asked when a
//! chat is opened ([`chat::Records::open`]) and for every row of a list. An
//! endpoint that limits its callers to some chats has one place to ask.

mod chat;
mod list;
mod may;
mod pages;
mod read;
mod wait;
mod watch;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::bus::{Bus, BusError};
use crate::sessions::Observe;
pub use may::{Access, Answer, Everything, May};
pub use pages::Pages;
pub use wait::MAX_WAIT_MS;
pub use watch::Waits;

pub const TOOL_NAMES: [&str; 4] = [
    "iii_project_list",
    "iii_chat_list",
    "iii_chat_read",
    "iii_chat_wait",
];

/// What the server's instructions add when all of them are offered.
pub const INSTRUCTIONS: &str = " For the chats people have in iii use iii_project_list, iii_chat_list and iii_chat_read, and iii_chat_wait until one is done or needs a person.";

/// What the tools run against.
pub struct Env<'a, B, M> {
    pub bus: &'a B,
    pub waits: &'a Waits,
    pub pages: &'a Pages,
    /// The function the wait's observers target.
    pub sink: &'a str,
    pub may: &'a M,
    /// Longest wait this endpoint can hold a request for.
    pub max_wait_ms: u64,
}

/// The tools as `tools/list` shows them. No description names another tool:
/// each can be offered alone. `max_wait_ms` as in [`Env`].
pub fn tools(max_wait_ms: u64) -> Vec<Value> {
    let tool =
        |name: &str, title: &str, description: &str, properties: Value, required: &[&str]| {
            json!({
                "name": name,
                "description": description,
                "inputSchema": {
                    "type": "object",
                    "properties": properties,
                    "required": required,
                    "additionalProperties": false
                },
                "annotations": { "title": title, "readOnlyHint": true, "openWorldHint": false }
            })
        };
    let chat_id = json!({ "type": "string", "description": "The chat's id." });
    vec![
        tool(
            "iii_project_list",
            "List iii projects",
            "List the projects in iii: a project's id, its name and the names of its folders.",
            json!({}),
            &[],
        ),
        tool(
            "iii_chat_list",
            "List iii chats",
            "List the chats in iii, last changed first: id, title, project and status (idle, working, done or error). Leaves out sub-agents and archived chats unless asked. For the next page, pass next_cursor as cursor with the same filters.",
            json!({
                "project_id": { "type": "string", "description": "Only this project's chats." },
                "status": { "type": "string", "enum": ["idle", "working", "done", "error"] },
                "include_sub_agents": { "type": "boolean", "description": "Default false." },
                "include_archived": { "type": "boolean", "description": "Default false." },
                "limit": { "type": "integer", "minimum": 1, "maximum": list::MAX_LIMIT, "description": "Default 20." },
                "cursor": { "type": "string" }
            }),
            &[],
        ),
        tool(
            "iii_chat_read",
            "Read an iii chat",
            "Read a chat's newest messages, oldest first. A function call shows as its name and whether it worked, without its result. The roles notification and iii are messages iii wrote to the agent itself, not a person; their text is left out. still_writing: the message is not finished. If older is set, pass it as before for the page before. If a message has next_text_offset, its text goes on: pass its entry_id and that text_offset.",
            json!({
                "chat_id": chat_id,
                "limit": { "type": "integer", "minimum": 1, "maximum": read::MAX_LIMIT, "description": "Steps of the conversation; a run of function calls counts once. Default 20." },
                "before": { "type": "string", "description": "Read what came before this entry_id." },
                "entry_id": { "type": "string", "description": "Read only this message." },
                "text_offset": { "type": "integer", "minimum": 0, "description": "With entry_id: start its text here." },
                "max_chars": { "type": "integer", "minimum": read::MIN_CHARS, "maximum": read::MAX_CHARS, "description": "Longest text per message. Default 4000." }
            }),
            &["chat_id"],
        ),
        tool(
            "iii_chat_wait",
            "Wait for an iii chat",
            "Wait until a chat's turn ends or it needs a person, and say which. state is done (with reply), failed, stopped, idle (no turn yet), needs_person or still_working. still_working: the time ran out, call again. done with goes_on_by_itself: the time ran out between two turns, and something it waits for, such as a sub-agent, starts the next: call again for the end. stop_reason max_turns: it ran out of steps. needs_person: tell the person what it waits for; only they can decide, in iii.",
            json!({
                "chat_id": chat_id,
                "wait_ms": { "type": "integer", "minimum": 0, "maximum": max_wait_ms, "description": "Default 20000. 0 does not wait." }
            }),
            &["chat_id"],
        ),
    ]
}

/// `None` for a tool that is not one of these.
pub async fn call<B: Bus + Observe, M: May>(
    env: &Env<'_, B, M>,
    name: &str,
    args: &Value,
) -> Option<Result<Value, String>> {
    Some(match name {
        "iii_project_list" => list::projects(env.bus).await,
        "iii_chat_list" => match parse(args) {
            Ok(args) => list::chats(env, args).await,
            Err(e) => Err(e),
        },
        "iii_chat_read" => match parse(args) {
            Ok(args) => read::read(env, args).await,
            Err(e) => Err(e),
        },
        "iii_chat_wait" => match parse(args) {
            Ok(args) => wait::wait(env, args).await,
            Err(e) => Err(e),
        },
        _ => return None,
    })
}

fn parse<T: DeserializeOwned>(args: &Value) -> Result<T, String> {
    serde_json::from_value(args.clone()).map_err(|e| format!("bad arguments: {e}"))
}

fn within(name: &str, value: Option<u64>, default: u64, min: u64, max: u64) -> Result<u64, String> {
    let value = value.unwrap_or(default);
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(format!("{name} must be between {min} and {max}"))
    }
}

/// Longest a call behind a tool may take: a wait's last look has to fit before
/// the http worker gives the request up.
const CALL_TIMEOUT_MS: u64 = 4_000;

/// Call `function_id` of `worker`.
async fn ask<B: Bus>(
    bus: &B,
    worker: &str,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    bus.call(function_id, payload, Some(CALL_TIMEOUT_MS))
        .await
        .map_err(|e| explain(worker, function_id, e))
}

/// At most `max` characters of `text`.
fn short(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// An engine error in words an agent can act on.
fn explain(worker: &str, function_id: &str, e: BusError) -> String {
    if e.is_missing_function() {
        format!("`{function_id}` is not on this engine: is the {worker} worker running?")
    } else {
        e.to_string()
    }
}

#[cfg(test)]
mod tests;
