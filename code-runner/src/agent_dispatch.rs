//! Guest requests use this worker's bus authority. Keep operator credentials
//! and private state out of that delegation, including fire-and-forget calls
//! and observers. This is a host-bridge restriction, not an engine-wide
//! sandbox or ACL.

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

/// The secrets worker's metadata reads (masked hints, fingerprints, never a
/// value). The rest grant access, resolve a value or change a credential.
const SECRETS_READS: &[&str] = &[
    "secrets::list",
    "secrets::get",
    "secrets::status",
    "secrets::detect",
];

/// The harness checks what an agent's schedule calls where the agent calls
/// these, from its turn. A guest's call carries no session, so the schedule
/// would run unchecked, with the cron worker's authority.
const SCHEDULE_CALLS: [&str; 4] = [
    "cron::schedules::create",
    "cron::schedules::update",
    "cron::schedules::resume",
    "cron::schedules::run",
];

/// The rest of the cron worker's calls about schedules answer with them,
/// whoever they belong to: the harness takes out what is another
/// conversation's where an agent calls them, from its turn. These two answer
/// with ids and times.
const SCHEDULE_IDS_ONLY: [&str; 2] = ["cron::schedules::fires", "cron::schedules::delete"];

/// They call the `function_id` in their payload, with their worker's
/// authority.
const CARRIERS: [&str; 4] = [
    "engine::queue::enqueue",
    "bridge.invoke",
    "bridge.invoke_async",
    "gantry::middleware",
];

/// Whether `function_id` is one of `ids`, bare or under a machine prefix.
fn is_any(function_id: &str, ids: &[&str]) -> bool {
    ids.iter().any(|id| {
        function_id
            .strip_suffix(id)
            .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with("::"))
    })
}

/// Whether `function_id` starts with one of `prefixes`, bare or under a
/// machine prefix.
fn is_under(function_id: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        function_id
            .match_indices(prefix)
            .any(|(at, _)| at == 0 || function_id[..at].ends_with("::"))
    })
}

fn validate_function(function_id: &str) -> Result<(), String> {
    if is_any(function_id, &SCHEDULE_CALLS) {
        return Err(format!(
            "`{function_id}` is not available through code-runner: what the schedule calls is \
             checked against what the session may call itself. Call it from the turn"
        ));
    }
    if is_under(function_id, &["cron::schedules::", "cron::runs::"])
        && !is_any(function_id, &SCHEDULE_IDS_ONLY)
    {
        return Err(format!(
            "`{function_id}` is not available through code-runner: it would answer what other \
             conversations' schedules are called with. Call it from the turn"
        ));
    }
    // It lists every session's observers for a caller that names none, and a
    // guest's call names whichever it likes.
    if function_id == "harness::observers::list" {
        return Err(format!(
            "`{function_id}` is not available through code-runner: call it from the turn, where \
             it lists this conversation's own observers"
        ));
    }
    // Match the harness agent-call boundary. Scope guards on private state do
    // not authenticate the caller, and `internal` metadata is not authorization.
    //
    // `engine::observers::dispose` is here because every guest shares this
    // worker's one connection, and the engine lets the connection that
    // created an observer dispose it: through a raw call, one tenant could
    // remove another's observers, or this worker's own. A guest disposes its
    // own observers through the handle `iii.observe` returned.
    if function_id == "state::claim-namespace"
        || function_id == "engine::observers::dispose"
        || (function_id.starts_with("secrets::") && !SECRETS_READS.contains(&function_id))
        // Another harness's turn controls (a message typed into its running
        // turn included), release, the adoption of a session and the list of
        // its agent's sessions, its background shells and monitors (read and
        // stopped from the person's tray, H26), the options a person picked for
        // its chat (a guest must not loosen them), the calls its worker makes
        // back, the switch, the write behind it and the hand-off text: a
        // guest must not drive an agent that runs with its own permissions,
        // or move a chat.
        || [
            "::harness::turn",
            "::harness::cancel",
            "::harness::answer",
            "::harness::steer",
            "::harness::release",
            "::harness::adopt",
            "::harness::sessions",
            "::background::list",
            "::background::read",
            "::background::stop",
            "::background::on-changed",
            "::harness::options::get",
            "::harness::options::set",
            "::harness::options::reset",
            "::harness::options::on-changed",
        ]
            .iter()
            .any(|suffix| function_id.ends_with(suffix))
        || function_id == "harness::turn::report"
        || function_id == "harness::ask::open"
        // A card answer reaches `<ns>::harness::answer` one hop later.
        || function_id == "harness::ask::answer"
        || function_id == "harness::switch"
        || function_id == "session::set-harness"
        || function_id == "kanban::question::answer"
        || is_under(
            function_id,
            &[
                "harness::state::",
                // The schedules cron keeps: one written there runs with no check.
                "cron::state::",
                // The cron worker's side of a schedule an agent made.
                "harness::schedules::",
                // `call` runs a function as any session, and `resolve` lets go
                // a call that waits for the person.
                "harness::function::",
            ],
        )
        || [
            "harness::handoff::",
            "provider::openai-codex::login::",
            "provider::openai-codex::auth::",
            "provider-openai-codex::state::",
            "mcp-client::",
            // `acp-client::agents::probe` starts processes.
            "acp-client::",
            // provider-claude-code's Chat harness: the observer that ends a
            // conversation's background session, the list of its terminals.
            "claude-code::",
            // An import with `continue_in`, and an attach, make the ADE call
            // `<ns>::harness::adopt` one hop later.
            "ade::conversations::",
        ]
        .iter()
        .any(|prefix| function_id.starts_with(prefix))
    {
        return Err(format!(
            "operator-only function `{function_id}` is not available through code-runner"
        ));
    }
    Ok(())
}

/// Vet a guest observer. Observing an operator-only function would hand its
/// inputs and outputs to a target the guest chose; targeting one would run
/// it with every call the guest's source makes.
pub(crate) fn validate_observe(source: &str, target: &str) -> Result<(), String> {
    validate_function(source)?;
    validate_observer_call(target)
}

/// Vet a guest's call through an observer, by the target its creator chose.
/// A `harness::send` target is refused with no send check: the engine runs it
/// in the namespace the observer's creator chose and does not disclose, so a
/// `session::get` from here could read the wrong store.
pub fn validate_observer_call(target: &str) -> Result<(), String> {
    validate_function(target)?;
    // A target receives what its source captured, which a guest that owns the
    // source chooses and this worker never sees: no send check could run.
    if target == SEND_ID {
        return Err(format!(
            "`{SEND_ID}` is not available through code-runner as an observer target: the \
             conversation it would send to could run in another harness, and an agent cannot \
             send to one"
        ));
    }
    if is_any(target, &CARRIERS) {
        return Err(format!(
            "`{target}` is not available through code-runner as an observer target: the function \
             it would call could be one a guest may not"
        ));
    }
    if CONFIG_WRITES.contains(&target) {
        return Err(format!(
            "`{target}` is not available through code-runner as an observer target: the entry \
             it would write could be `{ACP_CLIENT_ENTRY}`, which chooses the commands acp-client \
             starts on the host"
        ));
    }
    Ok(())
}

pub(crate) fn validate_call(function_id: &str) -> Result<(), String> {
    validate_function(function_id)
}

const SEND_ID: &str = "harness::send";

/// The configuration worker's writes; it has no delete.
const CONFIG_WRITES: [&str; 4] = [
    "configuration::set",
    "configuration::register",
    "configuration::ensure",
    "configuration::migrate",
];

/// The entries a configuration write changes: `migrate` replaces `to_id` with
/// `from_id`'s entry and archives `from_id`.
fn written_entries(function_id: &str) -> &'static [&'static str] {
    if function_id == "configuration::migrate" {
        &["from_id", "to_id"]
    } else {
        &["id"]
    }
}

/// Its value names the commands acp-client starts on the host, outside any
/// sandbox, so writing it is the operator's alone. Under Compose the entry is
/// `<namespace>-acp-client` (acp-client reads `III_CONFIG_NAME`).
const ACP_CLIENT_ENTRY: &str = "acp-client";

fn is_acp_client_entry(id: &str) -> bool {
    id.strip_suffix(ACP_CLIENT_ENTRY)
        .is_some_and(|namespace| namespace.is_empty() || namespace.ends_with('-'))
}

/// [`validate_call`] for a call whose payload is in hand: a guest's
/// `harness::send` also passes [`guest_send_check`], whose one read is
/// bounded by the guest's own timeout.
pub(crate) async fn validate_guest_call(
    iii: &IIIClient,
    function_id: &str,
    payload: &Value,
    timeout_ms: u64,
) -> Result<(), String> {
    validate_call(function_id)?;
    // What a carrier calls is the guest's call too. A carrier in it is refused
    // whatever it holds, so nothing below the first has to be read.
    if is_any(function_id, &CARRIERS)
        && let Some(carried) = payload.get("function_id").and_then(Value::as_str)
    {
        validate_function(carried)?;
        if is_any(carried, &CARRIERS) {
            return Err(format!(
                "`{function_id}` of `{carried}` is not available through code-runner: the \
                 function that one would call could be one a guest may not"
            ));
        }
    }
    if CONFIG_WRITES.contains(&function_id)
        && written_entries(function_id).iter().any(|key| {
            payload
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(is_acp_client_entry)
        })
    {
        return Err(format!(
            "`{function_id}` of the `{ACP_CLIENT_ENTRY}` entry is not available through \
             code-runner: that entry chooses the commands acp-client starts on the host, so only \
             the operator writes it"
        ));
    }
    if function_id != SEND_ID {
        return Ok(());
    }
    guest_send_check(payload, |session_id| async move {
        iii.call(CallRequest {
            function_id: "session::get".into(),
            payload: json!({ "session_id": session_id }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .map_err(|e| e.to_string())
    })
    .await
}

/// The harness's rule for an agent's `harness::send` (`agent_send_refusal` in
/// `harness/src/functions/observe.rs`), for a guest's: the request's
/// `harness`, else the stored harness of its `session_id`, must be iii. The
/// harness creates a session that does not exist as an iii one; a read that
/// fails refuses. `read_session` answers `session::get` for one session id.
pub async fn guest_send_check<F, Fut>(payload: &Value, read_session: F) -> Result<(), String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    if let Some(harness) = foreign(payload.get("harness").and_then(Value::as_str)) {
        return Err(send_refusal(harness));
    }
    let Some(target) = payload
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    else {
        return Ok(());
    };
    let unchecked = |reason: String| {
        format!(
            "`{SEND_ID}` to session {target} is not available through code-runner: the \
             session's harness could not be checked ({reason})"
        )
    };
    let response = read_session(target.to_string()).await.map_err(unchecked)?;
    if response.is_null() {
        return Ok(());
    }
    let stored = match response
        .get("meta")
        .filter(|meta| meta.is_object())
        .map(|meta| meta.get("harness"))
    {
        Some(None | Some(Value::Null)) => None,
        Some(Some(Value::String(harness))) => Some(harness.as_str()),
        _ => return Err(unchecked("session::get returned malformed metadata".into())),
    };
    foreign(stored).map_or(Ok(()), |harness| Err(send_refusal(harness)))
}

/// A harness that is set, not empty and not iii. Copied from
/// `agent_send_refusal_for` in `harness/src/functions/observe.rs`.
fn foreign(harness: Option<&str>) -> Option<&str> {
    harness.filter(|h| !h.is_empty() && *h != "iii")
}

fn send_refusal(harness: &str) -> String {
    format!(
        "`{SEND_ID}` is not available through code-runner for this conversation: an agent \
         cannot send to a conversation that runs in another harness ({harness})"
    )
}
