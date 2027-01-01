//! Which chat a call to this worker comes from.

use iii_calling_chat::{Call, SESSION_STAMP, calling_chat};
use iii_sdk::errors::Error;
use serde_json::Value;

/// The chat this call comes from by the harness's word, `None` for a console
/// page, a person or a shell.
///
/// Call it in the handler's task: a spawned one has no invocation.
pub(crate) fn calling() -> Option<String> {
    let call = iii_sdk::current_invocation();
    let stamp = call
        .as_ref()
        .and_then(|call| call.metadata.as_ref()?.get(SESSION_STAMP)?.as_str());
    calling_chat(Call {
        stamp,
        baggage: call.as_ref().and_then(|call| call.baggage.as_deref()),
        input: None,
    })
}

/// [`calling`], for a function the harness also puts the session on: `stamped`
/// is its `session_id`. The harness overwrites that only in a turn's own call; in
/// an observer's or in a pipe's step the agent can write any chat there. So what
/// the call itself says goes first.
pub(crate) fn caller(stamped: Option<&str>) -> Option<String> {
    calling().or_else(|| {
        stamped
            .map(str::trim)
            .filter(|session| !session.is_empty())
            .map(str::to_string)
    })
}

/// Beside [`SESSION_STAMP`] on a call that chat's agent made itself
/// (`AGENT_STAMP` in `harness/src/clients/engine.rs`).
const AGENT_STAMP: &str = "__harness_agent_call";

/// The worker that registers this is the harness.
const HARNESS_FN: &str = "harness::send";

/// The chat whose own turn makes this call, for `shell::servers::stop-own`: the
/// one its metadata names, when the harness itself makes the call. An observer's
/// activation is nobody's turn.
///
/// Who calls, the engine says: the connection's id and its name. `worker_info`
/// asks it (`engine::workers::info`) which connection has that name in this
/// worker's namespace, and what it registered. The name alone is no proof, a
/// worker of another namespace may have it too. An engine that doesn't say who
/// calls (before 0.25) leaves it at `None`. `Err`: the engine didn't answer.
///
/// Call it in the handler's task: a spawned one has no invocation.
pub(crate) async fn own_turn<Answer>(
    worker_info: impl FnOnce(String) -> Answer,
) -> Result<Option<String>, Error>
where
    Answer: Future<Output = Result<Value, Error>>,
{
    let Some((chat, connection, name)) = named_turn() else {
        return Ok(None);
    };
    match worker_info(name).await {
        Ok(info) => Ok(is_harness(&info, &connection).then_some(chat)),
        // Nobody has that name there.
        Err(Error::Remote { code, .. }) if code.eq_ignore_ascii_case("not_found") => Ok(None),
        Err(error) => Err(error),
    }
}

/// The chat this call names as its own, with the id and the name of the
/// connection it came from.
fn named_turn() -> Option<(String, String, String)> {
    let call = iii_sdk::current_invocation().filter(|call| call.activation.is_none())?;
    let metadata = call.metadata?;
    // A call for a chat that somebody else asked for lacks the second mark.
    if metadata.get(AGENT_STAMP) != Some(&Value::Bool(true)) {
        return None;
    }
    let chat = metadata.get(SESSION_STAMP)?.as_str()?.to_string();
    let caller = call.caller?;
    Some((chat, caller.worker_id?, caller.worker_name?)).filter(|(chat, ..)| !chat.is_empty())
}

/// Whether `info` is of `connection`, and that one registered the harness's own
/// functions.
fn is_harness(info: &Value, connection: &str) -> bool {
    let mut functions = info["functions"].as_array().into_iter().flatten();
    info["worker"]["id"] == connection && functions.any(|it| it["function_id"] == HARNESS_FN)
}
