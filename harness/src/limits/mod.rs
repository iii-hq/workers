//! The limits of one conversation: a policy that asks
//! ([`FunctionPolicy::asks`](crate::types::turn::FunctionPolicy::asks)), and
//! what the person always allows in it.
//!
//! A call the policy runs runs; one it asks about is held, and the person
//! gets a permission card in the conversation, answered on any device. This
//! comes after the `pre_call` hooks: approval-gate, where an engine runs it,
//! denies and holds first, and a call the person has just allowed there is
//! not asked about again. `deny` still wins over a yes: the policy is read
//! again when a held call is released.
//!
//! "Always allow this here" keeps one function, by its id and namespace, for
//! this conversation alone. It is no part of the policy, so another policy
//! does not lose it, and it speaks only for what the policy asks about: not
//! for a function `ask_each` names, nor for one that is denied. A sub-agent
//! starts without it.

use std::borrow::Cow;
use std::time::Duration;

use iii_sdk::IIIClient;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::ask_store::Entry;
use crate::bindings::Binding;
use crate::call_card::{self, Always, CallCard, function_name};
use crate::configuration::{chat_config_id, config_id};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::observe::{agents_never_call, own_turn_only};
use crate::functions::send::is_compact_command;
use crate::hooks::runner::PreCallOutcome;
use crate::policy::CompiledPolicy;
use crate::side_chat::consult::judge as consulted;
use crate::types::turn::{AtMost, FunctionPolicy, TurnRecord};
use judged::{Asks, By, Called, Judged, Made, judged};

pub(crate) use judged::{FILES_ONLY, also_calls, in_another_stack, starts_elsewhere};

pub mod check;
mod judged;
pub mod shell;
#[cfg(test)]
mod tests;

/// Who holds a call that waits for the person's card.
pub const HOLDER: &str = "harness::limits";
/// `deliver_to` of its cards: the answer comes back here, to no worker.
pub const DELIVER_TO: &str = "harness::limits";
/// State: what is always allowed, by session id.
pub const SCOPE: &str = "harness_limits";

const ALLOW_HERE: &str = "Always allow this here";
const NOBODY_TO_ASK: &str = "The person would have to allow this, and cannot be asked from here.";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Allowed {
    /// [`function_name`]s.
    #[serde(default)]
    always: Vec<String>,
}

async fn allowed(iii: &IIIClient, session_id: &str, timeout: u64) -> Result<Allowed, HarnessError> {
    let value = crate::state::state_get(iii, SCOPE, session_id, timeout).await?;
    if value.is_null() {
        return Ok(Allowed::default());
    }
    serde_json::from_value(value)
        .map_err(|e| HarnessError::State(format!("what a conversation always allows: {e}")))
}

/// The functions the person always allows in the conversation, as they read.
pub async fn always(deps: &Deps, session_id: &str) -> Result<Vec<String>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    Ok(allowed(&deps.iii, session_id, timeout).await?.always)
}

async fn changing(deps: &Deps, session_id: &str) -> crate::locks::LockGuard {
    deps.locks.guard(&format!("{SCOPE}:{session_id}")).await
}

pub(crate) async fn keep_always(
    deps: &Deps,
    session_id: &str,
    name: &str,
) -> Result<(), HarnessError> {
    let _changing = changing(deps, session_id).await;
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut kept = allowed(&deps.iii, session_id, timeout).await?;
    if kept.always.iter().any(|known| known == name) {
        return Ok(());
    }
    kept.always.push(name.to_string());
    let value = json!(kept);
    crate::state::state_set(&deps.iii, SCOPE, session_id, value, timeout).await
}

/// Forget what the person always allows here: every one is asked about again.
pub async fn forget(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let _changing = changing(deps, session_id).await;
    let timeout = deps.cfg().await.session_timeout_ms;
    // The delete is a compare-and-set write: an absent key would get a null row.
    if crate::state::state_get(&deps.iii, SCOPE, session_id, timeout)
        .await?
        .is_null()
    {
        return Ok(());
    }
    crate::state::state_delete(&deps.iii, SCOPE, session_id, timeout).await
}

/// The choice that keeps the function `named` ([`function_name`]).
fn always_here(named: &str) -> Always {
    Always {
        id: "always_here",
        label: ALLOW_HERE,
        scope: "session",
        offered: "session_only",
        rule: json!({ "text": named, "plain": format!("every call of {named} in this conversation") }),
    }
}

/// Whether the person's "always" stands for this call.
fn allowed_here(each: bool, always: &[String], function_id: &str, namespace: &str) -> bool {
    !each && always.contains(&function_name(function_id, namespace))
}

/// The function of `family` (`state::`) that `function_id` is, on whichever
/// machine.
pub(crate) fn function_of<'a>(family: &str, function_id: &'a str) -> Option<&'a str> {
    let (machine, function) = function_id.rsplit_once(family)?;
    (machine.is_empty() || machine.ends_with("::")).then_some(function)
}

/// Whether `function_id` writes state.
fn writes_state(function_id: &str) -> bool {
    function_of("state::", function_id).is_some_and(|function| {
        !["get", "list", "list_keys", "entries", "watchers"].contains(&function)
    })
}

/// Whether `function_id` changes files through the ide. One that is added there
/// counts until it is listed here among those that only read.
fn writes_files(function_id: &str) -> bool {
    const CODER: [&str; 7] = [
        "info",
        "read-file",
        "search",
        "list-folder",
        "tree",
        "list-templates",
        "change-diff",
    ];
    let is_not = |family: &str, reads: &[&str]| {
        function_of(family, function_id).is_some_and(|function| !reads.contains(&function))
    };
    is_not("coder::", &CODER)
        || is_not("shell::fs::", &["ls", "stat", "grep", "read"])
        || function_of("shell::turns::", function_id) == Some("revert")
}

/// Whether `function_id` changes what a chat holds: its messages, its files,
/// its metadata, whether it exists. One that is added to the session-manager
/// counts until it is listed here among those that don't. `devin::session::*`
/// are the conversations of Devin's cloud, not chats.
fn writes_session(function_id: &str) -> bool {
    const OPEN: [&str; 19] = [
        "get",
        "list",
        "messages",
        "messages-range",
        "messages-tail",
        "get-message",
        "search",
        "sizes",
        "get-attachment",
        "list-attachments",
        "read-attachment",
        "upload-status",
        "config-status",
        "mention::search",
        "mention::get",
        "attachments::mention::search",
        "attachments::mention::get",
        // They can be undone: the chat's mode says who decides.
        "archive",
        "unarchive",
    ];
    function_of("devin::session::", function_id).is_none()
        && function_of("session::", function_id).is_some_and(|function| {
            // Its events, which a shell's `iii observe` may name.
            !OPEN.contains(&function) && !function.starts_with("on-")
        })
}

/// Whether the call has a chat compacted by a message, now or when its schedule
/// is due.
fn sends_compact(function_id: &str, payload: &Value) -> bool {
    if function_of("harness::", function_id) == Some("send") {
        return is_compact_command(payload);
    }
    let schedule = function_of("cron::schedules::", function_id);
    let prompt = payload["target"]["agent"]["prompt"].as_str();
    matches!(schedule, Some("create" | "update"))
        && prompt.is_some_and(crate::compaction::compacts_somewhere)
}

/// The scopes workflow keeps its runs in (`workflow/src/state.rs`). By their
/// whole names: a scope that only begins alike is the agent's own.
const WORKFLOW_SCOPES: [&str; 5] = [
    "workflow_run",
    "workflow_def",
    "workflow_node_result",
    "workflow_session_index",
    "workflow_idem",
];

/// Why a call that would write what this harness and approval-gate keep of
/// their conversations, or workflow of its runs, is refused, whatever the
/// policy says: with it an agent writes itself another policy, or the person's
/// yes. fp refuses the same scopes to every step (`kept_state_write` in
/// `fp/src/pipe.rs`): keep both alike.
fn own_records(function_id: &str, payload: &Value) -> Option<String> {
    let scope = payload["scope"].as_str()?;
    let kept = scope.starts_with("harness_")
        || scope.starts_with("approval_")
        || WORKFLOW_SCOPES.contains(&scope);
    (writes_state(function_id) && kept).then(|| {
        "That scope is what the engine keeps of its conversations and of workflow runs: no agent \
         writes it."
            .into()
    })
}

/// Whether the settings entry `id` says what an agent may do: approval-gate's,
/// a harness's or its Chat settings, by its name alone or after `<namespace>-`,
/// also with the `-<16 hex digits>` of its older name, which Compose moves to
/// the current one when the worker starts. The ide has the same rule for the
/// files of `config/` (`ide/src/filesystem_access.rs`): keep both alike.
fn is_permission_entry(id: &str) -> bool {
    let id = id.trim().to_lowercase();
    let id = match id.rsplit_once('-') {
        Some((name, hash)) if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => {
            name
        }
        _ => &id,
    };
    let own = [config_id(), chat_config_id()].map(str::to_lowercase);
    let named = ["approval-gate", "harness", "harness-chat"];
    own.iter().any(|own| own == id)
        || named.iter().any(|entry| {
            id.strip_suffix(entry)
                .is_some_and(|namespace| namespace.is_empty() || namespace.ends_with('-'))
        })
}

/// Why no agent makes this call, whatever its policy says and whoever would
/// allow it: it changes what only a person changes, in the console, the
/// agent's own chat included, or a call it doesn't name (`queue::replace`). In
/// every namespace: another one's harness answers to the same person. A payload
/// that can't be read for that ([`judged::by_place`]) is refused too.
fn persons_own(function_id: &str, payload: &Value) -> Option<String> {
    if judged::by_place(function_id, payload) {
        return Some(format!(
            "{function_id} was not called: write what it is given, and each call in it, as an \
             object with its fields by name, not as a list."
        ));
    }
    let is = |family: &str, functions: &[&str]| {
        function_of(family, function_id).is_some_and(|function| functions.contains(&function))
    };
    // What will run is stored in the queue, so nobody can judge it from here.
    if is("queue::", &["replace"]) {
        return Some(format!(
            "{function_id} was not called: an agent doesn't change a failed message in place. \
             Queue a corrected one with engine::queue::enqueue and discard the old one with \
             queue::discard, or ask the person to correct it."
        ));
    }
    if sends_compact(function_id, payload) {
        return Some(format!(
            "{function_id} was not called: `/compact` is the person's command, and no approval \
             lets an agent send it, in any conversation. Ask the person to send it."
        ));
    }
    let changes = |family| function_of(family, function_id).is_some_and(|f| f != "list");
    let what = if changes("harness::projects::") || changes("harness::folders::") {
        "the chat projects".to_string()
    } else if is("harness::chat-settings::", &["set"]) {
        "the Chat settings".to_string()
    } else if is("harness::filesystem::", &["grant", "revoke"]) {
        "the folders a chat may use".to_string()
    } else if is("harness::", &["compact"]) {
        "what a chat holds".to_string()
    } else if writes_session(function_id) {
        "what a chat holds (`session::*`, on any machine)".to_string()
    } else if function_of("harness::side-chat::", function_id)
        // Which a side chat's own agent reads.
        .is_some_and(|function| !function.starts_with("source::"))
    {
        "the side chats".to_string()
    } else if is("configuration::", &["set", "register", "ensure", "migrate"]) {
        let ids = ["id", "from_id", "to_id"].map(|key| payload[key].as_str());
        let id = ids
            .into_iter()
            .flatten()
            .find(|id| is_permission_entry(id))?;
        format!("the settings in `{id}`")
    } else {
        return own_records(function_id, payload);
    };
    Some(format!(
        "{function_id} was not called: only a person changes {what}, in the console. No approval \
         lets an agent do it, so don't try another way. Tell the person what to change there."
    ))
}

/// [`persons_own`], of the call and of every call its payload names plainly.
/// For each conversation, with limits or without.
pub(crate) fn persons_only(function_id: &str, payload: &Value) -> Option<String> {
    refused(function_id, payload, true)
}

/// [`persons_only`], of a call that carries no folder: a validator's, or one
/// delivered for a conversation with no turn here.
pub(crate) fn persons_only_without_folder(function_id: &str, payload: &Value) -> Option<String> {
    refused(function_id, payload, false)
}

fn refused(function_id: &str, payload: &Value, in_folder: bool) -> Option<String> {
    let namespace = &crate::clients::engine::resolve_namespace(function_id, None);
    let call = Called {
        function_id,
        namespace,
        payload,
    };
    judged::persons_only(call, in_folder, 0)
}

/// Refuse a pipe, a batch or a call to a queue that would make a call that the
/// conversation could not make itself, with limits or without: what its policy
/// refuses, and what only its own turn calls ([`own_turn_only`]). A queue calls
/// it later, where approval-gate isn't asked: what that denies isn't queued, nor
/// is a call of a function that can't be read: an agent of a schedule, or what
/// another step's result names.
///
/// A shell command that is plainly one `iii call` is refused for what the policy
/// denies, and not for what an allow list only doesn't name. One that can't be
/// read in full is not refused for that.
///
/// `policy` is `None` where the conversation's is not known. What the gate
/// would only ask about is left to what it says of the outer call.
pub(crate) async fn inner_calls(
    deps: &Deps,
    session_id: &str,
    policy: Option<&CompiledPolicy>,
    function_id: &str,
    namespace: Option<&str>,
    payload: &Value,
) -> Result<(), String> {
    let made = made(function_id, namespace, payload)?;
    for Made { inner, by } in &made {
        let how = match by {
            By::Queue => "not from a queue",
            By::Step => "by itself, not as a step",
            By::Command => continue,
        };
        if let Some(reason) = own_turn_only(&inner.function_id) {
            return Err(format!("{function_id} was not called: {reason}, {how}."));
        }
    }
    if let Some(reason) = policy.and_then(|policy| refused_inside(policy, &made)) {
        return Err(reason);
    }
    let limited = policy.is_some_and(CompiledPolicy::asks);
    for Made { inner, .. } in made.iter().filter(|made| made.by == By::Queue) {
        let denied = crate::functions::observe::approval_denies(
            deps,
            &inner.function_id,
            &inner.namespace,
            session_id,
            &inner.payload,
            limited,
        );
        if let Some(reason) = denied.await {
            return Err(format!(
                "{function_id} was not called: a queue doesn't call {} for you either. {reason}",
                inner.function_id
            ));
        }
    }
    Ok(())
}

/// The half of [`inner_calls`] that `policy` says.
pub(crate) fn inner_calls_refused(
    policy: &CompiledPolicy,
    function_id: &str,
    payload: &Value,
) -> Option<String> {
    match made(function_id, None, payload) {
        Ok(made) => refused_inside(policy, &made),
        Err(reason) => Some(reason),
    }
}

fn refused_inside(policy: &CompiledPolicy, made: &[Made]) -> Option<String> {
    made.iter().find_map(|Made { inner, by }| {
        let (namespace, id) = (&inner.namespace, &inner.function_id);
        let reason = match by {
            By::Command => policy
                .denies_in(namespace, id)
                .then(|| judged::denied_in_a_command(id)),
            By::Step | By::Queue => {
                (!policy.offers_in(namespace, id)).then(|| judged::not_allowed(id))
            }
        }?;
        let scaffold = inner.started_by.as_deref();
        Some(scaffold.map_or(reason, judged::starts_a_worker))
    })
}

fn made(function_id: &str, namespace: Option<&str>, payload: &Value) -> Result<Vec<Made>, String> {
    let namespace = &crate::clients::engine::resolve_namespace(function_id, namespace);
    judged::made(Called {
        function_id,
        namespace,
        payload,
    })
}

/// What no agent calls, whatever it would give it.
fn never_called(function_id: &str) -> bool {
    agents_never_call(function_id) || persons_own(function_id, &Value::Null).is_some()
}

fn never(function_id: &str) -> String {
    format!("Agents never call {function_id}: that is for the person's own screen.")
}

/// The limits the conversation has by now, read again while the state doesn't
/// answer.
pub(crate) async fn read_now(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<FunctionPolicy>, String> {
    const TRIES: u64 = 3;
    let mut tried = 0;
    loop {
        let error = match check::policy_of(deps, session_id).await {
            Ok(policy) => return Ok(policy),
            Err(error) => error.to_string(),
        };
        tried += 1;
        if tried == TRIES {
            return Err(error);
        }
        tokio::time::sleep(Duration::from_millis(200 * tried)).await;
    }
}

/// The policy the conversation of `binding` has by now. While the state can't
/// be read, the one it set the binding up with says whether it has limits:
/// without them nothing of its waits for this.
pub async fn by_now(deps: &Deps, binding: &Binding) -> Result<Option<FunctionPolicy>, String> {
    let session_id = &binding.owner.session_id;
    let had_limits = || {
        let capability = binding.capability.as_ref();
        capability.is_some_and(FunctionPolicy::asks)
    };
    match read_now(deps, session_id).await {
        Err(error) if !had_limits() => {
            tracing::warn!(session_id, %error, "could not read whether a conversation has limits; what it observes goes on as without them");
            Ok(None)
        }
        read => read,
    }
}

/// Whether something the conversation set up earlier (an observer's call, its
/// condition) may still call `function_id` with nobody there: under `now`,
/// the policy the conversation has by the time it fires.
pub fn still_runs(
    now: Option<&FunctionPolicy>,
    function_id: &str,
    payload: &Value,
) -> Result<(), String> {
    let Some(limits) = now.filter(|policy| policy.asks()) else {
        return Ok(());
    };
    unattended(&CompiledPolicy::from(Some(limits)), function_id, payload)
}

/// Whether `policy` runs `function_id`, and what it calls, with nobody asked:
/// what it only asks about never runs where nobody can be. A policy without
/// `ask` lists says so of each call itself ([`inner_calls`]).
pub(crate) fn runs_unattended(
    policy: &CompiledPolicy,
    function_id: &str,
    payload: &Value,
) -> Result<(), String> {
    match policy.asks() {
        true => unattended(policy, function_id, payload),
        false => Ok(()),
    }
}

fn unattended(policy: &CompiledPolicy, function_id: &str, payload: &Value) -> Result<(), String> {
    let namespace = crate::clients::engine::resolve_namespace(function_id, None);
    let call = Called {
        function_id,
        namespace: &namespace,
        payload,
    };
    match judged(policy, call, &[], true) {
        Judged::Runs => Ok(()),
        Judged::Refused(reason) => Err(reason),
        Judged::Asks(asks) => {
            let named = asks.inside.join("`, `");
            let named = if asks.itself { function_id } else { &named };
            Err(format!(
                "`{named}` does not run by itself in this conversation"
            ))
        }
    }
}

/// What the person can be, or was, asked about this very call.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    NotYet,
    Allowed,
    /// Nobody could be shown a card: a yes would have to be there already.
    Nobody,
}

/// What only a person does is refused first, with no card. Then
/// [`consulted::pre_call`] (the hooks, and a side chat's own judge before
/// them), then these limits on the call as the hooks left it. `may_hold` is
/// false where nothing could be shown to the person: what they would be asked
/// about is then refused.
#[allow(clippy::too_many_arguments)]
pub async fn pre_call(
    deps: &Deps,
    record: &TurnRecord,
    step: u64,
    call_id: &str,
    function_id: &str,
    namespace: &str,
    arguments: &Value,
    description: Option<&str>,
    may_hold: bool,
) -> PreCallOutcome {
    if let Some(reason) = persons_only(function_id, arguments) {
        return PreCallOutcome::Deny(reason);
    }
    // Before the hooks, so that nobody is asked about what is then refused.
    let policy = CompiledPolicy::from(record.options.functions.as_ref());
    let session_id = &record.session_id;
    if let Err(reason) = inner_calls(
        deps,
        session_id,
        Some(&policy),
        function_id,
        Some(namespace),
        arguments,
    )
    .await
    {
        return PreCallOutcome::Deny(reason);
    }
    let hooked = consulted::pre_call(
        deps,
        record,
        step,
        call_id,
        function_id,
        namespace,
        arguments,
        description,
        may_hold,
    )
    .await;
    let asked = if may_hold {
        Asked::NotYet
    } else {
        Asked::Nobody
    };
    judge(deps, record, call_id, function_id, namespace, hooked, asked).await
}

/// A held call the person or a hook let go, about to run: what refuses it by
/// now, then the hooks after the one that held it, then these limits. A call
/// another hook let go is asked about here: that is no yes of the person's.
#[allow(clippy::too_many_arguments)]
pub async fn release(
    deps: &Deps,
    record: &TurnRecord,
    held_by: &str,
    call_id: &str,
    function_id: &str,
    namespace: &str,
    arguments: Value,
    description: Option<&str>,
) -> PreCallOutcome {
    let judged = consulted::release(deps, record, function_id, namespace, arguments).await;
    let arguments = match judged {
        Ok(arguments) => arguments,
        Err(reason) => return PreCallOutcome::Deny(reason),
    };
    let hooked = if held_by == HOLDER {
        // Held here after the whole chain: no hook is left to run.
        PreCallOutcome::Continue {
            arguments,
            annotations: Map::new(),
        }
    } else {
        deps.hooks
            .run_pre_call(
                deps,
                record,
                record.step,
                call_id,
                function_id,
                namespace,
                &arguments,
                description,
                consulted::resumes_after(held_by),
            )
            .await
    };
    // Only a card of the harness's own says which call the person allowed. A
    // turn that asks first takes no other for a yes.
    let by_gate = held_by == crate::hooks::APPROVAL_GATE_ID && record.asks_first().is_none();
    let asked = if by_gate || [HOLDER, consulted::HOLDER].contains(&held_by) {
        Asked::Allowed
    } else {
        Asked::NotYet
    };
    judge(deps, record, call_id, function_id, namespace, hooked, asked).await
}

/// What a turn that asks first calls without asking: it finds a function,
/// reads what it takes and ends what it observes.
const FREE: [&str; 6] = [
    "directory::search_functions",
    "directory::skills::get",
    "engine::functions::info",
    "engine::functions::list",
    "harness::observers::list",
    "harness::unobserve",
];

/// The same in the session's folder, which such a turn is held to
/// ([`Deps::filesystem_boundary`]). Without a folder they reach whatever the
/// worker does, and ask.
const FREE_IN_A_FOLDER: [&str; 4] = [
    "coder::list-folder",
    "coder::read-file",
    "coder::search",
    "coder::tree",
];

fn is_free(record: &TurnRecord, function_id: &str, namespace: &str) -> bool {
    let in_folder = record.options.filesystem_root().is_some();
    call_card::is_here(function_id, namespace)
        && (FREE.contains(&function_id) || in_folder && FREE_IN_A_FOLDER.contains(&function_id))
}

/// The policy these limits judge a call of this turn by; `None`: nothing asks
/// here. A turn that asks first ([`TurnRecord::asks_first`]) is asked about
/// everything its session may call, but for what [`is_free`].
fn in_force<'a>(
    record: &'a TurnRecord,
    function_id: &str,
    namespace: &str,
) -> Option<Cow<'a, FunctionPolicy>> {
    let policy = record.options.functions.as_ref()?;
    match record.asks_first() {
        Some(AtMost::Ask) if !is_free(record, function_id, namespace) => {
            let mut asks = policy.clone();
            let mut asked = std::mem::take(&mut asks.allow);
            asked.extend(asks.ask.take().unwrap_or_default());
            asks.ask = Some(asked);
            Some(Cow::Owned(asks))
        }
        _ => policy.asks().then_some(Cow::Borrowed(policy)),
    }
}

/// What the limits of a conversation say of a call that no turn holds
/// ([`crate::functions::outside`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OutsideTurn {
    Runs,
    /// The person has to say yes to it.
    Asks,
    /// Why, for the agent.
    Refused(String),
}

/// Judge a call that no turn holds, by the policy of the conversation's last
/// turn and what the person always allows in it. `from_outside`: another program
/// makes it, and not this harness itself.
pub(crate) async fn outside_turn(
    deps: &Deps,
    record: &TurnRecord,
    function_id: &str,
    namespace: &str,
    arguments: &Value,
    from_outside: bool,
) -> OutsideTurn {
    if let Some(reason) = persons_only(function_id, arguments) {
        return OutsideTurn::Refused(reason);
    }
    let policy = record.options.functions.as_ref();
    let asks = policy.is_some_and(FunctionPolicy::asks);
    let policy = CompiledPolicy::from(policy);
    let call = Called {
        function_id,
        namespace,
        payload: arguments,
    };
    // Without the limits only the lists speak, and a call in a call is the
    // gate's to judge, as in a turn.
    if !asks {
        return match judged::itself(&policy, function_id, namespace, &[], false) {
            Ok(_) => OutsideTurn::Runs,
            Err(reason) => OutsideTurn::Refused(reason),
        };
    }
    let always = always(deps, &record.session_id).await.unwrap_or_else(|error| {
        tracing::warn!(session_id = %record.session_id, %error, "could not read what a conversation always allows; the person is asked");
        Vec::new()
    });
    match judged(&policy, call, &always, from_outside) {
        Judged::Runs => OutsideTurn::Runs,
        Judged::Asks(_) => OutsideTurn::Asks,
        Judged::Refused(reason) => OutsideTurn::Refused(reason),
    }
}

async fn judge(
    deps: &Deps,
    record: &TurnRecord,
    call_id: &str,
    function_id: &str,
    namespace: &str,
    hooked: PreCallOutcome,
    asked: Asked,
) -> PreCallOutcome {
    let PreCallOutcome::Continue { arguments, .. } = &hooked else {
        return hooked;
    };
    // As the hooks left it, and by what the conversation allows by now.
    let session_id = &record.session_id;
    let allowed = CompiledPolicy::from(record.options.functions.as_ref());
    if let Err(reason) = inner_calls(
        deps,
        session_id,
        Some(&allowed),
        function_id,
        Some(namespace),
        arguments,
    )
    .await
    {
        return PreCallOutcome::Deny(reason);
    }
    let Some(policy) = in_force(record, function_id, namespace) else {
        return hooked;
    };
    let policy = CompiledPolicy::from(Some(policy.as_ref()));
    // A tool of the turn, which reaches nothing but it.
    if function_id == crate::todo::TODO_ID
        && call_card::is_here(function_id, namespace)
        && policy.permits_own(function_id)
    {
        return hooked;
    }
    let call = Called {
        function_id,
        namespace,
        payload: arguments,
    };
    let mut ruled = judged(&policy, call, &[], false);
    // "Always allow this here" is not for a turn that asks first.
    let free = record.asks_first().is_none();
    if matches!(ruled, Judged::Asks(_)) && asked != Asked::Allowed && free {
        match always(deps, &record.session_id).await {
            Ok(always) => ruled = judged(&policy, call, &always, false),
            Err(error) => {
                tracing::warn!(session_id = %record.session_id, %error, "could not read what a conversation always allows; the person is asked");
            }
        }
    }
    let asks = match ruled {
        Judged::Runs => return hooked,
        Judged::Refused(reason) => return PreCallOutcome::Deny(reason),
        Judged::Asks(_) if asked == Asked::Allowed => return hooked,
        Judged::Asks(asks) => asks,
    };
    if asked == Asked::Nobody {
        return PreCallOutcome::Deny(NOBODY_TO_ASK.into());
    }
    let named = function_name(function_id, namespace);
    let mut card = call_card::of_function(function_id, namespace, arguments);
    if let Some(plain) = plainly(&named, &asks) {
        card.insert("plain".into(), json!(plain));
    }
    if asks.each {
        card.insert("risk".into(), every_time());
    }
    let opened = call_card::open(
        deps,
        CallCard {
            record,
            call_id,
            question_id: call_card::question_id("lm_", record, call_id),
            card,
            always: (!asks.each && free).then(|| always_here(&named)),
            asker: "The agent asks",
            on_deny: "The agent goes on without it",
            deliver_to: DELIVER_TO,
        },
    )
    .await;
    match (opened, hooked) {
        (
            Ok(()),
            PreCallOutcome::Continue {
                arguments,
                annotations,
            },
        ) => PreCallOutcome::Hold {
            held_by: HOLDER.into(),
            arguments,
            annotations,
        },
        (Ok(()), hooked) => hooked,
        (Err(error), _) => PreCallOutcome::Deny(format!(
            "The person would have to allow this, and could not be asked: {error}"
        )),
    }
}

/// What a card says of a call that makes others the person is asked about.
fn plainly(named: &str, asks: &Asks) -> Option<String> {
    let (last, before) = asks.inside.split_last()?;
    let inside = match before {
        [] => last.clone(),
        before => format!("{} and {last}", before.join(", ")),
    };
    Some(format!("Call {named}, which uses {inside}"))
}

/// The risk of a call that is asked about every time: whoever wrote the
/// policy would not have a yes stand for it.
fn every_time() -> Value {
    json!({
        "level": "high",
        "marks": [{ "mark": "every_time", "tone": "caution", "text": "Asks every time" }],
    })
}

/// The person answered a card of [`judge`]. `false`: nothing waits for it any
/// more.
pub(crate) async fn answered(deps: &Deps, entry: &Entry) -> bool {
    let Some(answer) = call_card::answer(deps, entry).await else {
        return false;
    };
    if let Some(name) = answer.always.as_deref()
        && let Err(error) = keep_always(deps, &entry.session_id, name).await
    {
        // It still runs this once: the person said yes to it.
        tracing::warn!(session_id = %entry.session_id, %error, "could not keep what the person always allows here");
    }
    call_card::settle(deps, entry, HOLDER, answer);
    true
}

/// A turn ended: its open cards, a side chat's too, ask about nothing any
/// more.
pub(crate) async fn withdraw_cards(deps: &Deps, record: &TurnRecord) {
    consulted::withdraw_cards(deps, &record.session_id, &record.turn_id).await;
    let functions = record.options.functions.as_ref();
    if record.at_most.is_some() || functions.is_some_and(|policy| policy.asks()) {
        call_card::withdraw(deps, &record.session_id, &record.turn_id, DELIVER_TO).await;
    }
}
