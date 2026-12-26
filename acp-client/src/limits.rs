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
//! - The card of a command that calls iii has none of the agent's own
//!   "always" options: Codex keeps some of those as rules for every
//!   conversation, and never asks about such a command again. It has the
//!   harness's "Always allow this here" where the harness gives one.
//! - A process that ran before the limits is replaced: a shell it left
//!   running outside its sandbox would go round them.
//!
//! They don't hold what the agent's own rules let run outside its sandbox
//! with no request, nor what its MCP servers do.

use serde_json::{Value, json};

use crate::host::Host;
use crate::permission::{self, Card};

const CHECK_FN: &str = "harness::limits::check";
const ALWAYS_FN: &str = "harness::limits::always";
const TIMEOUT_MS: u64 = 5_000;

/// What the harness says of the command the agent asks to run.
pub(crate) enum Said {
    Allow,
    /// Why, for the person.
    Deny(String),
    /// The person is asked; the harness's answer, for the card.
    Ask(Value),
}

/// What the limits of `session_id` say of the request `params`; `None` when
/// it runs no command that calls iii. With no answer, the person is asked.
pub(crate) async fn say(host: &dyn Host, session_id: &str, params: &Value) -> Option<Said> {
    let command = params.pointer("/toolCall/rawInput/command")?.as_str()?;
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

/// The card for the request `params`, whose command the harness said `said`
/// of: the agent's "once" and "no", and the harness's own "always".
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
