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

/// The `secrets::` name in `function_id`, without the machine that stands in
/// front of one, as the harness reads it.
fn secrets_name(function_id: &str) -> Option<&str> {
    let behind = || Some(function_id.find("::secrets::")? + 2);
    let at = if function_id.starts_with("secrets::") {
        0
    } else {
        behind()?
    };
    Some(&function_id[at..])
}

/// The session-manager's reads. The rest write any conversation by its id: its
/// messages and call results, the project it is in, whether it exists; and
/// `session::store::*` goes past the session-manager's own checks.
const SESSION_READS: &[&str] = &[
    "session::get",
    "session::list",
    "session::messages",
    "session::messages-range",
    "session::messages-tail",
    "session::get-message",
    "session::get-attachment",
    "session::list-attachments",
    "session::read-attachment",
    "session::search",
    "session::sizes",
    "session::mention::search",
    "session::mention::get",
];

/// Who is on a team, and which teams this machine joined. The rest lets somebody
/// into a team, or hands out a token of one.
const IDENTITY_READS: &[&str] = &["identity::team::get", "identity::servers::list"];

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
    "iii-cloud::agents::allow",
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

/// What a guest may call and observe of `cockpit`, which shows and arranges the
/// iii app: one that is added there is the person's, or an agent's in its own
/// name, until it is here.
const COCKPIT_GUESTS: &[&str] = &[
    "cockpit::dashboard::get",
    "cockpit::dashboard::look",
    "cockpit::dashboard::widgets",
    "cockpit::dashboard::apply",
    "cockpit::dashboard::undo",
    "cockpit::dashboard::show",
    "cockpit::dashboard::on-changed",
    "cockpit::dashboard::on-show",
    "cockpit::context::get",
    "cockpit::context::on-changed",
];

/// What only the person's app or the worker itself calls of the Dashboard by its
/// names of before, beside all of `home::chat::*` and `home::state::*`.
const HOME_PERSONS: &[&str] = &[
    "home::import",
    "home::here",
    "home::on-engine-change",
    "home::on-session-deleted",
];

/// What only the person does on the board, beside all of `kanban::team::*`: end a
/// milestone, say how many agents of a project work at once, and say who shares
/// it. A guest's call carries no agent's mark, so kanban would take it for the
/// person's.
const KANBAN_PERSONS: &[&str] = &[
    "kanban::question::answer",
    // What a card asks, and how it was answered, is what the harness says.
    "kanban::question::on-ask",
    "kanban::question::on-ask-settled",
    "kanban::project::agents",
    "kanban::milestone::complete",
    "kanban::milestone::reopen",
    "kanban::milestone::delete",
    "kanban::board::rekey",
    "kanban::inbox::read",
    "kanban::member::invite",
    "kanban::member::remove",
    "kanban::backup::create",
    "kanban::backup::restore",
    // Who is on the team is what the identity worker says.
    "kanban::on-team-change",
    // Who works is what the session-manager and the harness say.
    "kanban::working::on-status-changed",
    "kanban::working::on-turn-completed",
];

/// What decides for the person in the harness, or acts in any conversation by
/// the id it is given. An agent's own call of one is refused by the harness or
/// meets the approval gate; a guest's call passes neither.
const HARNESS_PERSONS: &[&str] = &[
    "harness::chat-settings::set",
    "harness::compact",
    "harness::filesystem::grant",
    "harness::filesystem::revoke",
    "harness::link",
    "harness::link-card",
    "harness::unlink",
    // It writes in the name of the chat that calls: from here none does, and a
    // guest could name another.
    "harness::tell",
    "harness::peers",
    "harness::retry",
    // An agent spawns under its own turn, with that turn's limits. From here
    // the new agent would have no parent.
    "harness::spawn",
    // A guest has `iii.observe`.
    "harness::observe",
    "harness::unobserve",
    "harness::unqueue",
    "harness::edit_queued",
    "harness::move_queued",
    "harness::teardown",
    "harness::child-report",
    "harness::observer::deliver",
    "harness::agent-named",
    "harness::regenerate-title",
    "harness::context-widgets",
];

/// They use, hand out or replace a stored credential for whoever calls.
const CREDENTIALS: &[&str] = &[
    "router::provider::resolve",
    "router::provider::register",
    "router::provider::update_credential",
    "router::provider::check",
    // The person's account, organization and plan.
    "claude::auth::status",
    "pi::auth::status",
    "auth::get_token",
    "auth::set_token",
    // A connection to test or save names its server and a stored secret.
    "database::testConnection",
    "database::saveConnection",
    "database::deleteConnection",
    "database::getConnection",
    "storage::testBucket",
    "storage::saveBucket",
    "storage::deleteBucket",
    "storage::getBucket",
    "voice::choices::check",
    "voice::choices::set",
    "voice::choices::remove",
    // A worker's settings hold its server and its key, the commands it starts
    // and which calls wait for the person: a read returns them as they are.
    // There is no delete.
    "configuration::get",
    "configuration::set",
    "configuration::register",
    "configuration::ensure",
    "configuration::migrate",
];

/// They call the function they are given with their own worker's authority, now
/// or later, where no check here sees it. A guest makes its calls one by one,
/// and queues one with `action: { type: "enqueue" }`.
const CALL_FOR_THE_CALLER: &[&str] = &[
    "fp::pipe",
    "fp::batch",
    "engine::queue::enqueue",
    "queue::replace",
    // On another engine, or on this one: that is the worker's default.
    "bridge.invoke",
    "bridge.invoke_async",
    // An MCP client's request, whose tools call any function.
    "mcp-server::handler",
    // A call made on opengantry's governed port.
    "gantry::middleware",
    // Its code has an engine connection of its own.
    "sandbox-code-runner::run",
    "sandbox-code-runner::register_function",
];

/// They pass what they are given on to a function refused here, with their own
/// worker's authority.
const PASS_ON: &[&str] = &[
    // `approval::*`: what a chat asks the person to approve, and their answer.
    "telegram-bot::webhook",
    "telegram-bot::on-pending-created",
    "telegram-bot::on-pending-resolved",
    "slack::interactions",
    "slack::on-pending-created",
    "slack::on-pending-resolved",
    // `harness::budget::raise`
    "workflow::objective::raise",
    // `configuration::set`, from the worker's own page.
    "canvas::settings",
    "computer::journal::keep",
    "github::setup::enable-http-listener",
    "github::setup::enable-webhooks",
    "memory::local-only",
    // `secrets::compare-and-set`
    "tailscale::keys::create",
    // `secrets::resolve`, for the address it is given.
    "voice::voices::sample",
];

/// A model provider's sign-in, its accounts and the check of its key.
fn is_provider_credential(function_id: &str) -> bool {
    function_id.starts_with("provider::")
        && (function_id.ends_with("::check")
            || ["::login::", "::auth::", "::accounts::"]
                .iter()
                .any(|part| function_id.contains(part)))
}

/// Who observes one of the harness's events believes what it carries, and a call
/// would forge it for every conversation. As the harness has it for an agent
/// (`is_harness_event` in `harness/src/functions/observe.rs`): not to be called;
/// which ones a guest may observe is up to [`validate_function`].
fn is_harness_event(function_id: &str) -> bool {
    function_id.starts_with("harness::")
        && function_id
            .rsplit("::")
            .next()
            .is_some_and(|segment| segment.starts_with("on-"))
}

/// A `session::*` read without the entries only the person sees
/// (`origin.person_only`): a message that waits for their answer, which no
/// agent reads before they give it. The harness does the same for a direct call.
pub fn without_person_only(function_id: &str, mut answer: Value) -> Value {
    let person_only = |entry: &Value| entry["origin"]["person_only"] == true;
    if function_id.starts_with("session::") {
        if person_only(&answer["entry"]) {
            return Value::Null;
        }
        if let Some(entries) = answer.get_mut("messages").and_then(Value::as_array_mut) {
            entries.retain(|entry| !person_only(entry));
        }
    }
    answer
}

/// The reads that answer with a conversation's entries. An observer gets their
/// answers from the engine, past [`without_person_only`].
const ENTRY_READS: &[&str] = &[
    "session::messages",
    "session::messages-range",
    "session::messages-tail",
    "session::get-message",
];

/// What a guest's observer of `source` adds to its own filters: no event about
/// an entry that only the person sees.
pub(crate) fn observer_filter(source: &str) -> Option<Value> {
    source
        .starts_with("session::on-message-")
        .then(|| json!({ "input.origin.person_only": { "$ne": true } }))
}

fn operator_only(function_id: &str) -> String {
    format!("operator-only function `{function_id}` is not available through code-runner")
}

fn validate_function(function_id: &str) -> Result<(), String> {
    // No less than the harness refuses an agent's own call. Scope guards on
    // private state do not authenticate the caller, and `internal` metadata is
    // not authorization.
    //
    // `engine::observers::dispose` is here because every guest shares this
    // worker's one connection, and the engine lets the connection that
    // created an observer dispose it: through a raw call, one tenant could
    // remove another's observers, or this worker's own. A guest disposes its
    // own observers through the handle `iii.observe` returned.
    // `engine::workers::register` gives that one connection another name, and
    // other workers go by the name to know that a guest calls.
    if function_id == "state::claim-namespace"
        || function_id == "engine::observers::dispose"
        || function_id == "engine::workers::register"
        || secrets_name(function_id).is_some_and(|name| !SECRETS_READS.contains(&name))
        || (function_id.starts_with("identity::") && !IDENTITY_READS.contains(&function_id))
        || (function_id.starts_with("session::")
            && !SESSION_READS.contains(&function_id)
            // Its events, which a guest may observe and only the
            // session-manager may call; `on-config-change` just reads its
            // settings again.
            && !function_id.starts_with("session::on-"))
        || IIICLOUD_PERSONS.contains(&function_id)
        || HARNESS_PERSONS.contains(&function_id)
        || CREDENTIALS.contains(&function_id)
        // Of another machine too: an old mesh writes its name before the id.
        || CALL_FOR_THE_CALLER.iter().any(|id| {
            function_id
                .strip_suffix(id)
                .is_some_and(|machine| machine.is_empty() || machine.ends_with("::"))
        })
        || PASS_ON.contains(&function_id)
        || is_provider_credential(function_id)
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
            "::background::running",
            "::background::on-disconnect",
            "::background::stop",
            "::background::on-changed",
            "::harness::options::get",
            "::harness::options::set",
            "::harness::options::reset",
            "::harness::options::on-changed",
            // A worker's private state (`state::claim-namespace`): its
            // accessors do not ask who calls.
            "::state::get",
            "::state::list",
            "::state::compare-and-set",
            // It returns the account's token.
            "::accounts::credential",
            // The one of another machine, as `mcp-server::handler`.
            "::mcp-server::handler",
        ]
            .iter()
            .any(|suffix| function_id.ends_with(suffix))
        || function_id == "harness::turn::report"
        || function_id == "harness::switch"
        // It ends the commands of the conversations it is given, in the
        // person's name.
        || function_id == "shell::kill-session-jobs"
        || function_id.ends_with("::shell::kill-session-jobs")
        || KANBAN_PERSONS.contains(&function_id)
        || HOME_PERSONS.contains(&function_id)
        || (function_id.starts_with("cockpit::") && !COCKPIT_GUESTS.contains(&function_id))
        // What the person picked leads the next palette they open.
        || function_id == "palette::picked"
        // What the Chat draws of a file, for the iii app alone: a guest has `getObject`.
        || function_id == "storage::readForMessage"
        || [
            // What waits for the person, their decision about it, how much is
            // asked at all, and the events that carry the waiting calls.
            "approval::",
            "harness::function::",
            // Every conversation's question cards with what the person typed,
            // and each way to close one: an answer reaches
            // `<ns>::harness::answer` one hop later.
            "harness::ask::",
            "harness::on-ask",
            "harness::needs-you::",
            "harness::on-needs-you",
            // The same cards and answers, of every conversation.
            "control-plane::",
            // Their observers can change or hold any conversation's calls.
            "harness::hook::",
            // `skip_permissions`, and which project a conversation is in.
            "harness::projects::",
            // The spending limit of a run.
            "harness::budget::",
            // The person's sign-ins, and which account a conversation runs on.
            "harness::accounts::",
            "tmux::accounts::",
            "oauth::",
            // What a sign-in provider does for the identity worker: tokens.
            "identity-",
            // Which team's board this machine opens, and what goes there.
            "kanban::team::",
            // The code or token that lets a machine into the mesh.
            "mesh::join::",
            // The person's controls of any conversation, by its id.
            "harness::observers::",
            "harness::side-chat::",
            "harness::delete-session-tree",
            "harness::state::",
            "harness::chat-key::",
            "harness::handoff::",
            // What a conversation asks the person about, what they always
            // allow in it, who runs the Dashboard's chat and what it may do: a
            // guest must not say yes in their place.
            "harness::limits::",
            // What a chat does at its usage limit is the person's call.
            "harness::usage-limits::",
            // Calls made for a conversation outside its turns, and the
            // person's yes to them.
            "harness::outside::",
            // What the widgets that agents write reach, by their own name. The
            // widgets themselves are refused with the rest of `cockpit`: a
            // guest's call doesn't say whose it is, so another conversation's
            // would be open to it.
            "widget::",
            "home::chat::",
            "home::state::",
            // A call that is charged by the minute, and the person's yes to it.
            "voice::talk::",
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
            // It runs Anthropic's installer on the person's computer.
            "provider::claude-code::install",
            // An import with `continue_in`, and an attach, make the ADE call
            // `<ns>::harness::adopt` one hop later.
            "ade::conversations::",
            // The person's schedules and what they did: cron answers an agent
            // with what its conversation may read, and a guest's call names
            // none.
            "cron::schedules::",
            "cron::runs::",
        ]
        .iter()
        .any(|prefix| function_id.starts_with(prefix))
    {
        return Err(operator_only(function_id));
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
    if ENTRY_READS.contains(&source) {
        return Err(format!(
            "observing `{source}` is not available through code-runner: observe \
             session::on-message-added for what is written, or call it"
        ));
    }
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
    validate_call(target)?;
    // A target receives what its source captured, which a guest that owns the
    // source chooses and this worker never sees: no send check could run.
    if target == SEND_ID {
        return Err(format!(
            "`{SEND_ID}` is not available through code-runner as an observer target: the \
             conversation it would send to could run in another harness, and an agent cannot \
             send to one"
        ));
    }
    if STATE_WRITES.contains(&target) {
        return Err(format!(
            "`{target}` is not available through code-runner as an observer target: the scope \
             it would write could be another than `{GUEST_SCOPE}`"
        ));
    }
    Ok(())
}

pub(crate) fn validate_call(function_id: &str) -> Result<(), String> {
    if is_harness_event(function_id) {
        return Err(operator_only(function_id));
    }
    validate_function(function_id)
}

const SEND_ID: &str = "harness::send";

const STATE_WRITES: [&str; 4] = [
    "state::set",
    "state::update",
    "state::delete",
    "state::compare-and-set",
];

/// The one state scope a guest writes. Any other may be a worker's, which takes
/// what it reads there for its own.
const GUEST_SCOPE: &str = "code-runner";

/// A payload without a `scope` by name doesn't: the state worker also reads an
/// array, field by position.
fn writes_guest_scope(payload: &Value) -> bool {
    payload.get("scope").and_then(Value::as_str) == Some(GUEST_SCOPE)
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
    if STATE_WRITES.contains(&function_id) && !writes_guest_scope(payload) {
        return Err(format!(
            "`{function_id}` is not available through code-runner without `scope: \"{GUEST_SCOPE}\"` \
             in its payload: a script writes no other scope, as it may be another worker's"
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
/// fails refuses, and so does a payload that is no object: the harness also
/// reads an array, field by position. `read_session` answers `session::get` for
/// one session id.
pub async fn guest_send_check<F, Fut>(payload: &Value, read_session: F) -> Result<(), String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    if !payload.is_object() {
        return Err(format!(
            "`{SEND_ID}` is not available through code-runner with a payload that does not give \
             its fields by name"
        ));
    }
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

/// A guest has no harness session or transcript call to stamp.
pub(crate) fn guest_payload(id: &str, mut payload: Value) -> Value {
    if (id == "shell::exec" || id.ends_with("::shell::exec"))
        && let Some(args) = payload.as_object_mut()
    {
        for field in [
            "__harness_session",
            "__harness_call",
            "__harness_run",
            "session_id",
            "call_id",
            "function_call_id",
        ] {
            args.remove(field);
        }
    }
    payload
}

#[cfg(test)]
mod live_output_tests {
    use super::*;

    #[test]
    fn guests_cannot_stamp_a_command() {
        let args = json!({"command":"pwd","__harness_session":"s","__harness_call":"c","__harness_run":"r","call_id":"c","function_call_id":"c","session_id":"s"});
        for id in ["shell::exec", "desk::shell::exec"] {
            assert_eq!(guest_payload(id, args.clone()), json!({"command":"pwd"}));
        }
        assert_eq!(guest_payload("shell::exec_bg", args.clone()), args);
    }
}
