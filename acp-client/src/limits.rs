//! A conversation with limits (chat-harnesses Part 9, H53, H56): its iii
//! functions are the harness's to allow, ask about or refuse, by lists the
//! person's client sent with it, which the harness keeps; each turn of it
//! carries `limited: true`.
//!
//! They hold an agent that asks before a command that can reach the engine,
//! in the modes [`crate::builtin::Builtin::asks_in`] names; only Codex has
//! some. There:
//!
//! - The conversation runs in one of those modes, whatever the settings or a
//!   pick in the chat say, or its turn fails (`Turn::apply_options`).
//! - `auto_allow` allows nothing. A request to run a command that calls iii
//!   is answered as `harness::limits::check` says; anything else is a card.
//! - No card has the agent's own "always" options, whatever it is about:
//!   Codex keeps some as rules for every conversation (commands that start
//!   with `bash -c`, a host its commands may reach), and never asks about
//!   what calls iii behind one again. The card of a command that calls iii
//!   has the harness's "Always allow this here" where the harness gives one.
//! - More access for a whole turn or longer is refused: a yes holds for one
//!   command.
//! - Its shell has this worker's engine as `III_URL`, or its turn fails:
//!   without it the iii command line follows a `worker-compose.yaml` of the
//!   folder.
//! - A message no person wrote (a notification, another agent's) is never a
//!   command of the agent's (`/logout`).
//! - A process that ran before the limits is replaced: a shell it left
//!   running outside its sandbox would go round them.
//! - None of the person's own rules in Codex lets it past them (`rules.rs`),
//!   or its turn fails; the description says no `limits` meanwhile.
//!
//! They don't hold what a script or a test runs by itself, once the person or
//! a rule of theirs allows it; what a hook of theirs allows; nor what the
//! agent's MCP servers do.

use serde_json::{Value, json};

use crate::host::Host;
use crate::permission::{self, Card};

const CHECK_FN: &str = "harness::limits::check";
const ALWAYS_FN: &str = "harness::limits::always";
const TIMEOUT_MS: u64 = 5_000;
/// The harness's own code for a message that nothing would hold to them.
pub(crate) const NOT_HELD_CODE: &str = "limits_not_held";

/// What the harness says of the command the agent asks to run.
pub(crate) enum Said {
    Allow,
    /// Why, for the person.
    Deny(String),
    /// The person is asked; the harness's answer, for the card.
    Ask(Value),
}

/// The command a request's `tool_call` asks to run, as a shell reads it: one
/// text, or a list of words. `Some(None)` when it is neither.
pub(crate) fn command_of(tool_call: &Value) -> Option<Option<String>> {
    match tool_call.pointer("/rawInput/command")? {
        Value::Null => None,
        Value::String(command) => Some(Some(command.clone())),
        Value::Array(words) => {
            let words: Option<Vec<&str>> = words.iter().map(Value::as_str).collect();
            Some(words.and_then(|words| line(&words)))
        }
        _ => Some(None),
    }
}

/// `words` as one line. The shell the agent runs its line in is the agent's
/// (`["bash", "-lc", line]`): the line is what it wrote.
fn line(words: &[&str]) -> Option<String> {
    if let [shell, flag, line] = words
        && ["bash", "sh", "zsh"].contains(&shell.rsplit('/').next().unwrap_or(shell))
        && ["-c", "-lc"].contains(flag)
    {
        return Some(line.to_string());
    }
    let quoted = words.iter().map(|word| {
        let mut out = String::from('"');
        for c in word.chars() {
            if "\"\\$`".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
        out + "\""
    });
    let quoted: Vec<String> = quoted.collect();
    (!quoted.is_empty()).then(|| quoted.join(" "))
}

/// Whether the request asks for more access and not for one command. Codex
/// marks a yes for the whole turn as "once", so it is known by what it asks.
pub(crate) fn asks_for_access(params: &Value) -> bool {
    let wanted = params.pointer("/toolCall/rawInput/permissions");
    wanted.is_some_and(|wanted| !wanted.is_null())
}

/// What the limits of `session_id` say of the request `params`; `None` when
/// it runs no command that calls iii. With no answer, the person is asked.
pub(crate) async fn say(host: &dyn Host, session_id: &str, params: &Value) -> Option<Said> {
    if asks_for_access(params) {
        return Some(Said::Deny(
            "In this conversation a yes holds for one command.".into(),
        ));
    }
    let Some(command) = command_of(&params["toolCall"])? else {
        return Some(Said::Ask(Value::Null));
    };
    let payload = json!({"session_id": session_id, "command": command});
    let said = match host.call(CHECK_FN, payload, TIMEOUT_MS).await {
        Ok(said) => said,
        Err(error) => {
            tracing::warn!(session_id, %error, "the harness did not say what the conversation's limits allow; the person is asked");
            Value::Null
        }
    };
    if said["calls_iii"] == false {
        return None;
    }
    Some(match said["decision"].as_str() {
        Some("allow") => Said::Allow,
        Some("deny") => {
            let reason = said["reason"].as_str();
            Said::Deny(reason.unwrap_or("This conversation may not run it.").into())
        }
        _ => Said::Ask(said),
    })
}

/// The card for the request `params`: the agent's "once" and "no", and the
/// harness's own "always" where it gives one in `said`, its answer for the
/// command (null for a request that calls nothing of iii's).
pub(crate) fn card(params: &Value, name: &str, said: &Value) -> Option<Card> {
    let mut params = params.clone();
    if let Some(options) = params["options"].as_array_mut() {
        options.retain(|option| option["kind"] != "allow_always");
    }
    let once = permission::allow_once_option(&params);
    let mut card = permission::card(&params, name)?;
    if let (Some(once), Some(label)) = (once, said["choice"]["label"].as_str()) {
        let keep = json!({"function_id": said["function_id"], "namespace": said["namespace"]});
        card.offer_here(label, said["choice"]["rule"]["plain"].as_str(), once, keep);
    }
    Some(card)
}

/// Has the harness keep the person's "always" for the function `keep` names
/// ([`Card::keeps`]).
pub(crate) async fn allow_here(host: &dyn Host, session_id: &str, keep: &Value) {
    let mut payload = keep.clone();
    payload["session_id"] = json!(session_id);
    if let Err(error) = host.call(ALWAYS_FN, payload, TIMEOUT_MS).await {
        tracing::warn!(session_id, %error, "the harness did not keep what the person always allows here; it asks again next time");
    }
}
