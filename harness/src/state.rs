//! Durable loop bookkeeping in iii state (harness.md § State).
//!
//! Five scopes: `harness_turn/<session_id>` holds the [`TurnRecord`] (loop
//! progress, per-send options, per-call checkpoints),
//! `harness_prompt/<sha256:hex>` holds each frozen prompt body the records
//! reference ([`PROMPT_SCOPE`]),
//! private `harness_idem/<idempotency_key>` holds the webhook-dedupe row,
//! `harness_queue/<session_id>:<id>` holds one [`QueuedMessage`] per message
//! that arrived while a step was streaming (drained by the loop), and
//! `harness_binding/<binding_id>` holds one [`crate::bindings::Binding`].
//! Binding scopes use the state worker's hidden harness API; ordinary
//! bookkeeping keeps the public `state::*` compatibility surface.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use iii_sdk::IIIClient;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::accounts_facade::conversations;
use crate::error::HarnessError;
use crate::stack::boxed;
use crate::trace_tags::run_hidden;
use crate::types::message::AgentMessage;
use crate::types::turn::{IdemRecord, TurnRecord};

pub const TURN_SCOPE: &str = "harness_turn";
pub const IDEM_SCOPE: &str = "harness_idem";
pub const QUEUE_SCOPE: &str = "harness_queue";
/// Per-session anonymous-usage bookkeeping (`usage_report::UsageRow`): which
/// milestones and outcomes this session has already announced.
pub const USAGE_SCOPE: &str = "harness_usage";
/// One durable observer binding per key (`bindings::Binding`). The observer's
/// metadata holds only this key; everything a delivery needs is here.
pub const BINDING_SCOPE: &str = "harness_binding";
/// Per-owner binding ids. Updated with CAS so capacity reservation and binding
/// insertion are one logical operation across concurrent harness workers.
pub const BINDING_OWNER_SCOPE: &str = "harness_binding_owner";

const STATE_GET_ID: &str = "state::get";
const STATE_SET_ID: &str = "state::set";
const STATE_DELETE_ID: &str = "state::delete";
/// Strict list reader for lifecycle safety: malformed state must not disappear.
pub(crate) async fn list_values<T: serde::de::DeserializeOwned>(
    iii: &IIIClient,
    scope: &str,
    timeout_ms: u64,
) -> Result<Vec<T>, HarnessError> {
    let value = state_list(iii, scope, timeout_ms).await?;
    let values: Vec<Value> = match value {
        Value::Array(values) => values,
        Value::Object(mut map) => match map.remove("values").or_else(|| map.remove("items")) {
            Some(Value::Array(values)) => values,
            Some(_) => return Err(HarnessError::State(format!("malformed list {scope}"))),
            None => map.into_values().collect(),
        },
        _ => return Err(HarnessError::State(format!("malformed list {scope}"))),
    };
    values
        .into_iter()
        .filter(|v| !v.is_null())
        .map(|v| {
            serde_json::from_value(v)
                .map_err(|e| HarnessError::State(format!("malformed {scope} row: {e}")))
        })
        .collect()
}

const STATE_LIST_ID: &str = "state::list";
const STATE_LIST_KEYS_ID: &str = "state::list_keys";
const STATE_LIST_GROUPS_ID: &str = "state::list_groups";
const PRIVATE_STATE_GET_ID: &str = "harness::state::get";
const PRIVATE_STATE_LIST_ID: &str = "harness::state::list";
const STATE_CAS_ID: &str = "harness::state::compare-and-set";
/// The state worker owns no harness knowledge: this worker CLAIMS its private
/// namespace at runtime and the accessors above are registered in response.
pub(crate) const CLAIM_NAMESPACE_ID: &str = "state::claim-namespace";
/// Our namespace is our worker name — the only one the state worker will let
/// us claim (it authorizes on the engine-stamped caller identity).
const NAMESPACE_PREFIX: &str = "harness";

/// Every `state::*` call below is loop bookkeeping that fires several times
/// per turn step — tagged `iii.tag.hidden` so trace UIs stack the spans into
/// the span filter's internal section, hidden by default.
const HIDDEN_FAMILY: &str = "harness state";

pub(crate) async fn state_get(
    iii: &IIIClient,
    scope: &str,
    key: &str,
    timeout_ms: u64,
) -> Result<Value, HarnessError> {
    let private = is_binding_scope(scope);
    let function_id = if private {
        PRIVATE_STATE_GET_ID
    } else {
        STATE_GET_ID
    };
    let call = || async {
        run_hidden(
            HIDDEN_FAMILY,
            iii.call(CallRequest {
                function_id: function_id.into(),
                payload: json!({ "scope": scope, "key": key }),
                action: None,
                timeout_ms: Some(timeout_ms),
            }),
        )
        .await
        .map_err(|e| HarnessError::State(format!("{function_id} {scope}/{key}: {e}")))
    };
    if private {
        with_private_namespace(iii, timeout_ms, call).await
    } else {
        call().await
    }
}

pub(crate) async fn state_set(
    iii: &IIIClient,
    scope: &str,
    key: &str,
    value: Value,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    if is_written_whole(scope) {
        for _ in 0..8 {
            let current = state_get(iii, scope, key, timeout_ms).await?;
            if cas_value(
                iii,
                scope,
                key,
                (!current.is_null()).then_some(current),
                value.clone(),
                timeout_ms,
            )
            .await?
            .is_none()
            {
                return Ok(());
            }
        }
        return Err(HarnessError::State(format!(
            "concurrent lifecycle write {scope}/{key}"
        )));
    }
    run_hidden(
        HIDDEN_FAMILY,
        iii.call(CallRequest {
            function_id: STATE_SET_ID.into(),
            payload: json!({ "scope": scope, "key": key, "value": value }),
            action: None,
            timeout_ms: Some(timeout_ms),
        }),
    )
    .await
    .map(|_| ())
    .map_err(|e| HarnessError::State(format!("{STATE_SET_ID} {scope}/{key}: {e}")))
}

pub(crate) async fn state_delete(
    iii: &IIIClient,
    scope: &str,
    key: &str,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    if is_written_whole(scope) {
        return state_set(iii, scope, key, Value::Null, timeout_ms).await;
    }
    run_hidden(
        HIDDEN_FAMILY,
        iii.call(CallRequest {
            function_id: STATE_DELETE_ID.into(),
            payload: json!({ "scope": scope, "key": key }),
            action: None,
            timeout_ms: Some(timeout_ms),
        }),
    )
    .await
    .map(|_| ())
    .map_err(|e| HarnessError::State(format!("{STATE_DELETE_ID} {scope}/{key}: {e}")))
}

/// Read the turn record for a session (`None` when absent or null), with its
/// frozen prompt texts filled back in from `harness_prompt` ([`put_turn`]
/// stores refs only). The record keeps the refs too.
pub async fn get_turn(
    iii: &IIIClient,
    session_id: &str,
    timeout_ms: u64,
) -> Result<Option<TurnRecord>, HarnessError> {
    let Some(mut record) = get_turn_unhydrated(iii, session_id, timeout_ms).await? else {
        return Ok(None);
    };
    hydrate(iii, &mut record, timeout_ms).await?;
    Ok(Some(record))
}

/// The turn record as stored: prompt refs, no prompt text. For callers that
/// read only its status, turn, calls or context, so a lost prompt body does
/// not fail them. [`put_turn`] writes it back with its refs.
pub async fn get_turn_unhydrated(
    iii: &IIIClient,
    session_id: &str,
    timeout_ms: u64,
) -> Result<Option<TurnRecord>, HarnessError> {
    let mut v = state_get(iii, TURN_SCOPE, session_id, timeout_ms).await?;
    parse_stored_turn(&mut v).map_err(|e| HarnessError::State(format!("turn record parse: {e}")))
}

/// Persist the turn record (whole-record write; the loop holds the only
/// writer per session via the per-session lock).
///
/// A timed-out write is retried ONCE: the record is the loop's source of
/// truth and the write is idempotent, so propagating a transient timeout
/// aborts a whole live turn over nothing. The one observed loss
/// (verify-wake-fix-4 postmortem) was an engine-wide ~10s stall that ended
/// moments after the first wait expired — the retry lands where the
/// propagated error killed the turn. Only timeouts retry; every other
/// failure means the write was REJECTED and must surface.
///
/// The frozen prompt texts go to `harness_prompt` by digest and the stored
/// record carries only the refs ([`dehydrate`]); `record` itself is untouched.
/// Bodies are written first, so a stored ref always points at a stored body.
pub fn put_turn(
    iii: &IIIClient,
    record: &TurnRecord,
    timeout_ms: u64,
) -> impl Future<Output = Result<(), HarnessError>> + Send {
    boxed(|| put_turn_unboxed(iii, record, timeout_ms))
}

async fn put_turn_unboxed(
    iii: &IIIClient,
    record: &TurnRecord,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    let mut stored = record.clone();
    for (digest, text) in dehydrate(&mut stored) {
        store_prompt_body(iii, &digest, &text, timeout_ms).await?;
    }
    let mut value = serde_json::to_value(&stored)
        .map_err(|e| HarnessError::State(format!("turn record serialize: {e}")))?;
    refs_to_stored(&mut value);
    let written =
        set_retrying_timeout(iii, TURN_SCOPE, &record.session_id, value, timeout_ms).await;
    mark_turn_changed(&record.session_id);
    match &written {
        Ok(()) => conversations::note(iii, record),
        Err(_) => conversations::doubt(iii, conversations::Kind::Iii, &record.session_id),
    }
    written
}

/// `state::set`, retried ONCE when it times out (see [`put_turn`]).
async fn set_retrying_timeout(
    iii: &IIIClient,
    scope: &str,
    key: &str,
    value: Value,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    match state_set(iii, scope, key, value.clone(), timeout_ms).await {
        Err(e) if is_timeout(&e) => {
            tracing::warn!(scope, key, error = %e, "state write timed out; retrying once");
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            state_set(iii, scope, key, value, timeout_ms).await
        }
        other => other,
    }
}

/// Persist a terminal turn record ([`put_turn`]) and, only when the write
/// timed out, read the record back once: the write may have committed with
/// its acknowledgement lost, and the finalizer must not fail over a record
/// that is already stored ([`confirm_terminal_write`]).
pub async fn put_terminal_turn(
    iii: &IIIClient,
    record: &TurnRecord,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    let written = put_turn(iii, record, timeout_ms).await;
    confirm_terminal_write(record, written, || {
        get_turn_unhydrated(iii, &record.session_id, timeout_ms)
    })
    .await
}

/// Settle the outcome of a terminal write. A success or a rejection (any
/// error but a timeout) returns as it is, with no read. A timeout reads the
/// record back once through `read_back`: it is a success when the stored
/// record equals `record` in the form the store keeps ([`stored_form`]), and
/// the original error otherwise (no record, a different one, a failed read,
/// or a `record` that does not survive the store's round trip).
pub(crate) async fn confirm_terminal_write<F, Fut>(
    record: &TurnRecord,
    written: Result<(), HarnessError>,
    read_back: F,
) -> Result<(), HarnessError>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<Option<TurnRecord>, HarnessError>>,
{
    settle_terminal_write(record, written, read_back, stored_form).await
}

/// [`confirm_terminal_write`], with `expected` computing the stored form of
/// the written record.
async fn settle_terminal_write<F, Fut>(
    record: &TurnRecord,
    written: Result<(), HarnessError>,
    read_back: F,
    expected: fn(&TurnRecord) -> Option<Value>,
) -> Result<(), HarnessError>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<Option<TurnRecord>, HarnessError>>,
{
    let error = match written {
        Err(error) if is_timeout(&error) => error,
        other => return other,
    };
    let confirmed = match read_back().await {
        Ok(Some(stored)) => match (stored_form(&stored), expected(record)) {
            (Some(stored), Some(expected)) => stored == expected,
            _ => false,
        },
        Ok(None) => false,
        Err(read_error) => {
            tracing::warn!(session_id = %record.session_id, error = %read_error, "could not read back a timed-out terminal write");
            false
        }
    };
    if !confirmed {
        return Err(error);
    }
    tracing::warn!(session_id = %record.session_id, %error, "terminal write timed out but its record is stored");
    Ok(())
}

/// A turn record as the store keeps it, serialized: prompt texts moved to
/// their refs ([`dehydrate`]), passed once through JSON text as the write and
/// its readback carry it (a float can change on its first text round trip, so
/// it compares as the readback returns it), then put through the same steps
/// as a write and its readback ([`stored_round_trip`]), so the fields serde
/// never writes (such as `recall_context`) and the optional fields set to
/// `null` (read back as absent) are gone. `None` when it does not survive that.
fn stored_form(record: &TurnRecord) -> Option<Value> {
    let mut stored = record.clone();
    dehydrate(&mut stored);
    let text = serde_json::to_string(&stored).ok()?;
    stored_round_trip(serde_json::from_str(&text).ok()?)
}

/// A serialized turn record after the store's round trip: refs moved into
/// their text fields ([`refs_to_stored`]), parsed back ([`parse_stored_turn`])
/// and serialized again. `None` when it does not parse to a record.
fn stored_round_trip(mut value: Value) -> Option<Value> {
    refs_to_stored(&mut value);
    let parsed = parse_stored_turn(&mut value).ok()??;
    serde_json::to_value(&parsed).ok()
}

/// Frozen prompt and skill-index bodies, content-addressed: the key is
/// [`prompt_digest`] of the text, the value `{ "body", "created_at" }`. Turn
/// records reference them (`system_prompt_ref`, `baseline_ref`), so one
/// prompt shared by hundreds of sessions is stored once and every record
/// write stays small. Bodies never change; `created_at` is the last write.
pub(crate) const PROMPT_SCOPE: &str = "harness_prompt";

pub(crate) fn prompt_digest(text: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
}

/// Where each ref sits in a stored record: `{"$ref": <digest>}` in its
/// text's own field. A harness from before refs parses that field as an
/// optional string and ignores unknown fields, so a ref under a field of its
/// own would read there as "no prompt": the session would run without its
/// prompt, and that harness's next write would drop the ref for good. An
/// object where it expects a string fails its parse instead.
const STORED_REFS: [(&str, &str, &str); 2] = [
    ("/options", "system_prompt", "system_prompt_ref"),
    ("/options/skill_context", "baseline", "baseline_ref"),
];

fn refs_to_stored(record: &mut Value) {
    for (at, text, slot) in STORED_REFS {
        if let Some(fields) = record.pointer_mut(at).and_then(Value::as_object_mut)
            && let Some(digest) = fields.remove(slot)
        {
            fields.insert(text.to_owned(), json!({ "$ref": digest }));
        }
    }
}

/// A stored turn record (`None` for null), its refs moved back to their own
/// fields ([`refs_to_stored`] undone). `record` stays readable when the parse
/// fails ([`read_listed_turn`] still needs its refs).
fn parse_stored_turn(record: &mut Value) -> serde_json::Result<Option<TurnRecord>> {
    for (at, text, slot) in STORED_REFS {
        if let Some(fields) = record.pointer_mut(at).and_then(Value::as_object_mut)
            && let Some(digest) = fields.get_mut(text).and_then(|t| t.get_mut("$ref"))
        {
            let digest = digest.take();
            fields.remove(text);
            fields.insert(slot.to_owned(), digest);
        }
    }
    Option::<TurnRecord>::deserialize(&*record)
}

/// Every `sha256:` string in a stored record: the prompt refs of a record
/// this build cannot parse, wherever the build that wrote it keeps them.
/// Anything else it picks up only keeps a body longer.
fn digests_in(value: &Value, digests: &mut BTreeSet<String>) {
    match value {
        Value::String(s) if s.starts_with("sha256:") => {
            digests.insert(s.clone());
        }
        Value::Array(items) => items.iter().for_each(|v| digests_in(v, digests)),
        Value::Object(fields) => fields.values().for_each(|v| digests_in(v, digests)),
        _ => {}
    }
}

/// The record's frozen texts, each with its `harness_prompt` ref.
fn prompt_fields(record: &mut TurnRecord) -> Vec<(&mut Option<String>, &mut Option<String>)> {
    let options = &mut record.options;
    let mut fields = vec![(&mut options.system_prompt, &mut options.system_prompt_ref)];
    if let Some(context) = options.skill_context.as_mut() {
        fields.push((&mut context.baseline, &mut context.baseline_ref));
    }
    fields
}

/// Move each frozen text present in `record` to its ref; returns the
/// `(digest, text)` bodies to store. A ref without its text (a listed record)
/// stays as it is.
pub(crate) fn dehydrate(record: &mut TurnRecord) -> Vec<(String, String)> {
    prompt_fields(record)
        .into_iter()
        .filter_map(|(text, slot)| {
            let text = text.take()?;
            let digest = prompt_digest(&text);
            *slot = Some(digest.clone());
            Some((digest, text))
        })
        .collect()
}

/// Fill each frozen text that is absent but referenced. A ref whose body is
/// gone is an error: an empty prompt would re-resolve and change the session.
pub(crate) async fn hydrate(
    iii: &IIIClient,
    record: &mut TurnRecord,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    let session_id = record.session_id.clone();
    for (text, slot) in prompt_fields(record) {
        if let (None, Some(digest)) = (&*text, &*slot) {
            *text = Some(load_prompt_body(iii, digest, &session_id, timeout_ms).await?);
        }
    }
    Ok(())
}

/// How long this process trusts, without asking the store, that a body it
/// wrote is still there; its next write after that stores the body again.
/// Short on purpose. The store can lose a body behind this process (a reset,
/// or a crash between its scope files: the state worker flushes scopes in no
/// fixed order), and [`BODY_CACHE`] hides the loss from this process's reads
/// until a restart. Writing the body again within minutes mends every record
/// that references it. Cost: one body write per prompt in use per window.
///
/// It also keeps the `created_at` of a body a new record starts referencing
/// within minutes of now, far under the collector's grace. A rewrite that
/// lands between the collector's read and its delete is held off by
/// [`PROMPT_WRITES`].
const KNOWN_BODY_TTL_MS: i64 = 5 * 60 * 1000;

/// Digests this process wrote, with when.
static KNOWN_BODIES: std::sync::Mutex<BTreeMap<String, i64>> =
    std::sync::Mutex::new(BTreeMap::new());

/// Held by a body write, and by [`collect_prompt_bodies`] from its read of a
/// body to its delete: the state worker has no conditional delete, so a body
/// written again in between would otherwise go with it.
// ponytail: in-process only; another harness process sharing the store can
// still rewrite a body inside that window (milliseconds, once a day).
static PROMPT_WRITES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn store_prompt_body(
    iii: &IIIClient,
    digest: &str,
    text: &str,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    // Before the skip below: a body this process does not write again must
    // still read back here if the store has lost it since.
    remember_body(digest, text);
    let now = AgentMessage::now_ms();
    let fresh = |known: &BTreeMap<String, i64>| {
        known
            .get(digest)
            .is_some_and(|at| now - at < KNOWN_BODY_TTL_MS)
    };
    if fresh(&KNOWN_BODIES.lock().unwrap_or_else(|e| e.into_inner())) {
        return Ok(());
    }
    let _writes = PROMPT_WRITES.lock().await;
    let body = json!({ "body": text, "created_at": now });
    set_retrying_timeout(iii, PROMPT_SCOPE, digest, body, timeout_ms).await?;
    let mut known = KNOWN_BODIES.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|_, at| now - *at < KNOWN_BODY_TTL_MS);
    known.insert(digest.to_owned(), now);
    Ok(())
}

/// Delete each body that `referenced` lacks and that was last written before
/// `cutoff`; returns how many went. One body failing warns and moves on: a
/// body kept too long is harmless.
pub(crate) async fn collect_prompt_bodies(
    iii: &IIIClient,
    referenced: &BTreeSet<String>,
    cutoff: i64,
    timeout_ms: u64,
) -> Result<u64, HarnessError> {
    let digests = parse_keys(&state_list_keys(iii, PROMPT_SCOPE, timeout_ms).await?);
    let mut collected = 0;
    for digest in digests.iter().filter(|d| !referenced.contains(*d)) {
        let _writes = PROMPT_WRITES.lock().await;
        let deleted = async {
            let body = state_get(iii, PROMPT_SCOPE, digest, timeout_ms).await?;
            if !body["created_at"].as_i64().is_some_and(|at| at < cutoff) {
                return Ok(false);
            }
            state_delete(iii, PROMPT_SCOPE, digest, timeout_ms).await?;
            Ok::<_, HarnessError>(true)
        }
        .await;
        match deleted {
            Ok(true) => {
                KNOWN_BODIES
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(digest);
                collected += 1;
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(%digest, error = %e, "could not collect a prompt body"),
        }
    }
    Ok(collected)
}

/// Bodies this process wrote or read back. They never change, so an entry
/// never goes stale. A written body enters too: [`store_prompt_body`] skips
/// a body this process wrote minutes ago, and the records written since must
/// still read back here when the store has lost it.
// ponytail: FIFO, not LRU; the live stack has ~40 distinct bodies.
static BODY_CACHE: std::sync::Mutex<VecDeque<(String, String)>> =
    std::sync::Mutex::new(VecDeque::new());
const BODY_CACHE_CAP: usize = 256;

async fn load_prompt_body(
    iii: &IIIClient,
    digest: &str,
    session_id: &str,
    timeout_ms: u64,
) -> Result<String, HarnessError> {
    let cached = BODY_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(d, _)| d == digest)
        .map(|(_, body)| body.clone());
    if let Some(body) = cached {
        return Ok(body);
    }
    let value = state_get(iii, PROMPT_SCOPE, digest, timeout_ms).await?;
    let body = value
        .get("body")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            HarnessError::State(format!("missing prompt body {digest} for {session_id}"))
        })?
        .to_owned();
    // Bodies are content-addressed: a body that does not hash to its key was
    // written by something else and is neither used nor cached.
    if prompt_digest(&body) != digest {
        return Err(HarnessError::State(format!(
            "prompt body {digest} for {session_id} does not match its digest"
        )));
    }
    remember_body(digest, &body);
    Ok(body)
}

/// Enter a body into [`BODY_CACHE`], once.
fn remember_body(digest: &str, body: &str) {
    let mut cache = BODY_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.iter().any(|(d, _)| d == digest) {
        return;
    }
    if cache.len() >= BODY_CACHE_CAP {
        cache.pop_front();
    }
    cache.push_back((digest.to_owned(), body.to_owned()));
}

/// Whether a [`hydrate`] error says a body is gone for good (absent, or not the
/// text its digest names) rather than a failed store read a retry can still
/// load. String-matched for the same reason as [`is_timeout`].
pub(crate) fn is_lost_prompt_body(error: &HarnessError) -> bool {
    let message = error.to_string();
    message.contains("missing prompt body") || message.contains("does not match its digest")
}

/// Whether a state error is the caller-side invocation timeout (the SDK's
/// wording, carried through [`state_set`]'s error mapping). String-matched
/// because `HarnessError::State` flattens the SDK error to text.
pub(crate) fn is_timeout(error: &HarnessError) -> bool {
    error.to_string().contains("timed out")
}

pub async fn delete_turn(
    iii: &IIIClient,
    session_id: &str,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    let deleted = state_delete(iii, TURN_SCOPE, session_id, timeout_ms).await;
    mark_turn_changed(session_id);
    match &deleted {
        Ok(()) => conversations::forget(iii, conversations::Kind::Iii, session_id),
        Err(_) => conversations::doubt(iii, conversations::Kind::Iii, session_id),
    }
    deleted
}

/// Turn keys this process wrote or deleted since the orphan redrive's last
/// [`read_changed_turns`] drained them. Marked after the write, even a failed
/// one (a timed-out write may still have landed), so a pass that drains the
/// set reads the key after the write.
static CHANGED_TURNS: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());

fn mark_turn_changed(key: &str) {
    CHANGED_TURNS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key.to_owned());
    let watched = WATCHED_TURNS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(changes) = watched.get(key).and_then(Weak::upgrade) {
        changes.fetch_add(1, Ordering::SeqCst);
    }
}

/// The changes of the turn records that something here goes by for a while
/// ([`turn_changes`]).
static WATCHED_TURNS: std::sync::Mutex<BTreeMap<String, Weak<AtomicU64>>> =
    std::sync::Mutex::new(BTreeMap::new());

/// Counts the times this process wrote or deleted the turn record of
/// `session_id`, for as long as it is held: what was read of it before the count
/// went on may not be true any more. A write from outside the harness isn't counted.
pub(crate) fn turn_changes(session_id: &str) -> Arc<AtomicU64> {
    let mut watched = WATCHED_TURNS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(changes) = watched.get(session_id).and_then(Weak::upgrade) {
        return changes;
    }
    watched.retain(|_, changes| changes.strong_count() > 0);
    let changes = Arc::new(AtomicU64::new(0));
    watched.insert(session_id.to_owned(), Arc::downgrade(&changes));
    changes
}

/// List every turn record (the pending-call sweep scans these). Keys first,
/// then one `state::get` per key: the scope keeps one record per session ever
/// run, and a single `state::list` reply crossed the engine's 16 MiB frame
/// cap, which wedged the state worker's connection. Records come back as
/// stored (prompt refs, no prompt text): read the text through [`get_turn`].
// ponytail: sequential gets; bounded concurrency if the sweep gets slow.
pub async fn list_turns(iii: &IIIClient, timeout_ms: u64) -> Result<TurnListing, HarnessError> {
    let keys = parse_keys(&state_list_keys(iii, TURN_SCOPE, timeout_ms).await?);
    let mut listing = TurnListing {
        records: Vec::with_capacity(keys.len()),
        unparsed_refs: BTreeSet::new(),
        unparsed: Vec::new(),
    };
    for key in keys {
        match read_listed_turn(iii, &key, timeout_ms).await? {
            Ok(record) => listing.records.extend(record),
            Err(raw) => {
                digests_in(&raw, &mut listing.unparsed_refs);
                listing.unparsed.push(unparsed_turn(&key, &raw));
            }
        }
    }
    Ok(listing)
}

/// The whole turn scope, as [`list_turns`] reads it.
#[derive(Debug)]
pub struct TurnListing {
    pub records: Vec<TurnRecord>,
    /// The digests ([`digests_in`]) of the stored records left out of
    /// `records` because they do not parse here, e.g. written by a build with
    /// a newer record shape. That build reads them again, so their bodies are
    /// still in use.
    pub unparsed_refs: BTreeSet<String>,
    /// Those records, in what tells whether an account's folder may go.
    pub(crate) unparsed: Vec<conversations::Turn>,
}

/// One listed key's record. `None` when the key was deleted after it was
/// listed (null, skipped silently); as stored when it no longer parses
/// (warned).
async fn read_listed_turn(
    iii: &IIIClient,
    key: &str,
    timeout_ms: u64,
) -> Result<Result<Option<TurnRecord>, Value>, HarnessError> {
    let mut value = state_get(iii, TURN_SCOPE, key, timeout_ms).await?;
    Ok(parse_stored_turn(&mut value).map_err(|e| {
        tracing::warn!(session_id = %key, error = %e, "skipping unparseable turn record");
        value
    }))
}

/// The stored record of a session, in what counts for its account.
pub(crate) async fn stored_turn(
    iii: &IIIClient,
    session_id: &str,
    timeout_ms: u64,
) -> Result<Option<conversations::Turn>, HarnessError> {
    Ok(match read_listed_turn(iii, session_id, timeout_ms).await? {
        Ok(record) => record.as_ref().map(conversations::Turn::from),
        Err(raw) => Some(unparsed_turn(session_id, &raw)),
    })
}

fn unparsed_turn(session_id: &str, raw: &Value) -> conversations::Turn {
    conversations::Turn::unparsed(conversations::Kind::Iii, session_id, raw)
}

/// The orphan redrive's read: only what changed since its last pass. Every
/// `state::get` is a root trace carrying the whole record, so re-reading every
/// session ever run each pass flooded the trace store.
///
/// `view` maps each turn key to whether its record was last seen awaiting a
/// step ([`TurnRecord::awaits_step`], an orphan candidate). One
/// `state::list_keys`, then a read of each key that is new to the view (an
/// empty view reads them all: the first pass after boot), that this process
/// wrote or deleted since the last pass, or that was last seen awaiting a
/// step. Keys gone from `list_keys` leave the view. Returns the records read,
/// which include every one awaiting a step. Callers serialize passes over one
/// view (a stale pass must not overwrite a newer one's entries).
///
/// Limitation: an EXISTING key rewritten behind this process's writes (by a
/// second harness process, a state-store rollback, a console edit) is seen
/// only at the next full read: the pending sweep's
/// ([`crate::inflight::read_all_turns`], daily by default) or the first pass
/// after boot. New keys from other processes are still seen.
pub async fn read_changed_turns(
    iii: &IIIClient,
    view: &mut BTreeMap<String, bool>,
    timeout_ms: u64,
) -> Result<Vec<TurnRecord>, HarnessError> {
    let changed = std::mem::take(&mut *CHANGED_TURNS.lock().unwrap_or_else(|e| e.into_inner()));
    let read = async {
        let keys: BTreeSet<String> =
            parse_keys(&state_list_keys(iii, TURN_SCOPE, timeout_ms).await?)
                .into_iter()
                .collect();
        view.retain(|key, _| keys.contains(key));
        let mut records = Vec::new();
        for key in keys {
            if view.get(&key) == Some(&false) && !changed.contains(&key) {
                continue;
            }
            let record = read_listed_turn(iii, &key, timeout_ms)
                .await?
                .ok()
                .flatten();
            view.insert(key, record.as_ref().is_some_and(TurnRecord::awaits_step));
            records.extend(record);
        }
        Ok(records)
    }
    .await;
    if read.is_err() {
        // Re-mark what this pass drained: a failed pass loses no write.
        CHANGED_TURNS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(changed);
    }
    read
}

/// Read one observer binding (`None` when absent or null).
pub async fn get_binding(
    iii: &IIIClient,
    id: &str,
    timeout_ms: u64,
) -> Result<Option<crate::bindings::Binding>, HarnessError> {
    let v = state_get(iii, BINDING_SCOPE, id, timeout_ms).await?;
    if v.is_null() {
        return Ok(None);
    }
    serde_json::from_value(v)
        .map(Some)
        .map_err(|e| HarnessError::State(format!("binding parse: {e}")))
}

/// Swap a binding record only if it still holds `expected`. `Ok(None)` means
/// the swap happened; `Ok(Some(current))` means someone else moved it first
/// and `current` is what is there now.
///
/// The claim path needs this: `get` then `put` cannot tell "nobody else fired"
/// from "two fires read the same count and both wrote", which loses a delivery
/// and lets a bounded lifecycle over-spend.
pub async fn cas_binding(
    iii: &IIIClient,
    expected: Option<&crate::bindings::Binding>,
    next: &crate::bindings::Binding,
    timeout_ms: u64,
) -> Result<Option<Value>, HarnessError> {
    let expected_value = match expected {
        Some(b) => Some(
            serde_json::to_value(b)
                .map_err(|e| HarnessError::State(format!("binding serialize: {e}")))?,
        ),
        None => None,
    };
    let value = serde_json::to_value(next)
        .map_err(|e| HarnessError::State(format!("binding serialize: {e}")))?;
    cas_value(
        iii,
        BINDING_SCOPE,
        &next.id,
        expected_value,
        value,
        timeout_ms,
    )
    .await
}

/// Delete a binding only while it still equals the caller's snapshot.
pub async fn cas_delete_binding(
    iii: &IIIClient,
    expected: &crate::bindings::Binding,
    timeout_ms: u64,
) -> Result<bool, HarnessError> {
    let expected_value = serde_json::to_value(expected)
        .map_err(|e| HarnessError::State(format!("binding serialize: {e}")))?;
    Ok(cas_value(
        iii,
        BINDING_SCOPE,
        &expected.id,
        Some(expected_value),
        Value::Null,
        timeout_ms,
    )
    .await?
    .is_none())
}

pub(crate) async fn cas_value(
    iii: &IIIClient,
    scope: &str,
    key: &str,
    expected: Option<Value>,
    value: Value,
    timeout_ms: u64,
) -> Result<Option<Value>, HarnessError> {
    let mut payload = json!({ "scope": scope, "key": key, "value": value });
    if let Some(expected) = expected {
        payload["expected"] = expected;
    }
    let resp = with_private_namespace(iii, timeout_ms, || async {
        run_hidden(
            HIDDEN_FAMILY,
            iii.call(CallRequest {
                function_id: STATE_CAS_ID.into(),
                payload: payload.clone(),
                action: None,
                timeout_ms: Some(timeout_ms),
            }),
        )
        .await
        .map_err(|e| HarnessError::State(format!("{STATE_CAS_ID} {scope}/{key}: {e}")))
    })
    .await?;
    if resp.get("swapped").and_then(Value::as_bool) == Some(true) {
        Ok(None)
    } else {
        Ok(Some(resp.get("current").cloned().unwrap_or(Value::Null)))
    }
}

/// Every live binding — the owner-gone sweep and the per-owner cap read this.
pub async fn list_bindings(
    iii: &IIIClient,
    timeout_ms: u64,
) -> Result<Vec<crate::bindings::Binding>, HarnessError> {
    Ok(parse_list(
        &state_list(iii, BINDING_SCOPE, timeout_ms).await?,
    ))
}

pub(crate) async fn state_list(
    iii: &IIIClient,
    scope: &str,
    timeout_ms: u64,
) -> Result<Value, HarnessError> {
    let private = is_binding_scope(scope);
    let function_id = if private {
        PRIVATE_STATE_LIST_ID
    } else {
        STATE_LIST_ID
    };
    let call = || async {
        run_hidden(
            HIDDEN_FAMILY,
            iii.call(CallRequest {
                function_id: function_id.into(),
                payload: json!({ "scope": scope }),
                action: None,
                timeout_ms: Some(timeout_ms),
            }),
        )
        .await
        .map_err(|e| HarnessError::State(format!("{function_id} {scope}: {e}")))
    };
    if private {
        with_private_namespace(iii, timeout_ms, call).await
    } else {
        call().await
    }
}

/// Public scopes only: the state worker has no private `list_keys` accessor.
async fn state_list_keys(
    iii: &IIIClient,
    scope: &str,
    timeout_ms: u64,
) -> Result<Value, HarnessError> {
    run_hidden(
        HIDDEN_FAMILY,
        iii.call(CallRequest {
            function_id: STATE_LIST_KEYS_ID.into(),
            payload: json!({ "scope": scope }),
            action: None,
            timeout_ms: Some(timeout_ms),
        }),
    )
    .await
    .map_err(|e| HarnessError::State(format!("{STATE_LIST_KEYS_ID} {scope}: {e}")))
}

/// Ask the state worker to reserve our binding scopes and register
/// `harness::state::*`. Idempotent: re-claiming an owned namespace is a
/// no-op, so this is safe to call on every miss.
async fn claim_private_namespace(iii: &IIIClient, timeout_ms: u64) -> Result<(), HarnessError> {
    run_hidden(
        HIDDEN_FAMILY,
        iii.call(CallRequest {
            function_id: CLAIM_NAMESPACE_ID.into(),
            payload: json!({
                "functions_prefix": NAMESPACE_PREFIX,
                "scopes": PRIVATE_SCOPES,
            }),
            action: None,
            timeout_ms: Some(timeout_ms),
        }),
    )
    .await
    .map(|_| ())
    .map_err(|e| HarnessError::State(format!("{CLAIM_NAMESPACE_ID}: {e}")))
}

/// Claim the private namespace once at boot, before the first private read
/// (`held_queue::hold_at_boot`). Without it that read targets a
/// `harness::state::*` accessor the state worker has not registered yet: the
/// engine logs the miss as a `Function not found` ERROR before
/// [`with_private_namespace`] claims and retries. Best-effort: on failure the
/// miss-then-claim path still covers it (and a later state restart).
pub async fn claim_private_namespace_at_boot(iii: &IIIClient, timeout_ms: u64) {
    if let Err(error) = claim_private_namespace(iii, timeout_ms).await {
        tracing::warn!(
            %error,
            "could not claim the private state namespace at boot; the first private call claims it"
        );
    }
}

/// The state worker only registers `harness::state::*` once we have claimed
/// our namespace, and a state restart with a volatile adapter forgets the
/// claim. So a MISSING accessor is not fatal: claim (idempotent) and retry
/// once. This single path also covers first boot and a state worker that came
/// up after us — no boot ordering, no configuration.
async fn with_private_namespace<F, Fut>(
    iii: &IIIClient,
    timeout_ms: u64,
    call: F,
) -> Result<Value, HarnessError>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<Value, HarnessError>>,
{
    match call().await {
        Err(error)
            if is_unregistered_accessor(&error) || error.to_string().contains("INVALID_SCOPE") =>
        {
            claim_private_namespace(iii, timeout_ms).await?;
            call().await
        }
        outcome => outcome,
    }
}

/// Whether an error says the accessor itself is not registered (as opposed to
/// the state worker being down, which a claim cannot fix).
fn is_unregistered_accessor(error: &HarnessError) -> bool {
    let message = error.to_string();
    message.contains("function_not_found") || message.contains("not found")
}

/// Every scope the private namespace claims, and so every scope the
/// `harness::state::*` accessors serve: one list, so the claim and the
/// routing ([`is_binding_scope`]) cannot drift apart.
const PRIVATE_SCOPES: [&str; 21] = [
    crate::ask_store::SCOPE,
    IDEM_SCOPE,
    BINDING_SCOPE,
    BINDING_OWNER_SCOPE,
    crate::hooks::recall::SCOPE,
    crate::functions::delete_session_tree::OPERATIONS,
    crate::functions::delete_session_tree::GUARDS,
    crate::functions::delete_session_tree::DISPATCHES,
    // One ring every harness instance updates with compare-and-set; it names
    // every conversation's title, so agents' public state reads never see it.
    crate::autocompact::LOG_SCOPE,
    // Foreign turn records: a public state write could start or end a turn
    // that another harness runs.
    crate::functions::ext_turn::SCOPE,
    // The turn loop is its only writer and the list is re-told to the model,
    // so an agent's public state call must not reach it.
    crate::todo::SCOPE,
    // A public state write could start a chat the person stopped.
    crate::limit_wait::SCOPE,
    // A public write could point a key at another chat.
    crate::chat_key::SCOPE,
    crate::chat_key::FINGERPRINT_SCOPE,
    // What the person always allows in a conversation: no agent adds to it.
    crate::limits::SCOPE,
    // It goes to an agent of another harness with the person's next message.
    crate::said::SCOPE,
    // What a chat's agent has read of its messages: closed to other workers.
    crate::steered::SCOPE,
    // Command lines, which `shell::list` keeps from agents.
    crate::background::SCOPE,
    // An agent that took its conversation out would have guesses repeated.
    crate::private_form::LISTS_SCOPE,
    crate::private_form::AWAY_SCOPE,
    // Messages no agent may read before the person allows them.
    crate::tell::held::SCOPE,
];

pub(crate) fn is_binding_scope(scope: &str) -> bool {
    PRIVATE_SCOPES.contains(&scope)
}

/// The private scopes [`state_set`] and [`state_delete`] serve, by
/// compare-and-set: the state worker refuses a claimed scope to its public
/// functions. The others are only ever swapped by who owns them.
fn is_written_whole(scope: &str) -> bool {
    is_deletion_scope(scope)
        || matches!(
            scope,
            crate::ask_store::SCOPE
                | IDEM_SCOPE
                | crate::todo::SCOPE
                | crate::chat_key::SCOPE
                | crate::chat_key::FINGERPRINT_SCOPE
                | crate::limits::SCOPE
                | crate::said::SCOPE
                | crate::steered::SCOPE
                | crate::background::SCOPE
                | crate::private_form::LISTS_SCOPE
                | crate::private_form::AWAY_SCOPE
                | crate::tell::held::SCOPE
        )
}

fn is_deletion_scope(scope: &str) -> bool {
    matches!(
        scope,
        crate::functions::delete_session_tree::OPERATIONS
            | crate::functions::delete_session_tree::GUARDS
            | crate::functions::delete_session_tree::DISPATCHES
    )
}

/// Tolerate the two `state::list` shapes seen across engines: a bare array of
/// values, or `{ "values": [...] }` / `{ "items": [...] }` / a key→value map.
pub(crate) fn parse_list<T: serde::de::DeserializeOwned>(v: &Value) -> Vec<T> {
    let candidates: Vec<&Value> = match v {
        Value::Array(items) => items.iter().collect(),
        Value::Object(map) => {
            if let Some(Value::Array(items)) = map.get("values").or_else(|| map.get("items")) {
                items.iter().collect()
            } else {
                map.values().collect()
            }
        }
        _ => return Vec::new(),
    };
    candidates
        .into_iter()
        .filter_map(|c| serde_json::from_value::<T>(c.clone()).ok())
        .collect()
}

/// Every key of `scope` (`state::list_keys`).
pub(crate) async fn list_keys(
    iii: &IIIClient,
    scope: &str,
    timeout_ms: u64,
) -> Result<Vec<String>, HarnessError> {
    Ok(parse_keys(&state_list_keys(iii, scope, timeout_ms).await?))
}

/// Every public scope (`state::list_groups`).
pub(crate) async fn list_groups(
    iii: &IIIClient,
    timeout_ms: u64,
) -> Result<Vec<String>, HarnessError> {
    let listed = run_hidden(
        HIDDEN_FAMILY,
        iii.call(CallRequest {
            function_id: STATE_LIST_GROUPS_ID.into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(timeout_ms),
        }),
    )
    .await
    .map_err(|e| HarnessError::State(format!("{STATE_LIST_GROUPS_ID}: {e}")))?;
    Ok(parse_names(&listed, "groups"))
}

/// `state::list_keys` replies `{ "keys": [...] }`; a bare array is tolerated too.
fn parse_keys(v: &Value) -> Vec<String> {
    parse_names(v, "keys")
}

/// The names under `field` (`{ "<field>": [...] }`), or a bare array.
fn parse_names(v: &Value, field: &str) -> Vec<String> {
    let keys = v.get(field).unwrap_or(v);
    keys.as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| k.as_str().map(str::to_owned))
        .collect()
}

/// One message parked while a step was streaming, waiting for the loop's
/// drain to append it to the transcript (harness.md § Concurrency & steering).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QueuedMessage {
    pub id: String,
    pub session_id: String,
    pub message: AgentMessage,
    /// Deterministic transcript entry id the drain appends under, so a
    /// redelivered drain is a no-op.
    pub entry_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Value>,
    /// The chat whose agent sent it; absent when none is known to have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<crate::calling_chat::Sender>,
    /// How the message reached the session: `direct` is a person (or a
    /// client acting as one), `notification` an observer or system notice,
    /// `invoked-agent` a sub-agent's opening task. Absent on rows parked by
    /// a harness that predates the field. The console hides every row that
    /// is not `direct` from the person's queued-messages strip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<crate::functions::send::DeliveryChannel>,
    /// When a person's own message was queued, in ms, or released after it was
    /// held; absent on any other row.
    /// Unlike `queued_at` it stays when the queue is reordered, and it tells a
    /// message that came with or after a stop from one that waited before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_at: Option<i64>,
    /// What the send named for the turn this message starts, on a session
    /// another harness runs; absent on iii's rows, which run on the
    /// session's turn options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_opts: Option<crate::functions::ext_turn::TurnOpts>,
    /// The person said it aloud, in a side chat: what its send said of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<crate::side_chat::voice::SpokenMessage>,
    /// Its send asked for it (`options.hold_on_restart`): the harness holds it
    /// when it starts again and at `harness::stop_and_hold`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold_on_restart: bool,
    /// Held: it keeps its place, and no turn reads it until
    /// `harness::resume_queued` or the person's next message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// What it is held for, or was before it was released. Absent on a message
    /// that never was.
    #[serde(flatten, with = "crate::held_queue::stored")]
    #[schemars(with = "crate::held_queue::stored::Stored")]
    pub held_for: Option<crate::held_queue::HeldFor>,
    /// Who has it open to edit ([`crate::functions::hold_queued`]), while it is held for
    /// that.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub editors: Vec<String>,
    /// It starts a fresh session, so no turn reads past it
    /// ([`crate::stands_alone`]). Absent on an ordinary message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alone: Option<crate::stands_alone::Alone>,
    /// It waits for the running turn to end instead of joining it, and gets a turn of
    /// its own (`options.after_turn`). `harness::send_queued` takes the mark off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after_turn: bool,
    /// The model and the effort in `picks` or `turn_opts` are what the conversation was
    /// set to (`options.model_follows` of its send), so `harness::repick_queued` changes
    /// them. Without the mark they are the message's own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub model_follows: bool,
    /// What its send picked for that turn, in iii's own loop: any other queued message
    /// runs on the session's turn options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picks: Option<crate::stands_alone::Picks>,
    /// `options.carry_on` of its send, in iii's own loop; another harness's is
    /// in `turn_opts`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carry_on: bool,
    /// When that was asked (epoch ms). Unlike `queued_at` it stays when the queue is reordered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carry_on_at: Option<i64>,
    pub queued_at: i64,
}

impl QueuedMessage {
    /// When its send asked to be carried on (`options.carry_on`), if it did: as it was
    /// queued, so delivered twice it asks for nothing anew. News asks for nothing.
    pub(crate) fn carry_on_asked_at(&self) -> Option<i64> {
        let (asks, at) = match &self.turn_opts {
            Some(opts) => (opts.carry_on && !opts.news, opts.carry_on_at),
            None => (self.carry_on, self.carry_on_at),
        };
        asks.then(|| at.unwrap_or(self.queued_at))
    }
}

/// Enqueue a message under a fresh unique key — a blind write, safe without
/// the session lock.
pub async fn enqueue_message(
    iii: &IIIClient,
    row: &QueuedMessage,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    let key = queue_key(&row.session_id, &row.id);
    let value = serde_json::to_value(row)
        .map_err(|e| HarnessError::State(format!("queued message serialize: {e}")))?;
    state_set(iii, QUEUE_SCOPE, &key, value, timeout_ms).await
}

/// The session's queued messages in arrival order (`queued_at`, then `id`).
// ponytail: state::list scans the whole scope; per-session prefix listing if
// queue volume matters.
pub async fn list_queued(
    iii: &IIIClient,
    session_id: &str,
    timeout_ms: u64,
) -> Result<Vec<QueuedMessage>, HarnessError> {
    let mut rows = list_all_queued(iii, timeout_ms).await?;
    rows.retain(|row| row.session_id == session_id);
    Ok(rows)
}

/// The queued messages of every session, in arrival order.
pub async fn list_all_queued(
    iii: &IIIClient,
    timeout_ms: u64,
) -> Result<Vec<QueuedMessage>, HarnessError> {
    let mut rows = parse_list(&state_list(iii, QUEUE_SCOPE, timeout_ms).await?);
    sort_queued(&mut rows);
    Ok(rows)
}

fn sort_queued(rows: &mut [QueuedMessage]) {
    rows.sort_by(|a, b| (a.queued_at, &a.id).cmp(&(b.queued_at, &b.id)));
}

pub async fn delete_queued(
    iii: &IIIClient,
    session_id: &str,
    id: &str,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    state_delete(iii, QUEUE_SCOPE, &queue_key(session_id, id), timeout_ms).await
}

/// Whether the row `id` of the session's queue waits there, held.
pub(crate) async fn is_queued_held(
    iii: &IIIClient,
    session_id: &str,
    id: &str,
    timeout_ms: u64,
) -> Result<bool, HarnessError> {
    let stored = state_get(iii, QUEUE_SCOPE, &queue_key(session_id, id), timeout_ms).await?;
    Ok(stored["held"] == true)
}

/// Swap a queued row for `next` (`None` takes it out) only while it is
/// still `current`: a drain delivering it and the console pulling it back
/// for an edit should not both win, so an edited message is not also sent in
/// its original form, and nothing writes back a row already delivered.
/// `false` when the row is gone or was changed since it was read.
pub async fn swap_queued(
    iii: &IIIClient,
    current: &QueuedMessage,
    next: Option<&QueuedMessage>,
    timeout_ms: u64,
) -> Result<bool, HarnessError> {
    let Some(_guard) = claim_queued(iii, current, timeout_ms).await? else {
        return Ok(false);
    };
    match next {
        Some(row) => enqueue_message(iii, row, timeout_ms).await?,
        None => delete_queued(iii, &current.session_id, &current.id, timeout_ms).await?,
    }
    Ok(true)
}

/// Serialize a drain with edits to the same row, without taking the turn
/// lock (the drain can already hold it). Keep the row in state until the
/// append succeeds. Dropping the guard on cancellation leaves it for retry.
/// Like the turn lock this coordinates only a single harness process. The
/// public queue scope has no compare-and-set across processes.
pub(crate) async fn claim_queued(
    iii: &IIIClient,
    current: &QueuedMessage,
    timeout_ms: u64,
) -> Result<Option<crate::locks::LockGuard>, HarnessError> {
    static ROWS: std::sync::LazyLock<crate::locks::SessionLocks> =
        std::sync::LazyLock::new(crate::locks::SessionLocks::new);
    let key = queue_key(&current.session_id, &current.id);
    let guard = ROWS.guard(&key).await;
    let stored = state_get(iii, QUEUE_SCOPE, &key, timeout_ms).await?;
    if stored.is_null() {
        return Ok(None);
    }
    // Compared as rows, not bytes: what is stored need not match a row read
    // and serialized again (defaults, absent fields).
    let canonical = |value: &Value| {
        serde_json::from_value::<QueuedMessage>(value.clone())
            .ok()
            .and_then(|row| serde_json::to_value(row).ok())
    };
    let wanted = serde_json::to_value(current)
        .map_err(|e| HarnessError::State(format!("queued message serialize: {e}")))?;
    if canonical(&stored) != Some(wanted) {
        return Ok(None);
    }
    Ok(Some(guard))
}

/// `row` as the queue has it now, `None` once it left.
pub(crate) async fn queued_now(
    iii: &IIIClient,
    row: &QueuedMessage,
    timeout_ms: u64,
) -> Result<Option<QueuedMessage>, HarnessError> {
    let key = queue_key(&row.session_id, &row.id);
    let stored = state_get(iii, QUEUE_SCOPE, &key, timeout_ms).await?;
    Ok(serde_json::from_value(stored).ok())
}

fn queue_key(session_id: &str, id: &str) -> String {
    format!("{session_id}:{id}")
}

pub async fn get_idem(
    iii: &IIIClient,
    key: &str,
    timeout_ms: u64,
) -> Result<Option<IdemRecord>, HarnessError> {
    let v = state_get(iii, IDEM_SCOPE, key, timeout_ms).await?;
    if v.is_null() {
        return Ok(None);
    }
    serde_json::from_value(v)
        .map(Some)
        .map_err(|e| HarnessError::State(format!("idem record parse: {e}")))
}

pub async fn put_idem(
    iii: &IIIClient,
    key: &str,
    record: &IdemRecord,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    let value = serde_json::to_value(record)
        .map_err(|e| HarnessError::State(format!("idem record serialize: {e}")))?;
    state_set(iii, IDEM_SCOPE, key, value, timeout_ms).await
}

/// Note the keys of `sends` before what holds them goes: a turn record that
/// another replaces, a queue row. The send itself does it when it returns, so
/// only one the harness died in is missing. Best effort, as there.
pub(crate) async fn note_sends(iii: &IIIClient, sends: &[IdemRecord], timeout_ms: u64) {
    for send in sends {
        let Some(key) = crate::ids::idem_key_of(&send.entry_id) else {
            continue;
        };
        if matches!(get_idem(iii, &key, timeout_ms).await, Ok(Some(_))) {
            continue;
        }
        if let Err(error) = put_idem(iii, &key, send, timeout_ms).await {
            tracing::warn!(session_id = %send.session_id, %error, "could not note a send's idempotency key");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_list_handles_array_and_object_shapes() {
        let rec = json!({
            "turn_id": "t_1", "session_id": "s_1", "status": "running",
            "step": 0, "turn_count": 0, "depth": 0,
            "options": { "model": "m", "max_turns": 16 },
            "created_at": 1, "updated_at": 1
        });
        let as_array = json!([rec]);
        assert_eq!(parse_list::<TurnRecord>(&as_array).len(), 1);
        let as_values = json!({ "values": [rec] });
        assert_eq!(parse_list::<TurnRecord>(&as_values).len(), 1);
        let as_map = json!({ "s_1": rec });
        assert_eq!(parse_list::<TurnRecord>(&as_map).len(), 1);
        assert_eq!(parse_list::<TurnRecord>(&json!(null)).len(), 0);
    }

    #[test]
    fn parse_keys_handles_array_and_object_shapes() {
        assert_eq!(parse_keys(&json!({ "keys": ["a", "b"] })), ["a", "b"]);
        assert_eq!(parse_keys(&json!(["a"])), ["a"]);
        assert!(parse_keys(&json!(null)).is_empty());
    }

    /// The live `harness_turn` scope outgrew the engine's 16 MiB frame cap as
    /// ONE `state::list` reply and wedged the state worker. `list_turns` reads
    /// the keys, then each record; a key deleted in between (null) is skipped
    /// silently and a record that no longer parses is skipped with a warning.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn list_turns_reads_each_key_never_the_whole_scope() {
        use futures_util::{SinkExt, StreamExt};
        use std::sync::{Arc, Mutex};
        use tokio_tungstenite::tungstenite::Message;

        fn turn(id: &str) -> Value {
            json!({ "turn_id": "t", "session_id": id, "status": "running", "step": 0,
                "turn_count": 0, "depth": 0, "options": { "model": "m", "max_turns": 16 },
                "created_at": 1, "updated_at": 1 })
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = calls.clone();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(msg) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                    continue;
                };
                if msg["type"] != "invokefunction" || msg["invocation_id"].is_null() {
                    continue;
                }
                let function = msg["function_id"].as_str().unwrap_or("").to_owned();
                seen.lock().unwrap().push(function.clone());
                let result = match (function.as_str(), msg["data"]["key"].as_str()) {
                    ("state::list", _) => json!([turn("s_1"), turn("s_2")]),
                    ("state::list_keys", _) => json!({ "keys": ["s_1", "s_gone", "s_bad", "s_2"] }),
                    ("state::get", Some(key @ ("s_1" | "s_2"))) => turn(key),
                    ("state::get", Some("s_bad")) => json!({ "session_id": "s_bad" }),
                    _ => Value::Null,
                };
                let reply = json!({ "type": "invocationresult", "function_id": function,
                    "invocation_id": msg["invocation_id"], "result": result });
                if socket
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        // Thread-local capture: `list_turns` is polled on this thread.
        #[derive(Clone, Default)]
        struct Logs(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Logs {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        let listed = {
            let _logs = tracing::subscriber::set_default(subscriber);
            list_turns(&iii, 2_000).await
        };
        iii.shutdown();
        server.abort();

        let ids: Vec<String> = listed
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.session_id)
            .collect();
        assert_eq!(ids, ["s_1", "s_2"]);
        // Only the unparseable record warns; the deleted key is skipped silently.
        let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        let warned: Vec<&str> = logs
            .lines()
            .filter(|l| l.contains("skipping unparseable turn record"))
            .collect();
        assert!(
            warned.len() == 1 && warned[0].contains("session_id=s_bad"),
            "{logs}"
        );
        let calls = calls.lock().unwrap();
        assert!(!calls.iter().any(|f| f == "state::list"), "{calls:?}");
        let gets = calls.iter().filter(|f| *f == "state::get").count();
        assert_eq!(gets, 4, "{calls:?}");
    }

    /// The orphan redrive reads only what changed: every key on the first
    /// pass, then keys new to the view, keys this process wrote or deleted, and
    /// keys last seen awaiting a step. A pass that fails re-marks what it
    /// drained, and a write is marked after it lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn read_changed_turns_reads_only_what_changed() {
        use futures_util::{SinkExt, StreamExt};
        use std::sync::{Arc, Mutex};
        use tokio_tungstenite::tungstenite::Message;

        // The orphan redrive's passes drain the same marks: one at a time.
        let _redrive = crate::inflight::TURN_VIEW.lock().await;
        fn turn(id: &str, status: &str) -> Value {
            json!({ "turn_id": "t", "session_id": id, "status": status, "step": 0,
                "turn_count": 0, "depth": 0, "options": { "model": "m", "max_turns": 16 },
                "created_at": 1, "updated_at": 1 })
        }
        fn record(id: &str, status: &str) -> TurnRecord {
            serde_json::from_value(turn(id, status)).unwrap()
        }
        type Store = Arc<Mutex<BTreeMap<String, Value>>>;
        let store: Store = Arc::new(Mutex::new(BTreeMap::from([
            ("rv_a".to_owned(), turn("rv_a", "completed")),
            ("rv_b".to_owned(), turn("rv_b", "failed")),
        ])));
        let calls = Arc::new(Mutex::new(Vec::<String>::new()));
        // A `state::get` of this key is never answered (the read fails).
        let hang = Arc::new(Mutex::new(None::<String>));
        // A pass starts while this key's write is in flight: the set is
        // drained before the write lands.
        let drain = Arc::new(Mutex::new(None::<String>));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (db, seen, stuck, midway) = (store.clone(), calls.clone(), hang.clone(), drain.clone());
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(msg) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                    continue;
                };
                if msg["type"] != "invokefunction" || msg["invocation_id"].is_null() {
                    continue;
                }
                let function = msg["function_id"].as_str().unwrap_or("").to_owned();
                let key = msg["data"]["key"].as_str().unwrap_or("").to_owned();
                seen.lock()
                    .unwrap()
                    .push(format!("{function} {key}").trim().to_owned());
                let result = {
                    let mut db = db.lock().unwrap();
                    match function.as_str() {
                        "state::list_keys" => json!({ "keys": db.keys().collect::<Vec<_>>() }),
                        "state::get" if stuck.lock().unwrap().as_ref() == Some(&key) => continue,
                        "state::get" => db.get(&key).cloned().unwrap_or(Value::Null),
                        "state::set" => {
                            if midway.lock().unwrap().take().is_some_and(|k| k == key) {
                                CHANGED_TURNS.lock().unwrap().clear();
                            }
                            db.insert(key, msg["data"]["value"].clone());
                            json!({})
                        }
                        "state::delete" => {
                            db.remove(&key);
                            json!({})
                        }
                        _ => Value::Null,
                    }
                };
                let reply = json!({ "type": "invocationresult", "function_id": function,
                    "invocation_id": msg["invocation_id"], "result": result });
                if socket
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        let mut view = BTreeMap::new();
        // One pass; returns the keys it read. Its first call is `list_keys`.
        async fn pass(
            iii: &IIIClient,
            view: &mut BTreeMap<String, bool>,
            calls: &Mutex<Vec<String>>,
        ) -> Vec<String> {
            calls.lock().unwrap().clear();
            read_changed_turns(iii, view, 2_000).await.unwrap();
            let calls = std::mem::take(&mut *calls.lock().unwrap());
            assert_eq!(calls[0], "state::list_keys", "{calls:?}");
            calls[1..]
                .iter()
                .map(|c| c.strip_prefix("state::get ").expect(c).to_owned())
                .collect()
        }

        // First pass after boot: every record.
        assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_a", "rv_b"]);
        // Nothing changed: keys only.
        assert!(pass(&iii, &mut view, &calls).await.is_empty());
        // This process wrote one key: exactly that key.
        put_turn(&iii, &record("rv_a", "running"), 2_000)
            .await
            .unwrap();
        assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_a"]);
        // Last seen Running: re-read every pass.
        assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_a"]);
        // A key new to the view (another process wrote it): read.
        store
            .lock()
            .unwrap()
            .insert("rv_c".into(), turn("rv_c", "completed"));
        assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_a", "rv_c"]);
        // A key gone from list_keys leaves the view.
        store.lock().unwrap().remove("rv_b");
        assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_a"]);
        assert!(!view.contains_key("rv_b"), "{view:?}");
        // A delete by this process marks the key: recreated elsewhere before
        // the pass, it is still read.
        delete_turn(&iii, "rv_c", 2_000).await.unwrap();
        store
            .lock()
            .unwrap()
            .insert("rv_c".into(), turn("rv_c", "running"));
        assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_a", "rv_c"]);
        assert_eq!(view.get("rv_c"), Some(&true));
        put_turn(&iii, &record("rv_a", "completed"), 2_000)
            .await
            .unwrap();
        put_turn(&iii, &record("rv_c", "completed"), 2_000)
            .await
            .unwrap();
        assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_a", "rv_c"]);
        assert!(pass(&iii, &mut view, &calls).await.is_empty());
        // A pass that drained the set while a write was in flight (it read the
        // old record) loses nothing: the key is marked after the write lands.
        *drain.lock().unwrap() = Some("rv_a".into());
        put_turn(&iii, &record("rv_a", "failed"), 2_000)
            .await
            .unwrap();
        assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_a"]);
        // A pass that cannot read a written key re-marks it for the next.
        put_turn(&iii, &record("rv_c", "running"), 2_000)
            .await
            .unwrap();
        *hang.lock().unwrap() = Some("rv_c".into());
        assert!(read_changed_turns(&iii, &mut view, 300).await.is_err());
        *hang.lock().unwrap() = None;
        assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_c"]);
        assert_eq!(view.get("rv_c"), Some(&true));
        // A finished turn that still promises a reseed awaits its step too:
        // re-read every pass.
        let mut promised = record("rv_c", "completed");
        promised.continues = true;
        put_turn(&iii, &promised, 2_000).await.unwrap();
        for _ in 0..2 {
            assert_eq!(pass(&iii, &mut view, &calls).await, ["rv_c"]);
            assert_eq!(view.get("rv_c"), Some(&true));
        }

        iii.shutdown();
        server.abort();
    }

    /// Only the caller-side invocation timeout retries; rejections (schema,
    /// size, permissions) must surface on the first failure.
    #[test]
    fn only_invocation_timeouts_are_retryable() {
        assert!(is_timeout(&HarnessError::State(
            "state::set harness_turn/s1: invocation timed out".into()
        )));
        assert!(!is_timeout(&HarnessError::State(
            "state::set harness_turn/s1: FORBIDDEN: nope".into()
        )));
        assert!(!is_timeout(&HarnessError::State(
            "turn record serialize: oops".into()
        )));
    }

    fn timed_out() -> HarnessError {
        HarnessError::State("state::set harness_turn/s_1: invocation timed out".into())
    }

    fn failed_turn() -> TurnRecord {
        let mut record = crate::types::turn::tests::record();
        record.status = crate::types::turn::TurnStatus::Failed;
        record.result_error = Some("provider failed".into());
        record
    }

    /// Runs [`confirm_terminal_write`] with a readback that answers `readback`,
    /// and counts how many times it was read.
    async fn confirm_with(
        record: &TurnRecord,
        written: Result<(), HarnessError>,
        readback: Result<Option<TurnRecord>, HarnessError>,
    ) -> (Result<(), HarnessError>, usize) {
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let outcome = confirm_terminal_write(record, written, || {
            reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async move { readback }
        })
        .await;
        (outcome, reads.load(std::sync::atomic::Ordering::SeqCst))
    }

    #[tokio::test]
    async fn terminal_write_lost_ack_is_reconciled_without_another_write() {
        let record = failed_turn();
        let (outcome, reads) =
            confirm_with(&record, Err(timed_out()), Ok(Some(record.clone()))).await;
        assert_eq!(outcome, Ok(()));
        assert_eq!(reads, 1, "exactly one readback");
    }

    #[tokio::test]
    async fn terminal_write_ignores_fields_the_store_never_keeps() {
        let mut record = failed_turn();
        record.recall_context = Some(json!({ "text": "what the user said" }));
        record.options.system_prompt = Some("system prompt body".into());
        record.options.skill_context = Some(crate::types::turn::SkillContext {
            filter: None,
            baseline: Some("skill index body".into()),
            baseline_ref: None,
        });
        // What the store holds after `put_turn`, read back as `get_turn_unhydrated` does.
        let mut stored = record.clone();
        dehydrate(&mut stored);
        let mut value = serde_json::to_value(&stored).unwrap();
        refs_to_stored(&mut value);
        let readback = parse_stored_turn(&mut value).unwrap().unwrap();
        assert_eq!(readback.recall_context, None);
        assert_eq!(readback.options.system_prompt, None);
        assert_ne!(
            readback, record,
            "the stored form differs from the written record"
        );

        let (outcome, reads) = confirm_with(&record, Err(timed_out()), Ok(Some(readback))).await;
        assert_eq!(outcome, Ok(()));
        assert_eq!(reads, 1);
    }

    /// What the store holds after `put_turn` writes `record`, read back as
    /// `get_turn_unhydrated` does.
    fn stored_readback(record: &TurnRecord) -> TurnRecord {
        let mut stored = record.clone();
        dehydrate(&mut stored);
        let mut value = serde_json::to_value(&stored).unwrap();
        refs_to_stored(&mut value);
        parse_stored_turn(&mut value).unwrap().unwrap()
    }

    #[tokio::test]
    async fn terminal_write_confirms_a_record_whose_result_is_null() {
        let mut record = failed_turn();
        record.result = Some(Value::Null);
        let readback = stored_readback(&record);
        assert_eq!(
            readback.result, None,
            "the store reads a null result back as absent"
        );

        let (outcome, reads) = confirm_with(&record, Err(timed_out()), Ok(Some(readback))).await;
        assert_eq!(outcome, Ok(()));
        assert_eq!(reads, 1);
    }

    #[tokio::test]
    async fn terminal_write_confirms_a_record_with_null_option_metadata() {
        let mut record = failed_turn();
        record.options.metadata = Some(Value::Null);
        let readback = stored_readback(&record);
        assert_eq!(
            readback.options.metadata, None,
            "the store reads null metadata back as absent"
        );

        let (outcome, reads) = confirm_with(&record, Err(timed_out()), Ok(Some(readback))).await;
        assert_eq!(outcome, Ok(()));
        assert_eq!(reads, 1);
    }

    #[tokio::test]
    async fn terminal_write_confirms_a_record_with_null_held_arguments() {
        let mut record = failed_turn();
        let mut call: crate::types::turn::CallCheckpoint =
            serde_json::from_value(json!({ "state": "done" })).unwrap();
        call.held_arguments = Some(Value::Null);
        record.calls.insert("call_1".into(), call);
        let readback = stored_readback(&record);
        assert_eq!(
            readback.calls["call_1"].held_arguments, None,
            "the store reads null held arguments back as absent"
        );

        let (outcome, reads) = confirm_with(&record, Err(timed_out()), Ok(Some(readback))).await;
        assert_eq!(outcome, Ok(()));
        assert_eq!(reads, 1);
    }

    /// What the store holds after `put_turn` writes `record`, carried as JSON
    /// text the way the write and its readback carry it.
    fn text_readback(record: &TurnRecord) -> TurnRecord {
        let mut stored = record.clone();
        dehydrate(&mut stored);
        let text = serde_json::to_string(&stored).unwrap();
        let mut value: Value = serde_json::from_str(&text).unwrap();
        refs_to_stored(&mut value);
        parse_stored_turn(&mut value).unwrap().unwrap()
    }

    /// A computed float whose shortest text, parsed back, is another float.
    fn drifting_float() -> f64 {
        "0.20953839999999999".parse().unwrap()
    }

    #[tokio::test]
    async fn terminal_write_confirms_a_record_with_a_computed_cost() {
        let mut record = failed_turn();
        let mut snapshot: crate::context_snapshot::ContextSnapshotV1 =
            serde_json::from_value(json!({
                "session_id": "s_1", "turn_id": "t_1", "step": 1, "model": "fake",
                "usable": 1000, "effective_max_output_tokens": 100, "total": 10, "free": 990,
                "categories": {"system_prompt": 1, "tools": 1, "overhead": 1,
                    "messages": {"user": 1, "assistant": 1, "function_result": 1, "custom": 1}},
                "compacted": false, "timestamp": 1
            }))
            .unwrap();
        snapshot.session_cost_usd = Some(drifting_float());
        record.context_snapshot = Some(snapshot);
        let readback = text_readback(&record);
        assert_ne!(
            readback.context_snapshot.as_ref().unwrap().session_cost_usd,
            Some(drifting_float()),
            "the store reads the cost back as another float"
        );

        let (outcome, reads) = confirm_with(&record, Err(timed_out()), Ok(Some(readback))).await;
        assert_eq!(outcome, Ok(()));
        assert_eq!(reads, 1);
    }

    #[tokio::test]
    async fn terminal_write_confirms_a_float_in_the_result() {
        let mut record = failed_turn();
        record.result = Some(json!({ "score": drifting_float() }));
        let readback = text_readback(&record);
        assert_ne!(
            readback.result, record.result,
            "the store reads the result's float back as another float"
        );

        let (outcome, reads) = confirm_with(&record, Err(timed_out()), Ok(Some(readback))).await;
        assert_eq!(outcome, Ok(()));
        assert_eq!(reads, 1);
    }

    #[tokio::test]
    async fn terminal_write_keeps_the_error_when_the_record_does_not_round_trip() {
        let record = failed_turn();
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let outcome = settle_terminal_write(
            &record,
            Err(timed_out()),
            || {
                reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let readback = Ok(Some(record.clone()));
                async move { readback }
            },
            // The written record's own round trip fails.
            |_| None,
        )
        .await;
        assert_eq!(outcome, Err(timed_out()));
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn terminal_write_unconfirmed_outcomes_remain_errors() {
        let record = failed_turn();
        let changed = |change: fn(&mut TurnRecord)| {
            let mut other = record.clone();
            change(&mut other);
            Some(other)
        };
        let readbacks = [
            ("no record", None),
            (
                "status",
                changed(|r| r.status = crate::types::turn::TurnStatus::Running),
            ),
            ("turn id", changed(|r| r.turn_id = "t_2".into())),
            ("turn count", changed(|r| r.turn_count += 1)),
            ("step", changed(|r| r.step += 1)),
            (
                "calls",
                changed(|r| {
                    r.calls.insert(
                        "call_1".into(),
                        serde_json::from_value(json!({ "state": "done" })).unwrap(),
                    );
                }),
            ),
            ("result_error", changed(|r| r.result_error = None)),
        ];
        for (case, readback) in readbacks {
            let (outcome, reads) = confirm_with(&record, Err(timed_out()), Ok(readback)).await;
            assert_eq!(outcome, Err(timed_out()), "{case}");
            assert_eq!(reads, 1, "{case}");
        }
    }

    #[tokio::test]
    async fn terminal_write_unavailable_readback_keeps_original_error() {
        let record = failed_turn();
        let read_error = HarnessError::State("state::get harness_turn/s_1: connection lost".into());
        let (outcome, reads) = confirm_with(&record, Err(timed_out()), Err(read_error)).await;
        assert_eq!(outcome, Err(timed_out()));
        assert_eq!(reads, 1);
    }

    #[tokio::test]
    async fn terminal_write_known_success_and_rejection_do_not_read_back() {
        let record = failed_turn();
        let (outcome, reads) = confirm_with(&record, Ok(()), Ok(Some(record.clone()))).await;
        assert_eq!(outcome, Ok(()));
        assert_eq!(reads, 0, "a success reads nothing back");

        let rejected = HarnessError::State("state::set harness_turn/s_1: FORBIDDEN: nope".into());
        let (outcome, reads) =
            confirm_with(&record, Err(rejected.clone()), Ok(Some(record.clone()))).await;
        assert_eq!(outcome, Err(rejected));
        assert_eq!(reads, 0, "a rejection reads nothing back");
    }

    #[test]
    fn queued_messages_sort_by_arrival_then_id() {
        fn row(id: &str, at: i64) -> QueuedMessage {
            QueuedMessage {
                alone: None,
                after_turn: false,
                model_follows: false,
                picks: None,
                id: id.into(),
                session_id: "s_1".into(),
                message: AgentMessage::user_text("hi"),
                entry_id: format!("e_{id}"),
                origin: None,
                sender: None,
                channel: None,
                written_at: None,
                turn_opts: None,
                voice: None,
                carry_on: false,
                carry_on_at: None,
                queued_at: at,
                hold_on_restart: false,
                held: false,
                held_for: None,
                editors: Vec::new(),
            }
        }
        let mut rows = vec![row("q_b", 2), row("q_c", 1), row("q_a", 2)];
        sort_queued(&mut rows);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["q_c", "q_a", "q_b"]);
    }
    /// A missing accessor is recoverable (claim + retry); a state worker that
    /// is down, timing out, or erroring is NOT — re-claiming cannot fix it,
    /// and retrying would double every failing call.
    #[test]
    fn only_a_missing_accessor_triggers_a_reclaim() {
        let missing = HarnessError::State(
            "harness::state::get harness_binding/b1: function_not_found: Function \
             harness::state::get not found"
                .into(),
        );
        assert!(is_unregistered_accessor(&missing));

        for fatal in [
            "harness::state::get harness_binding/b1: TIMEOUT: invocation timed out",
            "harness::state::compare-and-set harness_binding/b1: handler error: CAS_ERROR: disk full",
            "harness::state::list harness_binding: connection closed",
        ] {
            assert!(
                !is_unregistered_accessor(&HarnessError::State(fatal.into())),
                "must not re-claim on: {fatal}"
            );
        }
    }

    /// The claim names exactly the scopes the accessors are allowed to serve —
    /// the state worker hard-scopes them, so a drift here would break reads.
    #[test]
    fn the_claim_covers_every_private_scope() {
        for scope in [
            BINDING_SCOPE,
            BINDING_OWNER_SCOPE,
            IDEM_SCOPE,
            crate::ask_store::SCOPE,
            crate::autocompact::LOG_SCOPE,
            crate::functions::ext_turn::SCOPE,
            crate::todo::SCOPE,
            crate::limit_wait::SCOPE,
            crate::chat_key::SCOPE,
            crate::chat_key::FINGERPRINT_SCOPE,
            crate::limits::SCOPE,
            crate::said::SCOPE,
            crate::steered::SCOPE,
            crate::background::SCOPE,
            crate::private_form::LISTS_SCOPE,
            crate::private_form::AWAY_SCOPE,
            crate::tell::held::SCOPE,
        ] {
            assert!(
                is_binding_scope(scope),
                "{scope} must route to the accessors"
            );
            assert!(PRIVATE_SCOPES.contains(&scope), "{scope} must be claimed");
        }
        for scope in [
            crate::functions::delete_session_tree::OPERATIONS,
            crate::functions::delete_session_tree::GUARDS,
            crate::functions::delete_session_tree::DISPATCHES,
        ] {
            assert!(is_deletion_scope(scope) && is_binding_scope(scope));
        }
        // The back-off and the models index are public, like the turn's.
        assert!(!is_binding_scope(crate::autocompact::BACKOFF_SCOPE));
        assert!(!is_binding_scope(crate::autocompact::MODELS_SCOPE));
        assert!(!is_binding_scope(TURN_SCOPE));
        assert!(!is_binding_scope(QUEUE_SCOPE));
    }

    type Store = std::sync::Arc<std::sync::Mutex<BTreeMap<(String, String), Value>>>;
    type Calls = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

    /// A prompt body the fake engine refuses to store.
    const REJECTED_BODY: &str = "fake_state rejects this body";

    /// A store-backed fake engine serving `state::{get,set,delete,list_keys}`
    /// over every scope. Logs each call as `"<function> <scope>/<key>"`. A
    /// `state::set` of [`REJECTED_BODY`] fails.
    async fn fake_state() -> (IIIClient, Store, Calls, tokio::task::JoinHandle<()>) {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (store, calls) = (Store::default(), Calls::default());
        let (db, seen) = (store.clone(), calls.clone());
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(msg) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                    continue;
                };
                if msg["type"] != "invokefunction" || msg["invocation_id"].is_null() {
                    continue;
                }
                let function = msg["function_id"].as_str().unwrap_or("").to_owned();
                let scope = msg["data"]["scope"].as_str().unwrap_or("").to_owned();
                let key = msg["data"]["key"].as_str().unwrap_or("").to_owned();
                seen.lock()
                    .unwrap()
                    .push(format!("{function} {scope}/{key}"));
                let rejected =
                    function == "state::set" && msg["data"]["value"]["body"] == REJECTED_BODY;
                let result = {
                    let mut db = db.lock().unwrap();
                    let at = (scope.clone(), key);
                    match function.as_str() {
                        "state::list_keys" => json!({ "keys": db.keys()
                            .filter(|(s, _)| *s == scope).map(|(_, k)| k).collect::<Vec<_>>() }),
                        "state::get" => db.get(&at).cloned().unwrap_or(Value::Null),
                        "state::set" if rejected => Value::Null,
                        "state::set" => {
                            db.insert(at, msg["data"]["value"].clone());
                            json!({})
                        }
                        "state::delete" => {
                            db.remove(&at);
                            json!({})
                        }
                        _ => Value::Null,
                    }
                };
                let mut reply = json!({ "type": "invocationresult", "function_id": function,
                    "invocation_id": msg["invocation_id"] });
                if rejected {
                    reply["error"] = json!({ "code": "rejected", "message": "rejected" });
                } else {
                    reply["result"] = result;
                }
                if socket
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        (iii, store, calls, server)
    }

    fn prompt_record(session_id: &str, prompt: Option<&str>, baseline: Option<&str>) -> TurnRecord {
        let mut record: TurnRecord = serde_json::from_value(json!({
            "turn_id": "t", "session_id": session_id, "status": "completed", "step": 0,
            "turn_count": 0, "depth": 0, "options": { "model": "m", "max_turns": 16 },
            "created_at": 1, "updated_at": 1 }))
        .unwrap();
        record.options.system_prompt = prompt.map(str::to_owned);
        record.options.skill_context = baseline.map(|b| crate::types::turn::SkillContext {
            filter: None,
            baseline: Some(b.to_owned()),
            baseline_ref: None,
        });
        record
    }

    fn stored(store: &Store, scope: &str, key: &str) -> Value {
        let db = store.lock().unwrap();
        db.get(&(scope.to_owned(), key.to_owned()))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn body_keys(store: &Store) -> Vec<String> {
        let db = store.lock().unwrap();
        db.keys()
            .filter(|(s, _)| s == PROMPT_SCOPE)
            .map(|(_, k)| k.clone())
            .collect()
    }

    fn body_writes(calls: &Calls) -> usize {
        let prefix = format!("state::set {PROMPT_SCOPE}/");
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.starts_with(&prefix))
            .count()
    }

    // Prompt texts are unique per test: the known-body set is process-wide,
    // and each test has its own fake store.

    /// The stored record carries refs only; the bodies live once in
    /// `harness_prompt`; `get_turn` restores the text (and keeps the refs).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn put_then_get_restores_the_prompt_and_stores_only_a_ref() {
        let (iii, store, _calls, server) = fake_state().await;
        let prompt = "put_then_get frozen prompt. ".repeat(1_000);
        let index = "<available_skills>put_then_get</available_skills>";
        let record = prompt_record("pg_1", Some(&prompt), Some(index));
        put_turn(&iii, &record, 2_000).await.unwrap();

        let value = stored(&store, TURN_SCOPE, "pg_1");
        let options = &value["options"];
        assert_eq!(
            options["system_prompt"],
            json!({ "$ref": prompt_digest(&prompt) })
        );
        assert!(options.get("system_prompt_ref").is_none(), "{options}");
        assert_eq!(
            options["skill_context"]["baseline"],
            json!({ "$ref": prompt_digest(index) })
        );
        assert!(
            options["skill_context"].get("baseline_ref").is_none(),
            "{options}"
        );
        assert_eq!(body_keys(&store).len(), 2);
        let body = stored(&store, PROMPT_SCOPE, &prompt_digest(&prompt));
        assert_eq!(body["body"], prompt.as_str());
        assert!(body["created_at"].as_i64().is_some(), "{body}");

        let read = get_turn(&iii, "pg_1", 2_000).await.unwrap().unwrap();
        let mut expected = record.clone();
        expected.options.system_prompt_ref = Some(prompt_digest(&prompt));
        expected
            .options
            .skill_context
            .as_mut()
            .unwrap()
            .baseline_ref = Some(prompt_digest(index));
        assert_eq!(read, expected);
        iii.shutdown();
        server.abort();
    }

    /// Two sessions on one prompt share one body. A process writes a body once
    /// (it remembers what it stored); concurrent first writes set the same key.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn same_prompt_two_sessions_one_body() {
        let (iii, store, calls, server) = fake_state().await;
        let prompt = "same_prompt_two_sessions shared prompt";
        put_turn(&iii, &prompt_record("sp_1", Some(prompt), None), 2_000)
            .await
            .unwrap();
        put_turn(&iii, &prompt_record("sp_2", Some(prompt), None), 2_000)
            .await
            .unwrap();
        assert_eq!(body_keys(&store), [prompt_digest(prompt)]);
        assert_eq!(body_writes(&calls), 1);
        // Known for longer than the TTL: written again (the collector may
        // have deleted it since).
        *KNOWN_BODIES
            .lock()
            .unwrap()
            .get_mut(&prompt_digest(prompt))
            .unwrap() -= KNOWN_BODY_TTL_MS;
        put_turn(&iii, &prompt_record("sp_2", Some(prompt), None), 2_000)
            .await
            .unwrap();
        assert_eq!(body_writes(&calls), 2);

        let racing = "same_prompt_two_sessions racing prompt";
        let (a, b) = (
            prompt_record("sp_3", Some(racing), None),
            prompt_record("sp_4", Some(racing), None),
        );
        let (ra, rb) = tokio::join!(put_turn(&iii, &a, 2_000), put_turn(&iii, &b, 2_000));
        ra.unwrap();
        rb.unwrap();
        assert_eq!(body_keys(&store).len(), 2);
        for sid in ["sp_1", "sp_2", "sp_3", "sp_4"] {
            let read = get_turn(&iii, sid, 2_000).await.unwrap().unwrap();
            let want = if sid < "sp_3" { prompt } else { racing };
            assert_eq!(read.options.system_prompt.as_deref(), Some(want), "{sid}");
        }
        iii.shutdown();
        server.abort();
    }

    /// Records written before refs existed (inline text, no ref) read as
    /// before, without touching `harness_prompt`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn inline_record_still_reads() {
        let (iii, store, calls, server) = fake_state().await;
        let record = prompt_record("ir_1", Some("inline_record prompt"), Some("inline index"));
        store.lock().unwrap().insert(
            (TURN_SCOPE.into(), "ir_1".into()),
            serde_json::to_value(&record).unwrap(),
        );
        let read = get_turn(&iii, "ir_1", 2_000).await.unwrap().unwrap();
        assert_eq!(read, record);
        assert_eq!(
            *calls.lock().unwrap(),
            [format!("state::get {TURN_SCOPE}/ir_1")]
        );
        iii.shutdown();
        server.abort();
    }

    /// A listed record is dehydrated (refs, no text). Re-putting it keeps the
    /// refs and writes no body; `get_turn` still restores the text.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dehydrated_record_reput_keeps_ref() {
        let (iii, store, calls, server) = fake_state().await;
        let (prompt, index) = ("dehydrated_reput prompt", "dehydrated_reput index");
        put_turn(
            &iii,
            &prompt_record("dr_1", Some(prompt), Some(index)),
            2_000,
        )
        .await
        .unwrap();
        let listed = list_turns(&iii, 2_000).await.unwrap().records.remove(0);
        assert_eq!(listed.options.system_prompt, None);
        assert_eq!(
            listed.options.system_prompt_ref,
            Some(prompt_digest(prompt))
        );
        let context = listed.options.skill_context.clone().unwrap();
        assert_eq!(context.baseline, None);
        assert_eq!(context.baseline_ref, Some(prompt_digest(index)));

        let writes = body_writes(&calls);
        put_turn(&iii, &listed, 2_000).await.unwrap();
        assert_eq!(
            body_writes(&calls),
            writes,
            "a dehydrated re-put writes no body"
        );
        let value = stored(&store, TURN_SCOPE, "dr_1");
        assert_eq!(
            value["options"]["system_prompt"]["$ref"],
            prompt_digest(prompt)
        );
        assert_eq!(
            value["options"]["skill_context"]["baseline"]["$ref"],
            prompt_digest(index)
        );
        let read = get_turn(&iii, "dr_1", 2_000).await.unwrap().unwrap();
        assert_eq!(read.options.system_prompt.as_deref(), Some(prompt));
        assert_eq!(
            read.options.skill_context.unwrap().baseline.as_deref(),
            Some(index)
        );
        iii.shutdown();
        server.abort();
    }

    /// A ref whose body is gone is a hard error, never an empty prompt (which
    /// would re-resolve the prompt and change the session). The record holds
    /// the ref as its own field, as the first build with refs stored it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn missing_body_is_an_error() {
        let (iii, store, _calls, server) = fake_state().await;
        let mut record = prompt_record("mb_1", None, None);
        record.options.system_prompt_ref = Some("sha256:missing_body_is_an_error".into());
        store.lock().unwrap().insert(
            (TURN_SCOPE.into(), "mb_1".into()),
            serde_json::to_value(&record).unwrap(),
        );
        let error = get_turn(&iii, "mb_1", 2_000).await.unwrap_err();
        assert!(is_lost_prompt_body(&error), "{error}");
        let error = error.to_string();
        assert!(
            error.contains("missing prompt body sha256:missing_body_is_an_error for mb_1"),
            "{error}"
        );
        iii.shutdown();
        server.abort();
    }

    /// A body that does not hash to its key is refused, and not cached: the
    /// next read still sees the stored value, so restoring it recovers.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_body_that_does_not_match_its_digest_is_refused() {
        let (iii, store, _calls, server) = fake_state().await;
        let prompt = "the real prompt for a_body_that_does_not_match_its_digest";
        let digest = prompt_digest(prompt);
        let mut record = prompt_record("bd_1", None, None);
        record.options.system_prompt_ref = Some(digest.clone());
        store.lock().unwrap().insert(
            (TURN_SCOPE.into(), "bd_1".into()),
            serde_json::to_value(&record).unwrap(),
        );
        store.lock().unwrap().insert(
            (PROMPT_SCOPE.into(), digest.clone()),
            json!({ "body": "a tampered prompt", "created_at": 1 }),
        );
        let error = get_turn(&iii, "bd_1", 2_000).await.unwrap_err();
        assert!(is_lost_prompt_body(&error), "{error}");
        assert!(
            error.to_string().contains("does not match its digest"),
            "{error}"
        );
        store.lock().unwrap().insert(
            (PROMPT_SCOPE.into(), digest.clone()),
            json!({ "body": prompt, "created_at": 1 }),
        );
        let read = get_turn(&iii, "bd_1", 2_000).await.unwrap().unwrap();
        assert_eq!(read.options.system_prompt.as_deref(), Some(prompt));
        iii.shutdown();
        server.abort();
    }

    /// A harness from before refs parses `system_prompt` and `baseline` as
    /// optional strings and ignores unknown fields. A stored ref must fail
    /// that parse: read as "no prompt", the session would run without its
    /// prompt, and that harness's next write would drop the ref for good.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pre_ref_harness_cannot_read_a_ref_as_no_prompt() {
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct PreRefOptions {
            system_prompt: Option<String>,
            skill_context: Option<PreRefContext>,
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct PreRefContext {
            baseline: Option<String>,
        }

        let (iii, store, _calls, server) = fake_state().await;
        let (prompt, index) = ("pre_ref prompt", "pre_ref index");
        put_turn(&iii, &prompt_record("pr_1", Some(prompt), None), 2_000)
            .await
            .unwrap();
        put_turn(&iii, &prompt_record("pr_2", None, Some(index)), 2_000)
            .await
            .unwrap();
        for sid in ["pr_1", "pr_2"] {
            let options = stored(&store, TURN_SCOPE, sid)["options"].clone();
            assert!(
                serde_json::from_value::<PreRefOptions>(options.clone()).is_err(),
                "{options}"
            );
        }
        let first = get_turn(&iii, "pr_1", 2_000).await.unwrap().unwrap();
        assert_eq!(first.options.system_prompt.as_deref(), Some(prompt));
        let second = get_turn(&iii, "pr_2", 2_000).await.unwrap().unwrap();
        let context = second.options.skill_context.unwrap();
        assert_eq!(context.baseline.as_deref(), Some(index));
        iii.shutdown();
        server.abort();
    }

    /// The store can lose a body this process wrote (a reset, or a crash
    /// between its scope files). The process trusts its own write for minutes
    /// only: the next write after that stores the body again, which mends the
    /// records already referencing it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lost_body_is_stored_again_minutes_later() {
        let (iii, store, _calls, server) = fake_state().await;
        let prompt = "lost_body prompt";
        let digest = prompt_digest(prompt);
        put_turn(&iii, &prompt_record("lb_1", Some(prompt), None), 2_000)
            .await
            .unwrap();
        store
            .lock()
            .unwrap()
            .remove(&(PROMPT_SCOPE.to_owned(), digest.clone()));
        *KNOWN_BODIES.lock().unwrap().get_mut(&digest).unwrap() -= 10 * 60 * 1000;
        put_turn(&iii, &prompt_record("lb_2", Some(prompt), None), 2_000)
            .await
            .unwrap();
        assert_eq!(body_keys(&store), [digest]);
        let read = get_turn(&iii, "lb_1", 2_000).await.unwrap().unwrap();
        assert_eq!(read.options.system_prompt.as_deref(), Some(prompt));
        iii.shutdown();
        server.abort();
    }

    /// The store can lose a body this process wrote minutes ago, while the
    /// process still trusts that write and skips writing the body again. The
    /// records written before and since reference it: this process still
    /// reads them back (a turn's next step, a side chat opened on it).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_body_the_store_lost_still_reads_back_in_the_process_that_wrote_it() {
        let (iii, store, calls, server) = fake_state().await;
        let prompt = "store_lost_body prompt";
        let digest = prompt_digest(prompt);
        put_turn(&iii, &prompt_record("sl_1", Some(prompt), None), 2_000)
            .await
            .unwrap();
        store
            .lock()
            .unwrap()
            .remove(&(PROMPT_SCOPE.to_owned(), digest.clone()));
        put_turn(&iii, &prompt_record("sl_2", Some(prompt), None), 2_000)
            .await
            .unwrap();
        assert_eq!(body_writes(&calls), 1, "not written again within minutes");
        assert!(body_keys(&store).is_empty());
        for sid in ["sl_1", "sl_2"] {
            let read = get_turn(&iii, sid, 2_000).await.unwrap().unwrap();
            assert_eq!(read.options.system_prompt.as_deref(), Some(prompt), "{sid}");
        }
        iii.shutdown();
        server.abort();
    }

    /// A stored ref always points at a stored body: the bodies are written
    /// before the record, and a failed body write leaves the record as it was.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bodies_are_written_before_the_record_or_not_at_all() {
        let (iii, store, calls, server) = fake_state().await;
        let (prompt, index) = ("body_order prompt", "body_order index");
        put_turn(
            &iii,
            &prompt_record("bo_1", Some(prompt), Some(index)),
            2_000,
        )
        .await
        .unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            [
                format!("state::set {PROMPT_SCOPE}/{}", prompt_digest(prompt)),
                format!("state::set {PROMPT_SCOPE}/{}", prompt_digest(index)),
                format!("state::set {TURN_SCOPE}/bo_1"),
            ]
        );

        let before = stored(&store, TURN_SCOPE, "bo_1");
        let error = put_turn(
            &iii,
            &prompt_record("bo_1", Some(REJECTED_BODY), None),
            2_000,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("rejected"), "{error}");
        assert_eq!(
            calls.lock().unwrap().last(),
            Some(&format!(
                "state::set {PROMPT_SCOPE}/{}",
                prompt_digest(REJECTED_BODY)
            ))
        );
        assert_eq!(stored(&store, TURN_SCOPE, "bo_1"), before);
        iii.shutdown();
        server.abort();
    }

    /// The collector reads a body, then deletes it. A write of that body in
    /// between would go with the delete, leaving the record that the write
    /// was for pointing at nothing: body writes wait the collector out.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_body_write_waits_out_the_collector() {
        let (iii, store, _calls, server) = fake_state().await;
        let prompt = "collector_wait prompt";
        let collector = PROMPT_WRITES.lock().await;
        let record = prompt_record("cw_1", Some(prompt), None);
        let put = put_turn(&iii, &record, 2_000);
        tokio::pin!(put);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(200), &mut put)
                .await
                .is_err(),
            "the body write must wait for the collector"
        );
        assert!(body_keys(&store).is_empty());
        drop(collector);
        put.await.unwrap();
        assert_eq!(body_keys(&store), [prompt_digest(prompt)]);
        iii.shutdown();
        server.abort();
    }

    /// The other side: a body write in progress holds the collector off both
    /// its read of the body and its delete, so the write cannot land between
    /// the two and go with the delete.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_collector_waits_out_a_body_write() {
        let (iii, store, calls, server) = fake_state().await;
        let digest = "sha256:collector_waits";
        store.lock().unwrap().insert(
            (PROMPT_SCOPE.into(), digest.into()),
            json!({ "body": "old", "created_at": 1 }),
        );
        let (referenced, cutoff) = (BTreeSet::new(), 2);
        let writer = PROMPT_WRITES.lock().await;
        let collect = collect_prompt_bodies(&iii, &referenced, cutoff, 2_000);
        tokio::pin!(collect);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(200), &mut collect)
                .await
                .is_err(),
            "the collector must wait for the body write"
        );
        assert_eq!(
            *calls.lock().unwrap(),
            [format!("state::list_keys {PROMPT_SCOPE}/")]
        );
        drop(writer);
        assert_eq!(collect.await.unwrap(), 1);
        assert!(body_keys(&store).is_empty());
        iii.shutdown();
        server.abort();
    }
}
