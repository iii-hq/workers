//! The key of a chat that another harness runs
//! (tech-specs/2026-12-chat-tools): what ties the calls of its agent to the
//! chat, so that they pass the chat's policy and its approval gate.
//!
//! The key itself never comes here, only its SHA-256 (the digest), and the
//! harness keeps only a hash of that ([`fingerprint`]). A digest is no key:
//! it proves a chat only from the connection that serves the MCP endpoint.
//! A listener's connection proves it with the context the engine filled in at
//! its sign-in, which is compared with the present key at every call.

use std::sync::Arc;

use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::ask_store::{RelayCaller, is_registrant};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::{self, ExtTurnRecord};
use crate::functions::harnesses::{III, TURN_SUFFIX, session_harness};
use crate::locks::LockGuard;
use crate::state;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

/// One row per chat that has a key.
pub const SCOPE: &str = "harness_chat_key";
/// Which chat a fingerprint belongs to. Only a pointer: the chat's row
/// decides, so a stale one opens nothing.
pub const FINGERPRINT_SCOPE: &str = "harness_chat_key_digest";

pub const REGISTER_ID: &str = "harness::chat-key::register";
pub const REVOKE_ID: &str = "harness::chat-key::revoke";
pub const CHECK_ID: &str = "harness::chat-key::check";
/// Whoever registers it may prove a chat by its key's digest.
pub const ENDPOINT_ID: &str = "mcp-server::chat::endpoint";

const REGISTER_DESC: &str = "Internal: the worker that runs a chat's agent registers the SHA-256 of the \
chat's key, for the turn it was started for. It replaces the chat's earlier key, which is refused from \
then on.";
const REVOKE_DESC: &str = "Internal: the worker that runs a chat's agent ends the chat's key.";
const CHECK_DESC: &str = "Internal: the chat a key belongs to, by the key's SHA-256, for the auth function \
of a listener. turn_id is null while no turn runs.";

#[derive(Clone, Deserialize, JsonSchema)]
pub struct RegisterRequest {
    pub session_id: String,
    /// SHA-256 of the whole key, 64 lowercase hex characters. Never the key.
    pub digest: String,
    /// The turn the agent is started for, as `<namespace>::harness::turn` got
    /// it. It must be the chat's running one.
    pub turn_id: String,
}

#[derive(Clone, Deserialize, JsonSchema)]
pub struct RevokeRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RegisterResponse {
    pub ok: bool,
    /// The approval gate is bound, so the agent need not ask the person as
    /// well. Calls with this key are then refused while no gate is bound.
    pub gated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RevokeResponse {
    pub ok: bool,
}

#[derive(Clone, Deserialize, JsonSchema)]
pub struct CheckRequest {
    /// SHA-256 of the whole key, 64 lowercase hex characters.
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CheckResponse {
    pub session_id: String,
    pub harness: String,
    /// Null between turns: the key is good, but opens nothing then.
    pub turn_id: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct ChatKey {
    session_id: String,
    fingerprint: String,
    harness: String,
    /// What its registration answered: its agent may have stopped asking.
    gated: bool,
    registered_at: i64,
}

/// Who calls, as the engine says it. Nothing of it can come from an input.
#[derive(Debug, Clone, Default)]
pub struct Caller {
    pub connection: RelayCaller,
    /// What the connection's sign-in left with the engine
    /// (`caller.context`). Most connections have none.
    pub context: Option<Value>,
}

impl Caller {
    pub fn current() -> Self {
        // Read as JSON: an SDK whose `Caller` has no `context` yet leaves it
        // out, and one that has it needs no change here.
        let caller = iii_sdk::current_invocation()
            .and_then(|ctx| ctx.caller)
            .and_then(|caller| serde_json::to_value(caller).ok());
        Self {
            connection: RelayCaller::current(),
            context: caller.as_ref().and_then(context_of),
        }
    }
}

/// The context in an engine-stamped `caller`; an empty one is none.
fn context_of(caller: &Value) -> Option<Value> {
    let context = caller.get("context")?;
    let empty = context.is_null() || context.as_object().is_some_and(|c| c.is_empty());
    (!empty).then(|| context.clone())
}

/// The one refusal of every proof that opens no chat, so that it never says
/// which part was wrong.
fn refused() -> HarnessError {
    HarnessError::rejected(
        "chat_key.refused",
        "This key opens no chat: it is unknown, replaced or revoked.",
        json!({}),
    )
}

fn no_turn() -> HarnessError {
    HarnessError::rejected(
        "chat_key.no_turn",
        "This chat has no running turn, so its key opens nothing now. It works again while the \
         chat's next turn runs.",
        json!({}),
    )
}

fn sha256_hex(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// What is kept of a digest: the SHA-256 of its 64 characters.
fn fingerprint(digest: &str) -> Option<String> {
    let is_digest = digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    is_digest.then(|| sha256_hex(digest))
}

/// How much of the fingerprint a connection's context carries as `key`.
const CONTEXT_KEY_LEN: usize = 16;

/// One writer per chat's key. Not the session lock: a turn starts under
/// that one, and its worker may register the key before it answers.
async fn lock(deps: &Deps, session_id: &str) -> LockGuard {
    deps.locks.guard(&format!("chat-key:{session_id}")).await
}

async fn get(deps: &Deps, session_id: &str) -> Result<Option<ChatKey>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let row = state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    if row.is_null() {
        return Ok(None);
    }
    serde_json::from_value(row)
        .map(Some)
        .map_err(|_| HarnessError::State(format!("malformed {SCOPE} row {session_id}")))
}

/// The chat whose present key has this fingerprint.
async fn find(deps: &Deps, fingerprint: &str) -> Result<Option<ChatKey>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let pointer = state::state_get(&deps.iii, FINGERPRINT_SCOPE, fingerprint, timeout).await?;
    let Some(session_id) = pointer.as_str() else {
        return Ok(None);
    };
    let row = get(deps, session_id).await?;
    Ok(row.filter(|row| row.fingerprint == fingerprint))
}

/// The function whose registration makes a connection the one that starts
/// the agents of `harness`. iii's own chats have none yet.
fn maker_of(harness: &str) -> Option<String> {
    (harness != III).then(|| format!("{harness}{TURN_SUFFIX}"))
}

async fn check_maker(deps: &Deps, caller: &RelayCaller, harness: &str) -> Result<(), HarnessError> {
    if let Some(function) = maker_of(harness)
        && is_registrant(deps, caller, &function).await?
    {
        return Ok(());
    }
    Err(not_owner())
}

fn not_owner() -> HarnessError {
    HarnessError::rejected(
        "chat_key.not_owner",
        "Only the worker that runs this chat's agent may set or end its key, by its own call.",
        json!({}),
    )
}

/// `harness::chat-key::register`.
pub async fn register(
    deps: &Deps,
    req: RegisterRequest,
    caller: RelayCaller,
) -> Result<RegisterResponse, HarnessError> {
    let Some(fingerprint) = fingerprint(&req.digest) else {
        return Err(HarnessError::InvalidRequest(
            "digest must be the SHA-256 of the key: 64 lowercase hex characters".into(),
        ));
    };
    let id = req.session_id.as_str();
    let _lock = lock(deps, id).await;
    crate::functions::delete_session_tree::ensure_live(deps, id).await?;
    let stored = deps.session().await.stored(id).await?;
    let stored = stored.ok_or_else(not_owner)?;
    let harness = session_harness(stored.harness.as_deref(), Some(&stored.metadata));
    check_maker(deps, &caller, &harness).await?;

    let before = get(deps, id).await?;
    // Another chat's key would point here from now on, and stop working there.
    if find(deps, &fingerprint)
        .await?
        .is_some_and(|other| other.session_id != id)
    {
        return Err(HarnessError::rejected(
            "chat_key.taken",
            "This key belongs to another chat: make a new one for each chat.",
            json!({}),
        ));
    }
    let turn = running_turn(deps, id, &harness).await?;
    if turn.is_none_or(|turn| turn.turn_id != req.turn_id) {
        return Err(HarnessError::rejected(
            "chat_key.other_turn",
            "This key names a turn that is not the chat's running one, so it was not taken.",
            json!({}),
        ));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    // The pointer first: until the row follows, the earlier key still works
    // and this one is refused.
    state::state_set(
        &deps.iii,
        FINGERPRINT_SCOPE,
        &fingerprint,
        json!(id),
        timeout,
    )
    .await?;
    let row = ChatKey {
        session_id: id.to_string(),
        fingerprint,
        harness,
        gated: deps.hooks.approval_gate_bound(),
        registered_at: AgentMessage::now_ms(),
    };
    state::state_set(&deps.iii, SCOPE, id, json!(row), timeout).await?;
    if let Some(before) = before.filter(|before| before.fingerprint != row.fingerprint) {
        drop_pointer(deps, &before).await;
    }
    Ok(RegisterResponse {
        ok: true,
        gated: row.gated,
    })
}

/// A pointer left behind opens nothing, so a failure is only logged.
async fn drop_pointer(deps: &Deps, key: &ChatKey) {
    let timeout = deps.cfg().await.session_timeout_ms;
    if let Err(error) =
        state::state_delete(&deps.iii, FINGERPRINT_SCOPE, &key.fingerprint, timeout).await
    {
        tracing::warn!(session_id = %key.session_id, %error, "could not clear the pointer of an ended chat key");
    }
}

/// `harness::chat-key::revoke`. A chat without a key has nothing to end.
pub async fn revoke(
    deps: &Deps,
    req: RevokeRequest,
    caller: RelayCaller,
) -> Result<RevokeResponse, HarnessError> {
    let _lock = lock(deps, &req.session_id).await;
    if let Some(key) = get(deps, &req.session_id).await? {
        check_maker(deps, &caller, &key.harness).await?;
        remove(deps, &key).await?;
    }
    Ok(RevokeResponse { ok: true })
}

async fn remove(deps: &Deps, key: &ChatKey) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    state::state_delete(&deps.iii, SCOPE, &key.session_id, timeout).await?;
    drop_pointer(deps, key).await;
    Ok(())
}

/// End the key of a chat that is deleted or moves to another harness. No
/// key can be registered for it while the answer is held.
pub(crate) async fn end(deps: &Deps, session_id: &str) -> Result<LockGuard, HarnessError> {
    let lock = lock(deps, session_id).await;
    if let Some(key) = get(deps, session_id).await? {
        remove(deps, &key).await?;
    }
    Ok(lock)
}

/// `harness::chat-key::check`.
pub async fn check(deps: &Deps, req: CheckRequest) -> Result<CheckResponse, HarnessError> {
    let fingerprint = fingerprint(&req.digest).ok_or_else(refused)?;
    let key = find(deps, &fingerprint).await?.ok_or_else(refused)?;
    let turn = running_turn(deps, &key.session_id, &key.harness).await?;
    let turn_id = turn.map(|turn| turn.turn_id);
    Ok(CheckResponse {
        session_id: key.session_id,
        harness: key.harness,
        turn_id,
    })
}

async fn running_turn(
    deps: &Deps,
    session_id: &str,
    harness: &str,
) -> Result<Option<ExtTurnRecord>, HarnessError> {
    let turn = ext_turn::get_record(deps, session_id).await?;
    Ok(turn.filter(|turn| turn.status == TurnStatus::Running && turn.harness == harness))
}

/// A chat that a caller proved, with its running turn.
#[derive(Debug)]
pub struct Proven {
    pub turn: ExtTurnRecord,
    /// The key was registered while the approval gate was bound.
    pub gated: bool,
}

/// The chat that `caller` proves, while a turn of it runs: by its connection's
/// context, or by `key_digest` when it serves the MCP endpoint. Both, neither
/// and anything that does not match are one refusal. A turn that is being
/// stopped takes no more calls.
pub async fn prove(
    deps: &Deps,
    caller: &Caller,
    key_digest: Option<&str>,
) -> Result<Proven, HarnessError> {
    // An observer's activation is not its connection's own call.
    if caller.connection.activation {
        return Err(refused());
    }
    let key = match (&caller.context, key_digest) {
        (Some(context), None) => by_context(deps, context).await?,
        (None, Some(digest)) if is_registrant(deps, &caller.connection, ENDPOINT_ID).await? => {
            match fingerprint(digest) {
                Some(fingerprint) => find(deps, &fingerprint).await?,
                None => None,
            }
        }
        _ => None,
    };
    let key = key.ok_or_else(refused)?;
    let turn = running_turn(deps, &key.session_id, &key.harness).await?;
    Ok(Proven {
        turn: turn.filter(|turn| !turn.stopping).ok_or_else(no_turn)?,
        gated: key.gated,
    })
}

async fn by_context(deps: &Deps, context: &Value) -> Result<Option<ChatKey>, HarnessError> {
    let (Some(session_id), Some(key)) = (context["session_id"].as_str(), context["key"].as_str())
    else {
        return Ok(None);
    };
    let row = get(deps, session_id).await?;
    Ok(row.filter(|row| row.fingerprint.get(..CONTEXT_KEY_LEN) == Some(key)))
}

pub(crate) fn register_functions(iii: &IIIClient, deps: &Arc<Deps>) {
    use crate::quiet_traces::register as quiet;
    quiet(iii, deps, REGISTER_ID, REGISTER_DESC, |d, r| async move {
        register(&d, r, RelayCaller::current()).await
    });
    quiet(iii, deps, REVOKE_ID, REVOKE_DESC, |d, r| async move {
        revoke(&d, r, RelayCaller::current()).await
    });
    quiet(iii, deps, CHECK_ID, CHECK_DESC, |d, r| async move {
        check(&d, r).await
    });
}

#[cfg(test)]
#[path = "chat_key/tests.rs"]
pub(crate) mod tests;
