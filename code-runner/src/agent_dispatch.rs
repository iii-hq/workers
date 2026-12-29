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

/// What only the person does in iii cloud: give an agent its work, its words or its power there, deploy, and write.
/// A guest's call carries no agent's mark, so iii-cloud would take it for a screen's. `PERSONS` of
/// `iii-cloud/src/power.rs` without its events, which a guest may observe; iii-cloud's tests compare them.
const IIICLOUD_PERSONS: &[&str] = &[
    "iii-cloud::handoff",
    "iii-cloud::handoff::reach",
    "iii-cloud::handoff::bind",
    "iii-cloud::handoff::stop",
    "iii-cloud::agent::feed",
    "iii-cloud::agent::send",
    "iii-cloud::agent::answer",
    "iii-cloud::deploy",
    "iii-cloud::promote",
    "iii-cloud::api::write",
    "iii-cloud::secret::provide",
    "iii-cloud::secret::generate",
    "iii-cloud::values::save",
    "iii-cloud::values::skip",
    "iii-cloud::problem::skip",
    "iii-cloud::config::import",
    "iii-cloud::override::choose",
    "iii-cloud::project::create",
    "iii-cloud::project::create_environment",
    "iii-cloud::folders",
    "iii-cloud::clone",
    "iii-cloud::project::forget",
    "iii-cloud::disconnect",
    "iii-cloud::check::cancel",
    "iii-cloud::logs::follow",
    "iii-cloud::logs::unfollow",
    "iii-cloud::stream::follow",
    "iii-cloud::stream::unfollow",
    "iii-cloud::alerts::dismiss",
    "iii-cloud::state::reset::dismiss",
    "iii-cloud::ui-content",
    "iii-cloud::native-ui",
];

/// What only the person's app or home itself calls in the home worker, beside
/// all of `home::chat::*` and `home::state::*`.
const HOME_PERSONS: &[&str] = &[
    "home::import",
    "home::here",
    "home::on-engine-change",
    "home::on-session-deleted",
];

/// What only the person does on the board: end a milestone, and say how many
/// agents of a project work at once. A guest's call carries no agent's mark, so
/// kanban would take it for the person's.
const KANBAN_PERSONS: &[&str] = &[
    "kanban::question::answer",
    "kanban::project::agents",
    "kanban::milestone::complete",
    "kanban::milestone::reopen",
    "kanban::milestone::delete",
    // Who works is what the session-manager and the harness say.
    "kanban::working::on-status-changed",
    "kanban::working::on-turn-completed",
];

fn validate_function(function_id: &str) -> Result<(), String> {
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
        || IIICLOUD_PERSONS.contains(&function_id)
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
        // It ends the commands of the conversations it is given, in the
        // person's name.
        || function_id == "shell::kill-session-jobs"
        || function_id.ends_with("::shell::kill-session-jobs")
        || KANBAN_PERSONS.contains(&function_id)
        // The person's word that a conversation's own limits do the asking.
        || function_id == "approval::let-through"
        || HOME_PERSONS.contains(&function_id)
        // What the person picked leads the next palette they open.
        || function_id == "palette::picked"
        || [
            "harness::state::",
            "harness::handoff::",
            // What a conversation asks the person about, what they always
            // allow in it, who runs Home's chat and what it may do: a guest
            // must not say yes in their place.
            "harness::limits::",
            "home::chat::",
            "home::state::",
            // A call that is charged by the minute, and the person's yes to it.
            "voice::talk::",
            "provider::openai-codex::login::",
            "provider::openai-codex::auth::",
            "provider-openai-codex::state::",
            "mcp-client::",
            // `acp-client::agents::probe` starts processes.
            "acp-client::",
            // The target of the shells' notices: it puts a background command
            // in anyone's conversation.
            "harness::background::",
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
pub(crate) fn validate_observe(
    source: &str,
    target: &str,
    metadata: Option<&Value>,
) -> Result<(), String> {
    validate_function(source)?;
    validate_observer_call(target)?;
    match metadata.and_then(harness_mark) {
        Some(mark) => Err(format!(
            "`{mark}` in an observer's metadata is the harness's alone to write, and is not \
             available through code-runner"
        )),
        None => Ok(()),
    }
}

/// A key of `metadata`, at any depth, that the harness marks its own calls and
/// observers with: the session a call is for (`__harness_session`), what it
/// checked of it (`__harness_…`), the binding an observer is of (`__binding`).
/// The target of an observer gets its metadata as the call's, where the other
/// workers believe those marks. A guest makes no other call with metadata.
fn harness_mark(metadata: &Value) -> Option<&str> {
    let mut left = vec![metadata];
    while let Some(value) = left.pop() {
        match value {
            Value::Object(fields) => {
                let mark = fields.keys().find(|key| {
                    let key = key.trim().to_ascii_lowercase();
                    key.starts_with("__harness") || key == "__binding"
                });
                if mark.is_some() {
                    return mark.map(String::as_str);
                }
                left.extend(fields.values());
            }
            Value::Array(values) => left.extend(values),
            _ => {}
        }
    }
    None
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
