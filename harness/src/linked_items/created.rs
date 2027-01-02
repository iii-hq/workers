//! Links the pull requests and issues that a chat's agent, or a sub-agent of it, opened:
//! `github::pr::create` and its like, and `gh pr create` or `glab mr create`
//! in a shell, of iii's agents and of other harnesses' alike.
//!
//! Read from the call's result once it is in the transcript
//! (`session::on-message-added`): every harness writes there, and a held or
//! replayed call too. So a call or a turn never waits for this and never
//! fails with it, and the same result twice links nothing twice. An event
//! that gets lost links nothing.
//!
//! [`created_in`] is the one rule: `harness::context-items` asks it too.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::RegisterFunction;
use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::ended::{End, may_have_failed};
use super::item::{LinkedItem, PULL_REQUEST};
use super::{change, refresh, shell};
use crate::clients::session::{NEEDS_MERGE, SessionClient};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::observed::Delivered;
use crate::text::one_line;
use crate::types::message::AgentMessage;

/// The observer's target.
pub const ON_RESULT_ID: &str = "harness::links::on-function-result";

mod observer;
#[cfg(test)]
mod tests;

/// Released workers may not yet declare `linked_items.creates`.
const LEGACY: [&str; 5] = [
    "github::pr::create",
    "gitlab::mr::create",
    "bitbucket::pr::create",
    "forgejo::pr::create",
    "gitea::pr::create",
];
const EXEC: &str = "shell::exec";
/// `gh` with any words.
const GITHUB_EXEC: &str = "github::exec";
/// Its result has a background job's command and output.
const JOB_STATUS: &str = "shell::status";
/// A command that an agent of acp-client ran, Codex and Claude Code among them.
const AGENT_EXECUTE: &str = "agent::execute";
/// The same in a chat that Claude Code's own worker writes, and in one of Pi's.
const CLAUDE_CODE_BASH: &str = "claude-code::Bash";
const PI_BASH: &str = "pi::bash";
const SHELL_FUNCTIONS: [&str; 6] = [
    EXEC,
    GITHUB_EXEC,
    JOB_STATUS,
    AGENT_EXECUTE,
    CLAUDE_CODE_BASH,
    PI_BASH,
];

/// How far above its result a call is looked for: past the results of the
/// calls made with it, and what was said meanwhile.
const MAX_ABOVE: usize = 64;

// ── the rule ──

/// The command a call runs in a shell, when it can open a pull request.
pub(crate) fn command_of(function_id: &str, arguments: &Value) -> Option<String> {
    let command = match function_id {
        EXEC => match arguments["args"].as_array() {
            Some(args) => command_line(std::iter::once(&arguments["command"]).chain(args)),
            None => arguments["command"].as_str()?.to_string(),
        },
        GITHUB_EXEC => {
            let gh = json!("gh");
            command_line(std::iter::once(&gh).chain(arguments["args"].as_array()?))
        }
        CLAUDE_CODE_BASH | PI_BASH => arguments["command"].as_str()?.to_string(),
        AGENT_EXECUTE => {
            // Antigravity's word for it is the second.
            let input = &arguments["input"];
            match input.get("command").or_else(|| input.get("CommandLine"))? {
                Value::Array(words) => command_line(words),
                command => command.as_str()?.to_string(),
            }
        }
        _ => return None,
    };
    shell::mentions_create(&command).then_some(command)
}

/// Words given one by one, as a shell would have to be told them.
fn command_line<'a>(words: impl IntoIterator<Item = &'a Value>) -> String {
    let plain = |word: &str| {
        !word.is_empty()
            && word
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_./=:@%+,".contains(&b))
    };
    let words = words.into_iter().filter_map(Value::as_str);
    let quoted: Vec<String> = words
        .map(|word| {
            if plain(word) {
                word.to_string()
            } else {
                format!("'{}'", word.replace('\'', r"'\''"))
            }
        })
        .collect();
    quoted.join(" ")
}

/// The items that the call of a function result opened. `command` is
/// the call's [`command_of`]; the results of the other functions say enough.
pub(crate) fn created_in(
    result: &Value,
    command: Option<&str>,
    creators: &BTreeSet<String>,
) -> Vec<LinkedItem> {
    let function_id = result["function_id"].as_str().unwrap_or_default();
    let details = &result["details"];
    if result["is_error"] == true {
        return Vec::new();
    }
    if !SHELL_FUNCTIONS.contains(&function_id)
        && (LEGACY.contains(&function_id) || creators.contains(function_id))
        && let Some((provider, _)) = function_id.split_once("::")
    {
        return opened_by(provider, result)
            .filter(|item| item.kind == PULL_REQUEST || creators.contains(function_id))
            .into_iter()
            .collect();
    }
    match (function_id, command) {
        (EXEC | GITHUB_EXEC, Some(command)) => printed(command, details),
        (JOB_STATUS, _) if details["job"]["status"] != "running" => {
            let job = &details["job"];
            let command = command_line(job["argv"].as_array().into_iter().flatten());
            printed(&command, job)
        }
        (AGENT_EXECUTE | CLAUDE_CODE_BASH | PI_BASH, Some(command)) => {
            // These say of a command that failed that the call did: see above.
            opened(command, End::Well, &text_of(result), "")
        }
        _ => Vec::new(),
    }
}

/// What `command` opened, by its two streams and the code it ended with: none
/// when it was killed.
fn printed(command: &str, ended: &Value) -> Vec<LinkedItem> {
    let end = match ended.get("exit_code") {
        Some(Value::Null) => End::Killed,
        Some(code) if code.as_i64() != Some(0) => End::Badly,
        _ => End::Well,
    };
    let of = |stream: &str| ended[stream].as_str().unwrap_or_default();
    opened(command, end, of("stdout"), of("stderr"))
}

/// The pull requests in `output` that `command` opened, and nothing else
/// printed.
fn opened(command: &str, end: End, output: &str, errors: &str) -> Vec<LinkedItem> {
    let created = shell::created_by(command, output, errors);
    if created.is_empty() || may_have_failed(command, end) {
        return Vec::new();
    }
    created
}

/// Forgejo and Gitea have the same addresses.
fn same_service(one: &str, other: &str) -> bool {
    let forge = |name: &str| matches!(name, "forgejo" | "gitea");
    one == other || (forge(one) && forge(other))
}

/// The one item named in the result's `url`, `web_url`, `output` or text.
/// With several addresses nobody knows which item is new.
fn opened_by(provider: &str, result: &Value) -> Option<LinkedItem> {
    let details = &result["details"];
    if details["unchanged"] == true {
        return None;
    }
    let said = [&details["url"], &details["web_url"], &details["output"]];
    let text = match said.into_iter().find_map(Value::as_str) {
        Some(said) => said.to_string(),
        None => text_of(result),
    };
    let mut opened: Vec<LinkedItem> = text
        .lines()
        .filter_map(|line| shell::item(line, Some(provider)))
        .filter(|item| item.provider == provider)
        // A host that says whose it is goes over the function's word.
        .filter(|item| {
            let host = item.url.as_deref().and_then(|url| shell::item(url, None));
            host.is_none_or(|by_host| same_service(&by_host.provider, provider))
        })
        .collect();
    opened.dedup_by(|a, b| a.id == b.id);
    opened.pop().filter(|_| opened.is_empty())
}

fn text_of(result: &Value) -> String {
    let blocks = result["content"].as_array().into_iter().flatten();
    let texts: Vec<&str> = blocks
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect();
    texts.join("\n")
}

// ── the event ──

/// [`link_created`]. When it can't, the log says so, once an hour for each
/// chat: nobody else would.
pub(super) async fn on_result(deps: &Deps, event: &Value) {
    let creators = deps.functions().await.creators.clone();
    let Err(error) = link_created(deps, event, &creators).await else {
        return;
    };
    let chat = event["session_id"].as_str().unwrap_or_default();
    let function_id = event["message"]["function_id"].as_str().unwrap_or_default();
    let (key, now) = (failures(chat), Instant::now());
    deps.linked_readings.begin(&key, now, Duration::ZERO);
    if deps.linked_readings.tells(&key, now) {
        // What another worker says of an error may hold what it was given.
        let why = match &error {
            HarnessError::InvalidRequest(why) => one_line(why, 300),
            HarnessError::Dependency(why) if why == NEEDS_MERGE => why.clone(),
            other => other.code().to_string(),
        };
        tracing::warn!(session_id = %chat, %function_id, %why, "{NOT_LINKED}");
    } else {
        tracing::debug!(session_id = %chat, %function_id, code = error.code(), "{NOT_LINKED}");
    }
}

/// Where [`super::refresh::Readings`] remember what was told of a chat.
fn failures(chat: &str) -> String {
    format!("linked-items-created:{chat}")
}

const NOT_LINKED: &str = "could not link the item that a call opened to its chat";

/// Link what the call of this function result opened to its chat. `event` is
/// what `session::on-message-added` tells.
async fn link_created(
    deps: &Deps,
    event: &Value,
    creators: &BTreeSet<String>,
) -> Result<(), HarnessError> {
    let result = &event["message"];
    let Some(session_id) = event["session_id"].as_str() else {
        return Ok(());
    };
    let command = if may_have_created(result) {
        let session = deps.session().await;
        call_of(&session, session_id, event).await?
    } else {
        None
    };
    let mut created = created_in(result, command.as_deref(), creators);
    if created.is_empty() {
        return Ok(());
    }
    // The session worker tells old entries again when its store changes.
    let at = event["timestamp"].as_i64();
    let at = at.unwrap_or_else(AgentMessage::now_ms);
    for item in &mut created {
        item.linked_at_ms = at;
    }
    let (chat, _, linked) = change(deps, session_id, |_, links| {
        let before = links.items.len();
        links.link(created)?;
        Ok(links.items.len() > before)
    })
    .await?;
    if linked {
        refresh::soon(deps, &chat);
    }
    Ok(())
}

/// Whether the command of this result is worth a look: it printed a pull
/// request's address. Few do, and every command of every chat passes here.
fn may_have_created(result: &Value) -> bool {
    if result["is_error"] == true {
        return false;
    }
    let names_one = |text: &str| {
        text.lines()
            .any(|line| shell::pull_request(line, None).is_some())
    };
    match result["function_id"].as_str() {
        Some(EXEC | GITHUB_EXEC) => result["details"]["stdout"].as_str().is_some_and(names_one),
        Some(AGENT_EXECUTE | CLAUDE_CODE_BASH | PI_BASH) => names_one(&text_of(result)),
        _ => false,
    }
}

/// The [`command_of`] the call that `event` has the result of.
async fn call_of(
    session: &SessionClient,
    session_id: &str,
    event: &Value,
) -> Result<Option<String>, HarnessError> {
    let Some(call_id) = event["message"]["function_call_id"].as_str() else {
        return Ok(None);
    };
    let mut above = event["parent_id"].as_str().map(str::to_string);
    for _ in 0..MAX_ABOVE {
        let Some(id) = above else { break };
        let Some(entry) = session.entry(session_id, &id).await? else {
            break;
        };
        let blocks = entry["message"]["content"].as_array();
        let call = blocks
            .into_iter()
            .flatten()
            .find(|block| block["type"] == "function_call" && block["id"] == call_id);
        if let Some(call) = call {
            let function_id = call["function_id"].as_str().unwrap_or_default();
            let (target, payload) =
                crate::context_items::call_target(function_id, &call["arguments"]);
            return Ok(command_of(&target, &payload));
        }
        above = entry["parent_id"].as_str().map(str::to_string);
    }
    Ok(None)
}

/// Register [`ON_RESULT_ID`] and observe the results in every transcript.
pub async fn register(deps: &Arc<Deps>) {
    let target_deps = deps.clone();
    deps.iii.register_function(
        ON_RESULT_ID,
        RegisterFunction::new_async(move |delivered: Delivered<Value>| {
            let deps = target_deps.clone();
            async move {
                // Only the engine's delivery: a call could claim any result.
                let activation = iii_sdk::current_invocation()
                    .is_some_and(|invocation| invocation.activation.is_some());
                if let Some(event) = delivered.output.filter(|_| activation) {
                    on_result(&deps, &event).await;
                }
                Ok::<_, Error>(json!({ "ok": activation }))
            }
        })
        .description(
            "Internal: link the items a call created to its chat (the observer target of \
             session::on-message-added).",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
    observer::start(deps).await;
}
