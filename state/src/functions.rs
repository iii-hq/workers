//! The `state::*` service functions, SDK-registered. The ids, inputs, outputs
//! and descriptions of the six the builtin had are byte-parity with its
//! `#[function]` macros (state.rs:569-761). Error codes become message
//! prefixes (SDK handlers carry a message, not a coded body) — documented in
//! the README parity table.

use std::cmp::Ordering;
use std::sync::Arc;

use iii_helpers::stream::{StreamSetResult, StreamUpdateResult};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::RwLock;

use iii_sdk::fx::{Commutative, Delete, Fx, Idempotent, Read, Write};

use crate::adapters::{CompareAndSetOutcome, StateAdapter, Updated};
use crate::config::StateConfig;
use crate::decide::kept::Done;
use crate::decide::names::{Counted, Most, Order, Private, Stack, Than};
use crate::decide::{
    self, Asks, Changes, Edited, Event, Kind, Put, Refused, Removes, Swap, Swapped,
};
use crate::entries;
use crate::fx::Entry;
use crate::on_changed::{ChangeEmitter, emit_lazy};
use crate::structs::{
    StateDeleteInput, StateEntriesInput, StateEventData, StateEventType, StateGetGroupInput,
    StateGetInput, StateListGroupsInput, StateListGroupsResult, StateListKeysResult, StateScope,
    StateScopeOption, StateScopeOptionsResult, StateScopesInput, StateScopesResult, StateSetInput,
    StateUpdateInput, StateValue, StateWatchersInput, StateWriter,
};
use crate::update_ops::Ops;
use crate::watchers;

pub type ConfigCell = Arc<RwLock<Arc<StateConfig>>>;

/// Control-plane state is not agent state. A worker CLAIMS its private
/// namespace at runtime (`state::claim-namespace`): the claim reserves its
/// scopes — public `state::*` calls must never read, mutate, list, or emit
/// them as `state::on-changed` events — and registers internal accessors under the
/// claimant's own function-id prefix (`<prefix>::state::{get, list,
/// compare-and-set}`).
///
/// This worker knows nothing about WHO claims, and needs no configuration:
/// a claim is authorized by the engine-stamped caller worker id (see
/// `caller_worker_id`; the engine OVERWRITES it on every dispatch, so it
/// cannot be forged), and a worker may only claim the namespace matching its
/// own worker NAME. That is exactly the function-id namespace it already
/// owns — only the worker named `harness` can own `harness::state::*`.
///
/// Claims persist in [`CLAIMS_SCOPE`] and are re-registered at boot, so a
/// state restart restores the accessors without the tenant lifting a finger.
/// Scopes are first-claimant-wins; re-claiming your own namespace is a no-op.
pub const CLAIMS_SCOPE: &str = "__state_private_namespaces";
pub const CLAIM_NAMESPACE_ID: &str = "state::claim-namespace";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PrivateNamespace {
    /// Function-id prefix for the accessors, e.g. `harness` →
    /// `harness::state::get`. Must equal the claimant's worker name.
    pub functions_prefix: String,
    /// The reserved storage scopes this namespace owns.
    pub scopes: Vec<String>,
}

/// The live claim registry: read on every public `state::*` call (guards) and
/// written by `state::claim-namespace`.
#[derive(Debug, Default)]
pub struct PrivateNamespaces {
    inner: std::sync::RwLock<Claims>,
}

#[derive(Debug, Default)]
struct Claims {
    namespaces: Vec<PrivateNamespace>,
    reserved: std::collections::HashSet<String>,
}

/// What a claim attempt did.
pub enum ClaimOutcome {
    /// Newly reserved these scopes. `namespace_is_new` distinguishes the
    /// FIRST claim for a prefix (register its accessors) from growing an
    /// existing one (accessors read their scopes live, so re-registering
    /// would fail with "function id already registered").
    Claimed {
        fresh: Vec<String>,
        namespace_is_new: bool,
    },
    /// Everything asked for is already owned by this prefix — no-op.
    AlreadyOwned,
    /// A scope belongs to a different namespace; nothing was changed.
    Conflict(String),
}

impl PrivateNamespaces {
    pub fn is_reserved(&self, scope: &str) -> bool {
        is_builtin_reserved_scope(scope) || self.read().reserved.contains(scope)
    }

    /// The scopes a namespace owns — the hard bound on its own accessors.
    pub fn owned_scopes(&self, functions_prefix: &str) -> std::collections::HashSet<String> {
        self.read()
            .namespaces
            .iter()
            .filter(|n| n.functions_prefix == functions_prefix)
            .flat_map(|n| n.scopes.iter().cloned())
            .collect()
    }

    pub fn snapshot(&self) -> Vec<PrivateNamespace> {
        self.read().namespaces.clone()
    }

    /// Reserve `scopes` for `functions_prefix`. First-claimant-wins: a scope
    /// held by another namespace fails the whole claim, so a partial state is
    /// never observable.
    pub fn claim(&self, functions_prefix: &str, scopes: &[String]) -> ClaimOutcome {
        if let Some(scope) = scopes.iter().find(|scope| is_builtin_reserved_scope(scope)) {
            return ClaimOutcome::Conflict(format!(
                "scope `{scope}` is reserved by the state worker"
            ));
        }
        let mut claims = self.write();
        let mut fresh = Vec::new();
        for scope in scopes {
            if claims.reserved.contains(scope) {
                let owner = claims
                    .namespaces
                    .iter()
                    .find(|n| n.scopes.iter().any(|s| s == scope))
                    .map(|n| n.functions_prefix.as_str())
                    .unwrap_or_default();
                if owner != functions_prefix {
                    return ClaimOutcome::Conflict(format!(
                        "scope `{scope}` is already claimed by namespace `{owner}`"
                    ));
                }
                continue; // already ours
            }
            fresh.push(scope.clone());
        }
        if fresh.is_empty() {
            return ClaimOutcome::AlreadyOwned;
        }
        for scope in &fresh {
            claims.reserved.insert(scope.clone());
        }
        let namespace_is_new = match claims
            .namespaces
            .iter_mut()
            .find(|n| n.functions_prefix == functions_prefix)
        {
            Some(existing) => {
                existing.scopes.extend(fresh.iter().cloned());
                false
            }
            None => {
                claims.namespaces.push(PrivateNamespace {
                    functions_prefix: functions_prefix.to_string(),
                    scopes: fresh.clone(),
                });
                true
            }
        };
        ClaimOutcome::Claimed {
            fresh,
            namespace_is_new,
        }
    }

    /// Exact inverse of one `claim`'s fresh reservations. Used when the claim
    /// could not be persisted: rolled back, the retry re-enters `claim` and
    /// persists again — left in place, the retry would see `AlreadyOwned` and
    /// skip both persistence and accessor registration forever.
    fn release(&self, functions_prefix: &str, scopes: &[String]) {
        let mut claims = self.write();
        for scope in scopes {
            claims.reserved.remove(scope);
        }
        if let Some(namespace) = claims
            .namespaces
            .iter_mut()
            .find(|n| n.functions_prefix == functions_prefix)
        {
            namespace.scopes.retain(|s| !scopes.contains(s));
        }
        claims
            .namespaces
            .retain(|n| n.functions_prefix != functions_prefix || !n.scopes.is_empty());
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Claims> {
        self.inner.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Claims> {
        self.inner.write().unwrap_or_else(|p| p.into_inner())
    }
}

fn is_builtin_reserved_scope(scope: &str) -> bool {
    matches!(scope, CLAIMS_SCOPE | crate::barrier::BARRIER_SCOPE)
}

/// A namespace prefix must be a usable function-id segment.
pub fn valid_prefix(functions_prefix: &str) -> bool {
    !functions_prefix.is_empty()
        && functions_prefix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The internal accessor ids a namespace claim registers.
pub fn internal_ids(functions_prefix: &str) -> (String, String, String) {
    (
        format!("{functions_prefix}::state::get"),
        format!("{functions_prefix}::state::list"),
        format!("{functions_prefix}::state::compare-and-set"),
    )
}

fn reject_reserved_scope(private: &PrivateNamespaces, scope: &str) -> Result<(), Error> {
    if private.is_reserved(scope) {
        return Err(reserved_scope(scope));
    }
    Ok(())
}

fn reserved_scope(scope: &str) -> Error {
    Error::Handler(format!(
        "RESERVED_SCOPE: `{scope}` is private worker bookkeeping"
    ))
}

fn require_owned_scope(
    owned: &std::collections::HashSet<String>,
    prefix: &str,
    scope: &str,
) -> Result<(), Error> {
    if !owned.contains(scope) {
        return Err(Error::Handler(format!(
            "INVALID_SCOPE: `{scope}` is not private state of namespace `{prefix}`"
        )));
    }
    Ok(())
}

/// Everything a function handler needs; one Arc cloned per registration.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CompareAndSetInput {
    pub scope: String,
    pub key: String,
    /// The value the caller believes is there. Omit to mean "expect absent" —
    /// the set-if-absent form.
    /// A stored `null` counts as absent.
    #[serde(default)]
    pub expected: Option<Value>,
    pub value: Value,
    /// Write only when the scope has no such key. Unlike without `expected`,
    /// one that holds `null` is there and stays. Not with `expected`.
    #[serde(default)]
    pub create: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CompareAndSetResult {
    pub swapped: bool,
    /// What is actually stored, when the swap did not happen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<Arc<Value>>,
}

/// The entry that a function changes. What it does here is all that the proofs do not see of it:
/// which method of the store each need is.
struct Place<'a> {
    ctx: &'a StateCtx,
    scope: &'a str,
    key: &'a str,
}

impl Place<'_> {
    async fn announce(&self, event: Event<'_, Arc<Value>>) {
        let kind = match event.kind {
            Kind::Created => StateEventType::Created,
            Kind::Updated => StateEventType::Updated,
            Kind::Deleted => StateEventType::Deleted,
        };
        let old = event.old.map(Arc::as_ref);
        let new = event.new.map_or(&Value::Null, Arc::as_ref);
        self.ctx
            .emit_change(kind, self.scope, self.key, old, new, event.order)
            .await;
    }
}

impl Changes<Arc<Value>, (), Put<Arc<Value>>> for Place<'_> {
    type Failed = anyhow::Error;

    async fn change(&mut self, put: Put<Arc<Value>>) -> anyhow::Result<Done<Arc<Value>, ()>> {
        self.ctx
            .adapter
            .set(self.scope, self.key, put.value)
            .await
            .fx::<Read<Entry>>() // the old value
            .fx::<Write<Entry>>()
    }
    async fn tell(&mut self, event: Event<'_, Arc<Value>>) {
        self.announce(event).await;
    }
}

impl Changes<Arc<Value>, Updated, Edited<Ops>> for Place<'_> {
    type Failed = anyhow::Error;

    async fn change(&mut self, ops: Edited<Ops>) -> anyhow::Result<Done<Arc<Value>, Updated>> {
        self.ctx
            .adapter
            .update(self.scope, self.key, ops.edit)
            .await
            .fx::<Read<Entry>>() // the old and the new value
            .fx::<Write<Entry>>()
    }
    async fn tell(&mut self, event: Event<'_, Arc<Value>>) {
        self.announce(event).await;
    }
}

impl Changes<Arc<Value>, Option<Arc<Value>>, &Swap<Arc<Value>>> for Place<'_> {
    type Failed = anyhow::Error;

    async fn change(
        &mut self,
        swap: &Swap<Arc<Value>>,
    ) -> anyhow::Result<Done<Arc<Value>, Option<Arc<Value>>>> {
        self.ctx
            .adapter
            .swap(self.scope, self.key, swap)
            .await
            .fx::<Read<Entry>>()
            .fx::<Write<Entry>>()
    }
    async fn tell(&mut self, event: Event<'_, Arc<Value>>) {
        self.announce(event).await;
    }
}

impl Removes<Arc<Value>> for Place<'_> {
    type Failed = anyhow::Error;

    async fn look(&mut self) -> anyhow::Result<Option<Arc<Value>>> {
        self.ctx
            .adapter
            .get(self.scope, self.key)
            .await
            .fx::<Read<Entry>>()
    }
    async fn remove_entry(&mut self) -> anyhow::Result<Done<Arc<Value>, ()>> {
        self.ctx
            .adapter
            .delete(self.scope, self.key)
            .await
            .fx::<Delete<Entry>>()
            .fx::<Write<Entry>>() // `kv` writes the scope again, without the entry
    }
    async fn tell(&mut self, event: Event<'_, Arc<Value>>) {
        self.announce(event).await;
    }
}

/// One question to the store. It is asked when the function needs the answer, and at most once.
struct Once<F>(Option<F>);

impl<F> Once<F> {
    fn new(question: F) -> Self {
        Self(Some(question))
    }
}

impl<A, F: Future<Output = anyhow::Result<A>>> Asks<A> for Once<F> {
    type Failed = anyhow::Error;

    async fn ask(&mut self) -> anyhow::Result<A> {
        match self.0.take() {
            Some(question) => question.await,
            None => anyhow::bail!("the store was asked twice"),
        }
    }
}

impl<T> Stack<T> for Vec<T> {
    fn none(like: &Self) -> Self {
        Vec::with_capacity(like.len())
    }
    fn last(&mut self) -> Option<T> {
        self.pop()
    }
    fn add(&mut self, one: T) {
        self.push(one);
    }
    fn keep(&mut self, most: usize) {
        self.truncate(most);
    }
}

/// The other way round, which is what the decision has the least work with. It looks at the order
/// itself, so a mistake here costs time and nothing else.
fn last_first<T>(mut all: Vec<T>, order: impl Fn(&T, &T) -> Ordering) -> Vec<T> {
    all.sort_unstable_by(|a, b| order(b, a));
    all
}

fn by_name(a: &StateScope, b: &StateScope) -> Ordering {
    a.name.cmp(&b.name)
}

fn by_most(a: &StateScope, b: &StateScope) -> Ordering {
    b.keys.cmp(&a.keys).then_with(|| by_name(a, b))
}

/// In byte order of the names.
struct ByName;

impl Order<String> for ByName {
    fn before(&self, a: &String, b: &String) -> bool {
        a < b
    }
}

impl Order<StateScope> for ByName {
    fn before(&self, a: &StateScope, b: &StateScope) -> bool {
        a.name < b.name
    }
}

impl Counted for StateScope {
    fn than(&self, other: &Self) -> Than {
        match self.keys.cmp(&other.keys) {
            Ordering::Less => Than::Fewer,
            Ordering::Equal => Than::Same,
            Ordering::Greater => Than::More,
        }
    }
}

impl Private<String> for PrivateNamespaces {
    fn is_reserved(&self, scope: &String) -> bool {
        PrivateNamespaces::is_reserved(self, scope)
    }
}

impl Private<StateScope> for PrivateNamespaces {
    fn is_reserved(&self, scope: &StateScope) -> bool {
        PrivateNamespaces::is_reserved(self, &scope.name)
    }
}

/// The error of a call that was refused. `failed`: what it says when the store did.
fn refusal(refused: Refused<anyhow::Error>, scope: &str, failed: &str) -> Error {
    match refused {
        Refused::Reserved => reserved_scope(scope),
        Refused::Store(error) => Error::Handler(format!("{failed}: {error}")),
        Refused::Unread(error) => Error::Handler(format!(
            "GET_ERROR: Failed to get value before delete: {error}"
        )),
        Refused::CreateWithExpected => Error::Handler(
            "INVALID_INPUT: `create` writes a key that is not there, so it takes no `expected`"
                .into(),
        ),
        Refused::TooLarge => Error::Handler(
            "VALUE_TOO_LARGE: value exceeds the configured max_value_bytes limit".into(),
        ),
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PrivateCompareAndSetInput {
    #[serde(flatten)]
    pub update: CompareAndSetInput,
    /// Persist the scope before acknowledging, including an unmatched retry.
    #[serde(default)]
    pub durable: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PrivateCompareAndSetResult {
    pub swapped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<Value>,
    /// Explicitly acknowledge the requested flush; older workers omit this field.
    /// It says the flush succeeded, not that the adapter keeps anything:
    /// callers refuse a write without it, in memory too. See `volatile`.
    pub durable: bool,
    /// `true` when the adapter keeps nothing past the worker's process (`kv`
    /// with `store_method: in_memory`), so this write dies with it whatever
    /// `durable` says. Absent otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub volatile: bool,
}

async fn private_compare_and_set(
    ctx: &StateCtx,
    prefix: &str,
    input: PrivateCompareAndSetInput,
) -> Result<PrivateCompareAndSetResult, Error> {
    let update = input.update;
    require_owned_scope(&ctx.private.owned_scopes(prefix), prefix, &update.scope)?;
    if update.create {
        return Err(Error::Handler(
            "INVALID_INPUT: private state holds no `null`: leave `expected` out in place of `create`"
                .into(),
        ));
    }
    // A namespace has no delete accessor: a swap to `null` is how its worker
    // deletes. It reads a key with no value and one that is not there alike.
    let value = Some(update.value).filter(|value| !value.is_null());
    let outcome = ctx
        .adapter
        .compare_and_set(&update.scope, &update.key, update.expected.as_ref(), value)
        .await
        .fx::<Read<Entry>>()
        .fx::<Write<Entry>>()
        .fx::<Delete<Entry>>() // a swap to `null` removes the key
        .map_err(|_| Error::Handler("CAS_ERROR: private state update failed".into()))?;
    if input.durable {
        // A previous attempt may have cleared memory but failed to persist it.
        // Flush even when this retry's expected value no longer matches.
        ctx.adapter
            .flush_durable(&update.scope)
            .await
            .fx::<Write<Entry>>()
            .map_err(|_| {
                Error::Handler("FLUSH_ERROR: private state could not be persisted".into())
            })?;
    }
    let (swapped, current) = match outcome {
        CompareAndSetOutcome::Swapped { .. } => (true, None),
        CompareAndSetOutcome::NotSwapped { current } => (false, Some(current)),
    };
    Ok(PrivateCompareAndSetResult {
        swapped,
        current,
        durable: input.durable,
        volatile: ctx.adapter.is_volatile(),
    })
}

/// The condition-contract envelope. `event` is the fired event; the rest of
/// the envelope (binding, context) is accepted and ignored so the same
/// function works as a condition and as a direct call.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct BarrierInput {
    #[serde(default)]
    pub event: Value,
    #[serde(default)]
    pub condition_config: Option<crate::barrier::BarrierConfig>,
}

pub struct StateCtx {
    pub adapter: Arc<dyn StateAdapter>,
    pub config: ConfigCell,
    /// `state::on-changed`, called after every committed change.
    pub on_changed: Arc<dyn ChangeEmitter>,
    /// Boot-time private-namespace snapshot (see [`PrivateNamespaces`]).
    pub private: Arc<PrivateNamespaces>,
}

impl StateCtx {
    async fn snapshot(&self) -> Arc<StateConfig> {
        self.config.read().await.clone()
    }

    async fn emit_change(
        &self,
        kind: StateEventType,
        scope: &str,
        key: &str,
        old_value: Option<&Value>,
        new_value: &Value,
        order: Option<u64>,
    ) {
        if self.private.is_reserved(scope) {
            return;
        }
        let enabled = self.snapshot().await.events_enabled.unwrap_or(true);
        let build = || {
            event(
                kind.clone(),
                scope.to_owned(),
                key.to_owned(),
                old_value.cloned(),
                new_value.clone(),
                writer(),
                order,
            )
        };
        // A fire-and-forget local call, and a no-op unless someone observes
        // it.
        emit_lazy(self.on_changed.as_ref(), enabled, build).await;
    }
}

/// Typed "JSON value or null" response schema override.
///
/// `state::get`, `state::delete`, and `state::list` all return
/// `Option<serde_json::Value>` on the wire (the raw stored value/group, or
/// `null`) — that shape is intentionally polymorphic, so it can't be a
/// concrete `#[derive(JsonSchema)]` struct. Left to `schemars`, `Option<Value>`
/// auto-extracts to the permissive `{"title": "Nullable_AnyValue"}` schema
/// (no `type`/`properties`/... keyword), which the registry publish gate
/// (`collect_worker_interface.py --assert-typed-schemas`) rejects as
/// "unknown". This override documents the exact same permissive shape with an
/// explicit `type` keyword instead — it only annotates the registered schema
/// and never changes what the handler returns.
fn json_value_or_null_schema(title: &str, description: &str) -> Value {
    serde_json::json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": title,
        "description": description,
        "type": ["string", "number", "boolean", "object", "array", "null"],
    })
}

pub(crate) fn event(
    event_type: StateEventType,
    scope: String,
    key: String,
    old_value: Option<Value>,
    new_value: Value,
    writer: Option<StateWriter>,
    order: Option<u64>,
) -> StateEventData {
    StateEventData {
        message_type: "state".to_string(),
        event_type,
        scope,
        key,
        old_value,
        new_value,
        writer,
        order,
    }
}

/// Who called the state function running now. An observer can capture the same
/// from the envelope's `caller.parent`, but the iii app's native UI receives a
/// function's output alone, so the event carries it. Reads the task-local
/// invocation: call it from the writing handler's own future.
fn writer() -> Option<StateWriter> {
    let caller = iii_sdk::current_invocation()?.caller?;
    let writer = StateWriter {
        function_id: caller.function_id,
        worker_name: caller.worker_name,
    };
    (writer.function_id.is_some() || writer.worker_name.is_some()).then_some(writer)
}

/// The metadata of a public function: its title, which the iii app and the
/// registry show a person. The description is for agents.
pub(crate) fn titled(title: &str) -> Value {
    serde_json::json!({ "title": title })
}

pub fn register_functions(iii: &Arc<IIIClient>, ctx: Arc<StateCtx>) {
    register_claim_namespace(iii, &ctx);

    // state::set — max_value_bytes LIVE guard before the adapter write.
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::set",
            RegisterFunction::new_async(move |input: StateSetInput| {
                let ctx = ctx.clone();
                async move {
                    let StateSetInput { scope, key, value } = input;
                    let reserved = ctx.private.is_reserved(&scope);
                    let limit = ctx.snapshot().await.max_value_bytes;
                    let too_large = match limit.filter(|_| !reserved) {
                        None => false,
                        Some(limit) => crate::json_budget::size_within(&value, limit)
                            .map_err(|error| Error::Handler(format!("VALUE_SERIALIZATION_ERROR: {error}")))?
                            .is_none(),
                    };
                    let mut entry = Place { ctx: &ctx, scope: &scope, key: &key };
                    let changed = decide::set(&mut entry, reserved, too_large, Arc::new(value))
                        .await
                        .map_err(|refused| match (refused, limit) {
                            (Refused::TooLarge, Some(limit)) => Error::Handler(format!(
                                "VALUE_TOO_LARGE: value exceeds the configured max_value_bytes limit of {limit}"
                            )),
                            (refused, _) => refusal(refused, &scope, "SET_ERROR: Failed to set value"),
                        })?;
                    Ok(StreamSetResult {
                        old_value: changed.old.map(Arc::unwrap_or_clone),
                        new_value: Arc::unwrap_or_clone(changed.new),
                    })
                }
            })
            .description(
                "Store or write a value at a key in a state scope; it persists across sessions",
            )
            .metadata(titled("Save a value under a key"))
            .fx::<Idempotent>(),
        );
    }

    // state::compare-and-set — the primitive a claim needs. `get` then `set`
    // from outside cannot express "swap only if nobody moved it": two callers
    // reading the same value both write, and both believe they won.
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::compare-and-set",
            RegisterFunction::new_async(move |input: CompareAndSetInput| {
                let ctx = ctx.clone();
                async move {
                    let CompareAndSetInput {
                        scope,
                        key,
                        expected,
                        value,
                        create,
                    } = input;
                    let reserved = ctx.private.is_reserved(&scope);
                    let swap = Swap {
                        expected: expected.map(Arc::new),
                        value: Arc::new(value),
                        create,
                    };
                    let mut entry = Place {
                        ctx: &ctx,
                        scope: &scope,
                        key: &key,
                    };
                    let Swapped { swapped, current } =
                        decide::compare_and_set(&mut entry, reserved, &swap)
                            .await
                            .map_err(|refused| refusal(refused, &scope, "CAS_ERROR"))?;
                    Ok(CompareAndSetResult { swapped, current })
                }
            })
            .description(
                "Atomically set a value only if it currently equals `expected` (omit `expected` \
                 to mean 'only if absent', which a stored `null` counts as; `create: true` writes \
                 only when the key is not there at all). Returns { swapped, current }; on a miss \
                 `current` is the stored value, so the caller can recompute and retry.",
            )
            .metadata(titled("Save a value only if it hasn't changed"))
            .fx::<Idempotent>(),
        );
    }

    // state::barrier — fan-in as a condition. Registered beside the plain
    // state verbs because that is what it is: a function over one state key.
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::barrier",
            RegisterFunction::new_async(move |input: BarrierInput| {
                let ctx = ctx.clone();
                async move {
                    let cfg = input.condition_config.ok_or_else(|| {
                        Error::Handler(
                            "BARRIER_CONFIG: state::barrier needs `condition_config` \
                             { id, expect, key_from?, carry? } — on a harness::observe \
                             observer it goes in `conditions: [{ function_id, config }]`"
                                .to_string(),
                        )
                    })?;
                    let scope = crate::barrier::BARRIER_SCOPE;
                    let arrive = async {
                        ctx.adapter
                            .barrier_arrive(scope, &cfg.id, &cfg, &input.event)
                            .await
                            .fx::<Read<Entry>>()
                            .fx::<Write<Entry>>()
                    };
                    decide::ask(&mut Once::new(arrive), false)
                        .await
                        .map_err(|refused| refusal(refused, scope, "BARRIER_ERROR"))
                }
            })
            .description(
                "Fan-in gate for an observer condition: record one arrival and answer `skip` until \
                 the expected set has arrived, then `allow` exactly once carrying every \
                 arrival's payload.",
            )
            .metadata(titled("Go on only when everything has arrived")),
        );
    }

    // state::get
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::get",
            RegisterFunction::new_async(move |input: StateGetInput| {
                let ctx = ctx.clone();
                async move {
                    let read = async {
                        ctx.adapter
                            .get(&input.scope, &input.key)
                            .await
                            .fx::<Read<Entry>>()
                    };
                    let reserved = ctx.private.is_reserved(&input.scope);
                    decide::ask(&mut Once::new(read), reserved)
                        .await
                        .map(|value| value.map(StateValue))
                        .map_err(|refused| {
                            refusal(refused, &input.scope, "GET_ERROR: Failed to get value")
                        })
                }
            })
            .description("Read the value stored at a key in a state scope")
            .metadata(titled("Read one value"))
            .response_format(json_value_or_null_schema(
                "StateGetResponse",
                "The raw value stored at scope/key, or null if absent.",
            ))
            .fx::<Idempotent>()
            .fx::<Commutative>(),
        );
    }

    // state::delete — returns the deleted value; GET_ERROR if it cannot be read
    // first; the deleted event fires even when nothing existed.
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::delete",
            RegisterFunction::new_async(move |input: StateDeleteInput| {
                let ctx = ctx.clone();
                async move {
                    let (scope, key) = (input.scope.as_str(), input.key.as_str());
                    let mut entry = Place {
                        ctx: &ctx,
                        scope,
                        key,
                    };
                    let reserved = ctx.private.is_reserved(scope);
                    decide::delete(&mut entry, reserved)
                        .await
                        .map(|old| old.map(StateValue))
                        .map_err(|refused| {
                            refusal(refused, scope, "DELETE_ERROR: Failed to delete value")
                        })
                }
            })
            .description("Delete the value stored at a key in a state scope")
            .metadata(titled("Delete a key and its value"))
            .response_format(json_value_or_null_schema(
                "StateDeleteResponse",
                "The value that was deleted (read before delete), or null if it did not exist.",
            ))
            .fx::<Idempotent>()
            .fx::<Commutative>(),
        );
    }

    // state::update
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::update",
            RegisterFunction::new_async(move |input: StateUpdateInput| {
                let ctx = ctx.clone();
                async move {
                    let (scope, key) = (input.scope.as_str(), input.key.as_str());
                    let mut entry = Place {
                        ctx: &ctx,
                        scope,
                        key,
                    };
                    let reserved = ctx.private.is_reserved(scope);
                    let changed = decide::update(&mut entry, reserved, Ops(input.ops))
                        .await
                        .map_err(|refused| {
                            refusal(refused, scope, "UPDATE_ERROR: Failed to update value")
                        })?;
                    Ok(StreamUpdateResult {
                        old_value: changed.old.map(Arc::unwrap_or_clone),
                        new_value: Arc::unwrap_or_clone(changed.new),
                        errors: changed.notes,
                    })
                }
            })
            .description(
                "Update part of a stored value: set, merge, increment, append or remove fields",
            )
            .metadata(titled("Change part of a value")),
        );
    }

    // state::list — serialize immutable snapshot references once at the SDK boundary.
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::list",
            RegisterFunction::new_async(move |input: StateGetGroupInput| {
                let ctx = ctx.clone();
                async move {
                    let read = async { ctx.adapter.list(&input.scope).await.fx::<Read<Entry>>() };
                    let reserved = ctx.private.is_reserved(&input.scope);
                    let values =
                        decide::ask(&mut Once::new(read), reserved)
                            .await
                            .map_err(|refused| {
                                refusal(refused, &input.scope, "LIST_ERROR: Failed to list values")
                            })?;
                    let values: Vec<_> = values.into_iter().map(StateValue).collect();
                    Ok(Some(values))
                }
            })
            .description("List every value stored in a state scope")
            .metadata(titled("List every value in a scope"))
            .response_format(json_value_or_null_schema(
                "StateListResponse",
                "The values in the given scope, as a JSON array (or null on the \
                 rare serialization failure).",
            ))
            .fx::<Idempotent>()
            .fx::<Commutative>(),
        );
    }

    // state::list_keys — keys within a scope. Added alongside the console
    // state UI: state::list returns values only, which cannot drive per-item
    // navigation (no builtin counterpart; additive surface).
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::list_keys",
            RegisterFunction::new_async(move |input: StateGetGroupInput| {
                let ctx = ctx.clone();
                async move {
                    let read = async {
                        ctx.adapter
                            .list_keys(&input.scope)
                            .await
                            .fx::<Read<Entry>>()
                    };
                    let reserved = ctx.private.is_reserved(&input.scope);
                    let keys =
                        decide::ask(&mut Once::new(read), reserved)
                            .await
                            .map_err(|refused| {
                                refusal(
                                    refused,
                                    &input.scope,
                                    "LIST_KEYS_ERROR: Failed to list keys",
                                )
                            })?;
                    Ok(StateListKeysResult { keys })
                }
            })
            .description("List the keys stored in a state scope")
            .metadata(titled("List every key in a scope"))
            .fx::<Idempotent>()
            .fx::<Commutative>(),
        );
    }

    // state::list_groups — dedup + sort (builtin parity).
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::list_groups",
            RegisterFunction::new_async(move |_input: StateListGroupsInput| {
                let ctx = ctx.clone();
                async move {
                    let read = async {
                        let read = ctx.adapter.list_groups().await.fx::<Read<Entry>>();
                        read.map(|names| last_first(names, String::cmp))
                    };
                    let groups = decide::list(&mut Once::new(read), &*ctx.private, &ByName)
                        .await
                        .map_err(|refused| {
                            refusal(refused, "", "LIST_GROUPS_ERROR: Failed to list groups")
                        })?;
                    Ok(StateListGroupsResult { groups })
                }
            })
            .description("List all state scopes (groups) that hold values")
            .metadata(titled("List the names of all scopes"))
            .fx::<Idempotent>()
            .fx::<Commutative>(),
        );
    }

    // state::entries: keys with their values, paged. `state::list` has no keys
    // and `state::list_keys` no values, and neither stops before the engine's
    // frame limit.
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::entries",
            RegisterFunction::new_async(move |input: StateEntriesInput| {
                let ctx = ctx.clone();
                async move {
                    reject_reserved_scope(&ctx.private, &input.scope)?;
                    let limit = input.limit.map_or(entries::DEFAULT_LIMIT, |n| n as usize);
                    let named = input.keys.as_ref().map(Vec::len);
                    if named.is_some_and(|keys| keys > entries::MAX_LIMIT) {
                        return Err(Error::Handler(format!(
                            "INVALID_KEYS: at most {} keys are read at once",
                            entries::MAX_LIMIT
                        )));
                    }
                    let page = entries::EntriesPage {
                        after: input.cursor,
                        prefix: input.prefix.filter(|_| named.is_none()),
                        keys: input.keys.map(|keys| keys.into_iter().collect()),
                        limit: named.unwrap_or(limit).clamp(1, entries::MAX_LIMIT),
                        reverse: input.reverse,
                    };
                    ctx.adapter
                        .entries(&input.scope, &page)
                        .await
                        .fx::<Read<Entry>>()
                        .fx::<Write<Entry>>() // the read moves the store's last place (last-order)
                        .map_err(|e| {
                            Error::Handler(format!("ENTRIES_ERROR: Failed to read entries: {e}"))
                        })
                }
            })
            .description(
                "Read the keys of a state scope with their values, one page at a time in key \
                 order. Pass `next_cursor` back as `cursor` until it is absent: a key that stays \
                 in the scope comes exactly once, whatever is written meanwhile. A page also \
                 ends at about 1 MB; `prefix` selects keys by how they start, `keys` reads \
                 only the ones it names, and `reverse` gives the greatest keys first.",
            )
            .metadata(titled("Read a scope's keys and their values"))
            .fx::<Idempotent>()
            .fx::<Commutative>(),
        );
    }

    // state::scopes: what list_groups plus one list_keys per scope would tell.
    {
        let ctx = ctx.clone();
        iii.register_function(
            "state::scopes",
            RegisterFunction::new_async(move |_input: StateScopesInput| {
                let ctx = ctx.clone();
                async move {
                    let read = async {
                        let read = ctx.adapter.scopes().await.fx::<Read<Entry>>();
                        read.map(|scopes| last_first(scopes, by_name))
                    };
                    let scopes = decide::list(&mut Once::new(read), &*ctx.private, &ByName)
                        .await
                        .map_err(|refused| refusal(refused, "", SCOPES_ERROR))?;
                    Ok(StateScopesResult { scopes })
                }
            })
            .description("List every state scope with how many keys it holds, in one call")
            .metadata(titled("List every scope and count its keys"))
            .fx::<Idempotent>()
            .fx::<Commutative>(),
        );
    }

    // state::watchers: who a write of a key reaches. The native app cannot call
    // the engine, which is who knows.
    {
        let ctx = ctx.clone();
        let engine = iii.clone();
        iii.register_function(
            "state::watchers",
            RegisterFunction::new_async(move |input: StateWatchersInput| {
                let ctx = ctx.clone();
                let engine = engine.clone();
                async move {
                    reject_reserved_scope(&ctx.private, &input.scope)?;
                    let told = ctx.snapshot().await.events_enabled.unwrap_or(true);
                    watchers::watchers(&engine, &input.scope, input.key.as_deref(), told).await
                }
            })
            .description(
                "Who reacts when a key changes: the functions that observe state::on-changed, \
                 or a function that writes (state::set, state::update, state::delete, \
                 state::compare-and-set), with filters that a write of this key meets (of any \
                 key of the scope, without `key`). `exact` is false for one that only may \
                 react, because that depends on how or by whom it is written, on what, or on a \
                 condition it checks itself. Leaves out open screens and observers that are \
                 not delivering, and does not see who polls the key.",
            )
            .metadata(titled("See who reacts when a key changes")),
        );
    }

    // state::scope-options: the scope parameter of the native app's widgets.
    {
        let ctx = ctx.clone();
        iii.register_function(
            SCOPE_OPTIONS_FN,
            RegisterFunction::new_async(move |_input: StateScopesInput| {
                let ctx = ctx.clone();
                async move {
                    let read = async {
                        let read = ctx.adapter.scopes().await.fx::<Read<Entry>>();
                        read.map(|scopes| last_first(scopes, by_most))
                    };
                    let scopes = decide::list_first(
                        &mut Once::new(read),
                        &*ctx.private,
                        &Most { then: ByName },
                        MAX_SCOPE_OPTIONS,
                    )
                    .await
                    .map_err(|refused| refusal(refused, "", SCOPES_ERROR))?;
                    Ok::<_, Error>(StateScopeOptionsResult {
                        options: scopes.into_iter().map(scope_option).collect(),
                    })
                }
            })
            .description(
                "The scopes with the most keys, as the options of a widget's parameter: \
                 { options: [{ value, label, detail }] }",
            )
            .metadata(serde_json::json!({ "internal": true }))
            .fx::<Idempotent>()
            .fx::<Commutative>(),
        );
    }
}

/// What the widgets' form of the native app offers as scopes.
pub const SCOPE_OPTIONS_FN: &str = "state::scope-options";
/// `limits.maxWidgetParamOptions` of the native UI catalogue. The form has no search, and a store
/// may have a scope per session: the ones with the most keys are the ones a person would watch.
const MAX_SCOPE_OPTIONS: usize = 64;

const SCOPES_ERROR: &str = "SCOPES_ERROR: Failed to list scopes";

fn scope_option(scope: StateScope) -> StateScopeOption {
    StateScopeOption {
        detail: format!(
            "{} {}",
            grouped(scope.keys),
            if scope.keys == 1 { "key" } else { "keys" }
        ),
        label: scope.name.clone(),
        value: scope.name,
    }
}

/// `1205` as `1,205`. The host asks for the options without the person's
/// locale, so the thousands are apart as in English.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Input for [`CLAIM_NAMESPACE_ID`]. The handler resolves the caller (see
/// `caller_worker_id`) to its worker NAME and requires it to equal
/// `functions_prefix`. `_caller_worker_id` is kept for 0.24 engines, which
/// identify the caller only there, and is read only on such an engine.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ClaimNamespaceInput {
    /// Must equal the calling worker's name.
    pub functions_prefix: String,
    /// Storage scopes to reserve for this namespace.
    pub scopes: Vec<String>,
    #[serde(rename = "_caller_worker_id", default)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ClaimNamespaceResult {
    /// False when the namespace already owned everything asked for.
    pub claimed: bool,
    /// Every scope this namespace owns after the call.
    pub scopes: Vec<String>,
    /// The accessor ids now serving this namespace.
    pub functions: Vec<String>,
}

/// The engine-stamped id of the worker that made the current invocation:
/// `current_invocation().caller.worker_id`, else `None` and the caller fails
/// closed. The payload's `_caller_worker_id` is read only when
/// `engine_observes` is `Some(false)`: a 0.24 engine sends nothing else,
/// while an engine with observe stamps the caller on the invocation itself,
/// so there the payload field is never trusted (nor while the engine's
/// support is unknown). Reads the task-local invocation, so call it from the
/// handler's own future.
///
/// Observer activations are never trusted for caller identity: the engine
/// invokes the target on an observer's behalf, so there is no calling worker,
/// and the payload was not stamped for this call. An activation fails closed
/// before the payload fallback.
fn caller_worker_id(stamped: Option<&str>, engine_observes: Option<bool>) -> Option<String> {
    let ctx = iii_sdk::current_invocation();
    if ctx.as_ref().is_some_and(|ctx| ctx.activation.is_some()) {
        return None;
    }
    ctx.and_then(|ctx| ctx.caller)
        .and_then(|caller| caller.worker_id)
        .or_else(|| {
            stamped
                .filter(|_| engine_observes == Some(false))
                .map(str::to_string)
        })
}

/// Resolve the engine-stamped caller worker id to its registered NAME.
/// Engine builtins register with their name as id, so an exact id match is
/// accepted too.
async fn caller_worker_name(iii: &IIIClient, caller_worker_id: &str) -> Result<String, Error> {
    let workers = iii
        .call(iii_sdk::CallRequest {
            function_id: "engine::workers::list".to_string(),
            payload: serde_json::json!({}),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .map_err(|e| Error::Handler(format!("CALLER_LOOKUP_ERROR: {e}")))?;
    workers
        .get("workers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|worker| worker.get("id").and_then(Value::as_str) == Some(caller_worker_id))
        .and_then(|worker| worker.get("name").and_then(Value::as_str))
        .map(str::to_string)
        // An id the engine no longer lists cannot be authorized as a name.
        .ok_or_else(|| {
            Error::Handler(format!(
                "UNKNOWN_CALLER: worker id `{caller_worker_id}` is not registered"
            ))
        })
}

/// `state::claim-namespace` — a worker reserves its own private namespace.
/// Public by necessity (tenants call it) but authorized by identity: you may
/// only claim the namespace named after your own worker.
fn register_claim_namespace(iii: &Arc<IIIClient>, ctx: &Arc<StateCtx>) {
    let ctx = ctx.clone();
    let client = iii.clone();
    iii.register_function(
        CLAIM_NAMESPACE_ID,
        RegisterFunction::new_async(move |input: ClaimNamespaceInput| {
            let ctx = ctx.clone();
            let client = client.clone();
            async move {
                if !valid_prefix(&input.functions_prefix) {
                    return Err(Error::Handler(
                        "INVALID_PREFIX: functions_prefix must be non-empty [A-Za-z0-9_-]"
                            .to_string(),
                    ));
                }
                if input.scopes.iter().any(String::is_empty) {
                    return Err(Error::Handler(
                        "INVALID_SCOPE: scopes must be non-empty".to_string(),
                    ));
                }
                if let Some(scope) = input
                    .scopes
                    .iter()
                    .find(|scope| is_builtin_reserved_scope(scope))
                {
                    return Err(Error::Handler(format!(
                        "RESERVED_SCOPE: `{scope}` is state worker bookkeeping"
                    )));
                }
                let caller_worker_id = caller_worker_id(
                    input.caller_worker_id.as_deref(),
                    client.engine_supports_observe(),
                )
                .ok_or_else(|| {
                    Error::Handler(
                        "UNKNOWN_CALLER: the engine did not identify the caller".to_string(),
                    )
                })?;
                let caller = caller_worker_name(&client, &caller_worker_id).await?;
                if caller != input.functions_prefix {
                    return Err(Error::Handler(format!(
                        "FORBIDDEN: worker `{caller}` may only claim namespace `{caller}`, \
                         not `{}`",
                        input.functions_prefix
                    )));
                }

                let (claimed, namespace_is_new, scopes) =
                    claim_and_persist(&ctx, &input.functions_prefix, &input.scopes).await?;
                if claimed {
                    // Only the FIRST claim registers accessors — they read
                    // their owned scopes live, so a grown claim needs nothing
                    // (and re-registering would fail).
                    if namespace_is_new {
                        register_private_namespace_functions(
                            &client,
                            &ctx,
                            &PrivateNamespace {
                                functions_prefix: input.functions_prefix.clone(),
                                scopes: scopes.clone(),
                            },
                        );
                    }
                    tracing::info!(
                        prefix = %input.functions_prefix,
                        ?scopes,
                        "private namespace claimed"
                    );
                }
                let (get_id, list_id, cas_id) = internal_ids(&input.functions_prefix);
                Ok(ClaimNamespaceResult {
                    claimed,
                    scopes,
                    functions: vec![get_id, list_id, cas_id],
                })
            }
        })
        .description(
            "Reserve a private state namespace for the calling worker (its own worker name \
             only): its scopes leave public state::* and state::on-changed, and \
             `<prefix>::state::{get, list, compare-and-set}` accessors are registered. \
             Idempotent.",
        )
        .metadata(titled("Reserve scopes for one worker"))
        .fx::<Idempotent>(),
    );
}

/// The atomic middle of `state::claim-namespace`: reserve in memory, persist,
/// and roll the reservation back if persistence fails — separated from the
/// SDK closure so a failing adapter is testable. Returns
/// `(claimed, namespace_is_new, owned scopes sorted)`.
async fn claim_and_persist(
    ctx: &Arc<StateCtx>,
    functions_prefix: &str,
    requested: &[String],
) -> Result<(bool, bool, Vec<String>), Error> {
    let (fresh, namespace_is_new) = match ctx.private.claim(functions_prefix, requested) {
        ClaimOutcome::Conflict(reason) => {
            return Err(Error::Handler(format!("SCOPE_CONFLICT: {reason}")));
        }
        ClaimOutcome::Claimed {
            fresh,
            namespace_is_new,
        } => (fresh, namespace_is_new),
        ClaimOutcome::AlreadyOwned => (Vec::new(), false),
    };
    // `claim` never returns `Claimed` with nothing fresh.
    let claimed = !fresh.is_empty();
    let mut scopes: Vec<String> = ctx
        .private
        .owned_scopes(functions_prefix)
        .into_iter()
        .collect();
    scopes.sort();
    if claimed {
        // Persist BEFORE registering: a crash between the two costs a
        // restart's re-registration, never a silently unreserved scope. A
        // persist FAILURE rolls the in-memory claim back so the retry
        // re-claims and re-persists — otherwise it would see AlreadyOwned
        // and return accessor ids no handler will ever serve.
        if let Err(error) = persist_claim(ctx, functions_prefix, &scopes).await {
            ctx.private.release(functions_prefix, &fresh);
            return Err(error);
        }
        remove_stored_nulls(ctx, &fresh).await;
    }
    Ok((claimed, namespace_is_new, scopes))
}

/// Keys a worker deleted with a swap to `null` before that removed them. They
/// read as absent, so nobody misses them; a failure leaves them for the next
/// boot.
async fn remove_stored_nulls(ctx: &Arc<StateCtx>, scopes: &[String]) {
    for scope in scopes {
        let removed = ctx
            .adapter
            .remove_nulls(scope)
            .await
            .fx::<Delete<Entry>>()
            .fx::<Write<Entry>>(); // `kv` writes the scope again, without the keys
        match removed {
            Ok(0) => {}
            Ok(removed) => tracing::info!(%scope, removed, "removed the deleted keys of a scope"),
            Err(error) => {
                tracing::warn!(%scope, %error, "could not remove the deleted keys of a scope");
            }
        }
    }
}

async fn persist_claim(
    ctx: &Arc<StateCtx>,
    functions_prefix: &str,
    scopes: &[String],
) -> Result<(), Error> {
    ctx.adapter
        .set(
            CLAIMS_SCOPE,
            functions_prefix,
            serde_json::json!({ "functions_prefix": functions_prefix, "scopes": scopes }).into(),
        )
        .await
        .fx::<Write<Entry>>()
        .map(|_| ())
        .map_err(|e| Error::Handler(format!("CLAIM_PERSIST_ERROR: {e}")))
}

/// Restore claims persisted by earlier runs. Called at boot, before the public
/// `state::*` functions are registered: a state restart restores the accessors
/// and reservations on its own, with no window where a persisted private
/// scope answers public calls. An unreadable ledger fails the boot — starting
/// with an empty registry would silently serve private scopes publicly and
/// let another namespace claim them.
pub async fn restore_persisted_claims(
    iii: &Arc<IIIClient>,
    ctx: &Arc<StateCtx>,
) -> anyhow::Result<()> {
    let stored = ctx
        .adapter
        .list(CLAIMS_SCOPE)
        .await
        .fx::<Read<Entry>>()
        .map_err(|error| {
            anyhow::anyhow!("could not read persisted private-namespace claims: {error}")
        })?;
    for value in stored {
        let Ok(namespace) = <PrivateNamespace as serde::Deserialize>::deserialize(value.as_ref())
        else {
            tracing::error!(?value, "skipping unreadable private-namespace claim");
            continue;
        };
        match ctx
            .private
            .claim(&namespace.functions_prefix, &namespace.scopes)
        {
            ClaimOutcome::Conflict(reason) => {
                tracing::error!(
                    prefix = %namespace.functions_prefix,
                    %reason,
                    "persisted claim conflicts; skipped"
                );
            }
            _ => {
                remove_stored_nulls(ctx, &namespace.scopes).await;
                register_private_namespace_functions(iii, ctx, &namespace);
                tracing::info!(
                    prefix = %namespace.functions_prefix,
                    scopes = ?namespace.scopes,
                    "private namespace restored"
                );
            }
        }
    }
    Ok(())
}

/// Private persistence primitives for the workers that claimed a namespace
/// in `StateConfig::private_namespaces`. They never emit `state::on-changed`
/// by design: an observer claim must not recursively fire a catch-all state
/// observer.
/// Each accessor is hard-scoped to ITS namespace's own scopes — one tenant
/// can never reach another tenant's bookkeeping.
fn register_private_namespace_functions(
    iii: &Arc<IIIClient>,
    ctx: &Arc<StateCtx>,
    namespace: &PrivateNamespace,
) {
    let internal = serde_json::json!({ "internal": true, "trace_hidden": true });
    let prefix = namespace.functions_prefix.clone();
    let (get_id, list_id, cas_id) = internal_ids(&prefix);

    {
        let ctx = ctx.clone();
        let prefix = prefix.clone();
        iii.register_function(
            &get_id,
            RegisterFunction::new_async(move |input: StateGetInput| {
                let ctx = ctx.clone();
                let prefix = prefix.clone();
                async move {
                    require_owned_scope(&ctx.private.owned_scopes(&prefix), &prefix, &input.scope)?;
                    ctx.adapter
                        .get(&input.scope, &input.key)
                        .await
                        .fx::<Read<Entry>>()
                        .map_err(|e| Error::Handler(format!("GET_ERROR: {e}")))
                }
            })
            .description(format!(
                "Internal: read private `{}` bookkeeping state",
                namespace.functions_prefix
            ))
            .metadata(internal.clone())
            .response_format(json_value_or_null_schema(
                "PrivateStateGetResponse",
                "The raw private value, or null if absent.",
            )),
        );
    }

    {
        let ctx = ctx.clone();
        let prefix = prefix.clone();
        iii.register_function(
            &list_id,
            RegisterFunction::new_async(move |input: StateGetGroupInput| {
                let ctx = ctx.clone();
                let prefix = prefix.clone();
                async move {
                    require_owned_scope(&ctx.private.owned_scopes(&prefix), &prefix, &input.scope)?;
                    let values = ctx
                        .adapter
                        .list(&input.scope)
                        .await
                        .fx::<Read<Entry>>()
                        .map_err(|e| Error::Handler(format!("LIST_ERROR: {e}")))?;
                    let values: Vec<_> = values.into_iter().map(StateValue).collect();
                    Ok(Some(values))
                }
            })
            .description(format!(
                "Internal: list private `{}` bookkeeping state",
                namespace.functions_prefix
            ))
            .metadata(internal.clone())
            .response_format(json_value_or_null_schema(
                "PrivateStateListResponse",
                "Private values in the given scope.",
            )),
        );
    }

    {
        let ctx = ctx.clone();
        iii.register_function(
            &cas_id,
            RegisterFunction::new_async(move |input: PrivateCompareAndSetInput| {
                let ctx = ctx.clone();
                let prefix = prefix.clone();
                async move { private_compare_and_set(&ctx, &prefix, input).await }
            })
            .description(format!(
                "Internal: atomically update private `{}` bookkeeping state",
                namespace.functions_prefix
            ))
            .metadata(internal),
        );
    }
}

#[cfg(test)]
mod private_namespace_tests {
    use super::*;

    fn scope_options(scopes: Vec<StateScope>) -> Vec<StateScopeOption> {
        let by = Most { then: ByName };
        let mut listed = decide::names::listed(scopes, &PrivateNamespaces::default(), &by);
        listed.keep(MAX_SCOPE_OPTIONS);
        listed.into_iter().map(scope_option).collect()
    }

    #[test]
    fn scope_options_are_the_fullest_and_fit_the_form() {
        let scopes = (0..100u64)
            .map(|i| StateScope {
                name: format!("s{i:02}"),
                keys: i / 2,
            })
            .collect();
        let options = scope_options(scopes);
        assert_eq!(options.len(), MAX_SCOPE_OPTIONS);
        let names: Vec<&str> = options.iter().take(3).map(|o| o.value.as_str()).collect();
        assert_eq!(names, ["s98", "s99", "s96"], "a tie goes by name");
        assert_eq!(options[0].detail, "49 keys");
    }

    /// The library sorts, and the decision only looks: one look for each scope but the first.
    #[test]
    fn a_long_list_is_not_sorted_twice() {
        struct Looks<O>(O, std::cell::Cell<usize>);
        impl<O: Order<StateScope>> Order<StateScope> for Looks<O> {
            fn before(&self, a: &StateScope, b: &StateScope) -> bool {
                self.1.set(self.1.get() + 1);
                self.0.before(a, b)
            }
        }
        fn looks(
            order: impl Order<StateScope>,
            last_first: impl Fn(Vec<StateScope>) -> Vec<StateScope>,
        ) -> (Vec<String>, usize) {
            let scopes = (0..1000u64).map(|i| StateScope {
                name: format!("s{}", i * 7919 % 1000),
                keys: i % 7,
            });
            let order = Looks(order, Default::default());
            let private = PrivateNamespaces::default();
            let listed = decide::names::listed(last_first(scopes.collect()), &private, &order);
            let names = listed.into_iter().map(|scope| scope.name).collect();
            (names, order.1.get())
        }
        let most = || Most { then: ByName };
        let names = [
            (
                looks(ByName, |all| last_first(all, by_name)),
                looks(ByName, |all| all),
            ),
            (
                looks(most(), |all| last_first(all, by_most)),
                looks(most(), |all| all),
            ),
        ];
        for ((names, looked), (sorted_here, compared)) in names {
            assert_eq!(names, sorted_here);
            assert_eq!(looked, 999);
            assert!(compared > 5000, "{compared}");
        }
    }

    #[test]
    fn scope_options_write_their_counts_with_the_thousands_apart() {
        let details: Vec<String> = [1_205u64, 1, 999, 1_000, 1_234_567]
            .into_iter()
            .map(|keys| StateScope {
                name: format!("s{keys}"),
                keys,
            })
            .map(|scope| scope_options(vec![scope]).remove(0).detail)
            .collect();
        assert_eq!(
            details,
            [
                "1,205 keys",
                "1 key",
                "999 keys",
                "1,000 keys",
                "1,234,567 keys"
            ]
        );
    }

    #[test]
    fn durable_private_cas_is_opt_in() {
        let input: PrivateCompareAndSetInput = serde_json::from_value(serde_json::json!({
            "scope":"provider-openai-codex-auth", "key":"session", "value":null
        }))
        .unwrap();
        assert!(!input.durable);
    }

    #[tokio::test]
    async fn durable_private_cas_flushes_cleanup_before_a_reload() {
        let dir =
            std::env::temp_dir().join(format!("codex-state-cleanup-{}", uuid::Uuid::new_v4()));
        let config = serde_json::json!({
            "store_method":"file_based", "file_path":dir, "save_interval_ms":3_600_000
        });
        let adapter = Arc::new(crate::adapters::KvStoreAdapter::new(Some(config.clone())));
        let scope = "provider-openai-codex-auth";
        let old = serde_json::json!({"credential":{"access_token":"synthetic-token"}});
        adapter
            .set(scope, "session", old.clone().into())
            .await
            .unwrap();
        adapter.flush().await.unwrap();
        let ctx = test_ctx(adapter.clone());
        ctx.private.claim("provider-openai-codex", &[scope.into()]);
        let input = serde_json::from_value(serde_json::json!({
            "scope":scope, "key":"session", "expected":old, "value":null, "durable":true
        }))
        .unwrap();
        assert!(
            private_compare_and_set(&ctx, "provider-openai-codex", input)
                .await
                .unwrap()
                .swapped
        );
        let reopened = crate::adapters::KvStoreAdapter::new(Some(config));
        assert_eq!(reopened.get(scope, "session").await.unwrap(), None);
        for file in std::fs::read_dir(&dir).unwrap().flatten() {
            assert!(
                !std::fs::read(file.path())
                    .unwrap()
                    .windows(b"synthetic-token".len())
                    .any(|part| part == b"synthetic-token")
            );
        }
        adapter.destroy().await.unwrap();
        reopened.destroy().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_private_swap_to_null_removes_the_key_and_the_public_one_stores_it() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("state-removal-{}", uuid::Uuid::new_v4()));
        let config =
            json!({"store_method":"file_based", "file_path":dir, "save_interval_ms":3_600_000});
        let adapter = Arc::new(crate::adapters::KvStoreAdapter::new(Some(config.clone())));
        let emitter = Arc::new(RecordingEmitter::default());
        emitter
            .observed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let ctx = ctx_with(adapter.clone(), emitter.clone());
        ctx.private.claim("harness", &["bindings".into()]);
        let swap = async |key: &str, expected: Value, value: Value, durable: bool| {
            let input = serde_json::from_value(json!({
                "scope":"bindings", "key":key, "expected":expected, "value":value, "durable":durable
            }))
            .unwrap();
            let result = private_compare_and_set(&ctx, "harness", input).await;
            serde_json::to_value(result.unwrap()).unwrap()
        };
        // The scopes' files; the last place given is kept next to them.
        let files = || {
            std::fs::read_dir(&dir)
                .unwrap()
                .filter(|file| file.as_ref().unwrap().path().extension() == Some("bin".as_ref()))
                .count()
        };
        let swapped = |durable| json!({"swapped": true, "durable": durable});

        for key in ["a", "b", "c"] {
            swap(key, Value::Null, json!({"fires": 1}), false).await;
        }
        assert_eq!(
            swap("b", json!({"fires": 2}), Value::Null, false).await,
            json!({"swapped": false, "current": {"fires": 1}, "durable": false})
        );
        assert_eq!(
            swap("b", json!({"fires": 1}), Value::Null, false).await,
            swapped(false)
        );
        assert_eq!(adapter.list_keys("bindings").await.unwrap(), ["a", "c"]);
        // Nothing there, and nothing left behind by saying so.
        assert_eq!(
            swap("b", Value::Null, Value::Null, false).await,
            swapped(false)
        );
        assert_eq!(adapter.list_keys("bindings").await.unwrap(), ["a", "c"]);
        // It can be claimed again, as a key that never was.
        assert_eq!(
            swap("b", Value::Null, json!(7), false).await,
            swapped(false)
        );
        assert_eq!(swap("b", json!(7), Value::Null, true).await, swapped(true));

        // The last key takes the scope with it, from the disk too.
        assert_eq!(files(), 1);
        for key in ["a", "c"] {
            swap(key, json!({"fires": 1}), Value::Null, true).await;
        }
        assert_eq!(adapter.list_groups().await.unwrap(), Vec::<String>::new());
        assert_eq!(files(), 0);
        assert!(emitter.emitted.lock().await.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn the_nulls_of_a_scope_go_when_it_is_claimed() {
        let adapter = Arc::new(crate::adapters::KvStoreAdapter::new(Some(
            serde_json::json!({"store_method": "in_memory"}),
        )));
        for (scope, key, value) in [
            ("ours", "gone", Value::Null),
            ("ours", "kept", serde_json::json!({"n": null})),
            ("ours", "gone too", Value::Null),
            ("all gone", "x", Value::Null),
            ("theirs", "reserved", Value::Null),
        ] {
            adapter.set(scope, key, value.into()).await.unwrap();
        }
        let ctx = test_ctx(adapter.clone());
        claim_and_persist(&ctx, "harness", &["ours".into(), "all gone".into()])
            .await
            .unwrap();
        assert_eq!(adapter.list_keys("ours").await.unwrap(), ["kept"]);
        assert_eq!(adapter.list_keys("theirs").await.unwrap(), ["reserved"]);
        let mut scopes = adapter.list_groups().await.unwrap();
        scopes.sort();
        assert_eq!(scopes, [CLAIMS_SCOPE, "ours", "theirs"]);
    }

    #[tokio::test]
    async fn private_cas_says_when_the_write_lives_in_memory_only() {
        let dir = std::env::temp_dir().join(format!("state-volatile-{}", uuid::Uuid::new_v4()));
        for (config, volatile) in [
            (serde_json::json!({"store_method": "in_memory"}), true),
            (
                serde_json::json!({"store_method": "file_based", "file_path": dir}),
                false,
            ),
        ] {
            let ctx = test_ctx(Arc::new(crate::adapters::KvStoreAdapter::new(Some(config))));
            ctx.private.claim("cron", &["cron_schedules".into()]);
            let answer = async |durable: bool| {
                let input = serde_json::from_value(serde_json::json!({
                    "scope": "cron_schedules", "key": "nightly", "value": 1, "durable": durable,
                }))
                .unwrap();
                let result = private_compare_and_set(&ctx, "cron", input).await.unwrap();
                serde_json::to_value(result).unwrap()
            };
            let mut swapped = serde_json::json!({"swapped": true, "durable": true});
            let mut missed = serde_json::json!({"swapped": false, "current": 1, "durable": false});
            if volatile {
                swapped["volatile"] = true.into();
                missed["volatile"] = true.into();
            }
            assert_eq!(answer(true).await, swapped);
            assert_eq!(answer(false).await, missed);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn scopes(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// Adapter whose `set` fails once, then succeeds: the `persist_claim`
    /// failure a retry must recover from. Everything else is unreachable in
    /// the claim path.
    #[derive(Default)]
    struct FailFirstAdapter {
        failed: std::sync::atomic::AtomicBool,
        cas_value: tokio::sync::Mutex<Option<Value>>,
        flush_calls: std::sync::atomic::AtomicUsize,
        fail_flush: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl StateAdapter for FailFirstAdapter {
        async fn set(
            &self,
            _scope: &str,
            _key: &str,
            _value: Arc<Value>,
        ) -> anyhow::Result<Done<Arc<Value>, ()>> {
            if !self.failed.swap(true, std::sync::atomic::Ordering::SeqCst) {
                anyhow::bail!("disk full");
            }
            Ok(Done {
                old: None,
                seen: (),
                stepped: true,
                changed: true,
                order: None,
            })
        }
        async fn get(&self, _: &str, _: &str) -> anyhow::Result<Option<Arc<Value>>> {
            unreachable!()
        }
        async fn delete(&self, _: &str, _: &str) -> anyhow::Result<Done<Arc<Value>, ()>> {
            unreachable!()
        }
        async fn update(
            &self,
            _: &str,
            _: &str,
            _: Ops,
        ) -> anyhow::Result<Done<Arc<Value>, Updated>> {
            unreachable!()
        }
        async fn compare_and_set(
            &self,
            _: &str,
            _: &str,
            expected: Option<&Value>,
            value: Option<Value>,
        ) -> anyhow::Result<CompareAndSetOutcome> {
            let mut current = self.cas_value.lock().await;
            if crate::adapters::cas_matches(expected, current.as_ref()) {
                Ok(CompareAndSetOutcome::Swapped {
                    old_value: std::mem::replace(&mut *current, value),
                    order: None,
                })
            } else {
                Ok(CompareAndSetOutcome::NotSwapped {
                    current: current.clone().unwrap_or(Value::Null),
                })
            }
        }
        async fn create(&self, _: &str, _: &str, _: Value) -> anyhow::Result<CompareAndSetOutcome> {
            unreachable!()
        }
        async fn remove_nulls(&self, _: &str) -> anyhow::Result<usize> {
            Ok(0)
        }
        fn is_volatile(&self) -> bool {
            false
        }
        async fn flush(&self) -> anyhow::Result<()> {
            self.flush_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self
                .fail_flush
                .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                anyhow::bail!("test flush failure");
            }
            Ok(())
        }
        async fn barrier_arrive(
            &self,
            _: &str,
            _: &str,
            _: &crate::barrier::BarrierConfig,
            _: &Value,
        ) -> anyhow::Result<crate::barrier::Decision> {
            unreachable!()
        }
        async fn list(&self, _: &str) -> anyhow::Result<Vec<Arc<Value>>> {
            unreachable!()
        }
        async fn list_keys(&self, _: &str) -> anyhow::Result<Vec<String>> {
            unreachable!()
        }
        async fn list_groups(&self) -> anyhow::Result<Vec<String>> {
            unreachable!()
        }
        async fn entries(
            &self,
            _: &str,
            _: &entries::EntriesPage,
        ) -> anyhow::Result<crate::structs::StateEntriesResult> {
            unreachable!()
        }
        async fn scopes(&self) -> anyhow::Result<Vec<crate::structs::StateScope>> {
            unreachable!()
        }
        async fn destroy(&self) -> anyhow::Result<()> {
            Ok(())
        }
    }

    /// `state::on-changed` with a switchable observer count.
    #[derive(Default)]
    struct RecordingEmitter {
        observed: std::sync::atomic::AtomicBool,
        emitted: tokio::sync::Mutex<Vec<Value>>,
    }

    #[async_trait::async_trait]
    impl ChangeEmitter for RecordingEmitter {
        fn is_observed(&self) -> bool {
            self.observed.load(std::sync::atomic::Ordering::SeqCst)
        }
        async fn emit(&self, event: Value) {
            self.emitted.lock().await.push(event);
        }
    }

    fn test_ctx(adapter: Arc<dyn StateAdapter>) -> Arc<StateCtx> {
        ctx_with(adapter, Arc::default())
    }

    #[tokio::test]
    async fn durable_private_cas_retries_flush_after_cleanup_in_memory() {
        use std::sync::atomic::Ordering;
        let adapter = Arc::new(FailFirstAdapter::default());
        let old = serde_json::json!({"credential":"synthetic-token"});
        *adapter.cas_value.lock().await = Some(old.clone());
        adapter.fail_flush.store(true, Ordering::SeqCst);
        let ctx = test_ctx(adapter.clone());
        ctx.private.claim("provider-openai-codex", &["auth".into()]);
        let request = || {
            serde_json::from_value(serde_json::json!({
                "scope":"auth", "key":"session", "expected":old, "value":null, "durable":true
            }))
            .unwrap()
        };
        assert!(
            private_compare_and_set(&ctx, "provider-openai-codex", request())
                .await
                .is_err()
        );
        assert_eq!(*adapter.cas_value.lock().await, None);
        let retried = private_compare_and_set(&ctx, "provider-openai-codex", request())
            .await
            .unwrap();
        assert!(retried.durable);
        assert!(!retried.swapped);
        assert_eq!(retried.current, Some(Value::Null));
        assert_eq!(adapter.flush_calls.load(Ordering::SeqCst), 2);
        assert!(
            private_compare_and_set(&ctx, "intruder", request())
                .await
                .is_err()
        );
        assert_eq!(adapter.flush_calls.load(Ordering::SeqCst), 2);
        let nondurable = serde_json::from_value(serde_json::json!({
            "scope":"auth", "key":"session", "value":"next"
        }))
        .unwrap();
        assert!(
            private_compare_and_set(&ctx, "provider-openai-codex", nondurable)
                .await
                .unwrap()
                .swapped
        );
        assert_eq!(adapter.flush_calls.load(Ordering::SeqCst), 2);

        // It removes a key by swapping it to `null`, so it creates none.
        let create = serde_json::from_value(serde_json::json!({
            "scope":"auth", "key":"new", "value":null, "create":true
        }))
        .unwrap();
        let refused = private_compare_and_set(&ctx, "provider-openai-codex", create).await;
        assert!(refused.unwrap_err().to_string().contains("INVALID_INPUT"));
    }

    fn ctx_with(
        adapter: Arc<dyn StateAdapter>,
        on_changed: Arc<RecordingEmitter>,
    ) -> Arc<StateCtx> {
        Arc::new(StateCtx {
            adapter,
            config: Arc::new(RwLock::new(Arc::new(StateConfig::default()))),
            on_changed,
            private: Arc::new(PrivateNamespaces::default()),
        })
    }

    #[tokio::test]
    async fn every_committed_change_is_one_event() {
        let emitter = Arc::new(RecordingEmitter::default());
        emitter
            .observed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let ctx = ctx_with(Arc::new(FailFirstAdapter::default()), emitter.clone());
        let old = serde_json::json!({"status": "pending"});
        let new = serde_json::json!({"status": "shipped"});
        ctx.emit_change(
            StateEventType::Updated,
            "orders",
            "o1",
            Some(&old),
            &new,
            None,
        )
        .await;
        ctx.emit_change(
            StateEventType::Deleted,
            "orders",
            "o2",
            None,
            &Value::Null,
            None,
        )
        .await;

        let emitted = emitter.emitted.lock().await;
        assert_eq!(emitted.len(), 2);
        assert_eq!(emitted[0]["type"], "state");
        assert_eq!(emitted[0]["event_type"], "state:updated");
        assert_eq!(emitted[0]["scope"], "orders");
        assert_eq!(emitted[0]["key"], "o1");
        assert_eq!(emitted[0]["old_value"], old);
        assert_eq!(emitted[0]["new_value"], new);
        assert_eq!(emitted[1]["event_type"], "state:deleted");
        assert_eq!(emitted[1]["old_value"], Value::Null);
        assert_eq!(emitted[1]["new_value"], Value::Null);
    }

    #[tokio::test]
    async fn an_event_names_the_function_that_wrote() {
        let emitter = Arc::new(RecordingEmitter::default());
        emitter
            .observed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let ctx = ctx_with(Arc::new(FailFirstAdapter::default()), emitter.clone());
        let v = serde_json::json!(1);
        let emit = || ctx.emit_change(StateEventType::Created, "orders", "o1", None, &v, None);

        let mut from_a_function = invocation(Some("w-1"));
        let caller = from_a_function.caller.as_mut().unwrap();
        caller.worker_name = Some("checkout".into());
        caller.function_id = Some("checkout::confirm".into());
        iii_sdk::scope(from_a_function, emit()).await;
        // A call made outside any function, then one nobody is named for.
        iii_sdk::scope(invocation(Some("w-2")), emit()).await;
        emit().await;

        let emitted = emitter.emitted.lock().await;
        assert_eq!(
            emitted[0]["writer"],
            serde_json::json!({"function_id": "checkout::confirm", "worker_name": "checkout"})
        );
        assert_eq!(
            emitted[1]["writer"],
            serde_json::json!({"worker_name": "harness"})
        );
        assert!(emitted[2].get("writer").is_none());
    }

    #[tokio::test]
    async fn every_scope_is_emitted_while_observed_and_none_while_not() {
        // Observers select with their own filters: the worker emits every
        // scope while anyone observes, and nothing while nobody does.
        let emitter = Arc::new(RecordingEmitter::default());
        let ctx = ctx_with(Arc::new(FailFirstAdapter::default()), emitter.clone());
        let v = serde_json::json!(1);
        ctx.emit_change(StateEventType::Created, "orders", "a", None, &v, None)
            .await;
        emitter
            .observed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        ctx.emit_change(StateEventType::Created, "users", "b", None, &v, None)
            .await;
        ctx.emit_change(StateEventType::Created, "orders", "c", None, &v, None)
            .await;
        let emitted = emitter.emitted.lock().await;
        assert_eq!(emitted.len(), 2, "the unobserved write emitted nothing");
        assert_eq!(emitted[0]["scope"], "users");
        assert_eq!(emitted[1]["scope"], "orders");
    }

    #[tokio::test]
    async fn private_scopes_and_the_live_gate_emit_nothing() {
        let emitter = Arc::new(RecordingEmitter::default());
        emitter
            .observed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let ctx = ctx_with(Arc::new(FailFirstAdapter::default()), emitter.clone());
        ctx.private.claim("acme", &scopes(&["acme_ledger"]));
        let v = serde_json::json!(1);
        ctx.emit_change(StateEventType::Created, "acme_ledger", "k", None, &v, None)
            .await;
        ctx.emit_change(StateEventType::Created, CLAIMS_SCOPE, "k", None, &v, None)
            .await;
        *ctx.config.write().await = Arc::new(StateConfig {
            events_enabled: Some(false),
            ..StateConfig::default()
        });
        ctx.emit_change(StateEventType::Created, "orders", "k", None, &v, None)
            .await;
        assert!(emitter.emitted.lock().await.is_empty());
    }

    fn invocation(caller_worker_id: Option<&str>) -> iii_sdk::InvocationCtx {
        iii_sdk::InvocationCtx {
            function_id: CLAIM_NAMESPACE_ID.to_string(),
            invocation_id: "inv-1".to_string(),
            caller: Some(iii_sdk::protocol::Caller {
                worker_id: caller_worker_id.map(String::from),
                worker_name: Some("harness".to_string()),
                ..Default::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        }
    }

    /// With observe, without it (0.24), and not known yet.
    const ENGINES: [Option<bool>; 3] = [Some(true), Some(false), None];

    #[tokio::test]
    async fn the_invocation_caller_wins_over_the_payload_stamp() {
        for engine in ENGINES {
            let resolved = iii_sdk::scope(invocation(Some("from-ctx")), async {
                caller_worker_id(Some("from-payload"), engine)
            })
            .await;
            assert_eq!(resolved.as_deref(), Some("from-ctx"));
        }
    }

    #[tokio::test]
    async fn the_payload_stamp_serves_engines_without_observe() {
        // 0.24: no caller on the invocation (or no worker id in it).
        let no_worker_id = iii_sdk::scope(invocation(None), async {
            caller_worker_id(Some("from-payload"), Some(false))
        })
        .await;
        assert_eq!(no_worker_id.as_deref(), Some("from-payload"));
        let mut no_caller = invocation(None);
        no_caller.caller = None;
        let resolved = iii_sdk::scope(no_caller, async {
            caller_worker_id(Some("from-payload"), Some(false))
        })
        .await;
        assert_eq!(resolved.as_deref(), Some("from-payload"));
        // Outside any invocation.
        assert_eq!(
            caller_worker_id(Some("from-payload"), Some(false)).as_deref(),
            Some("from-payload")
        );
    }

    #[tokio::test]
    async fn the_payload_stamp_is_never_read_unless_the_engine_lacks_observe() {
        // An engine with observe stamps the caller on the invocation; until
        // the engine's support is known, nothing is trusted either.
        for engine in [Some(true), None] {
            let no_worker_id = iii_sdk::scope(invocation(None), async {
                caller_worker_id(Some("from-payload"), engine)
            })
            .await;
            assert_eq!(no_worker_id, None);
            let mut no_caller = invocation(None);
            no_caller.caller = None;
            let resolved = iii_sdk::scope(no_caller, async {
                caller_worker_id(Some("from-payload"), engine)
            })
            .await;
            assert_eq!(resolved, None);
            assert_eq!(caller_worker_id(Some("from-payload"), engine), None);
        }
    }

    #[tokio::test]
    async fn an_observer_activation_never_falls_back_to_the_payload() {
        // Defense in depth: identity never comes from an activation, whatever
        // its payload carries.
        let mut activation = invocation(None);
        activation.caller = Some(iii_sdk::protocol::Caller {
            worker_name: Some("iii-engine".to_string()),
            ..Default::default()
        });
        activation.activation = Some(iii_sdk::protocol::Activation {
            observer_id: "obs-1".to_string(),
            activation_id: Some("act-1".to_string()),
        });
        for engine in ENGINES {
            let resolved = iii_sdk::scope(activation.clone(), async {
                caller_worker_id(Some("from-payload"), engine)
            })
            .await;
            assert_eq!(resolved, None);
        }
        // Even with a worker id on the activation's caller.
        activation.caller.as_mut().unwrap().worker_id = Some("engine-id".to_string());
        for engine in ENGINES {
            let resolved = iii_sdk::scope(activation.clone(), async {
                caller_worker_id(Some("from-payload"), engine)
            })
            .await;
            assert_eq!(resolved, None);
        }
    }

    #[tokio::test]
    async fn no_stamp_at_all_fails_closed() {
        for engine in ENGINES {
            assert_eq!(caller_worker_id(None, engine), None);
            let resolved =
                iii_sdk::scope(invocation(None), async { caller_worker_id(None, engine) }).await;
            assert_eq!(resolved, None);
        }
    }

    #[tokio::test]
    async fn a_failed_persist_rolls_back_and_the_retry_succeeds() {
        let ctx = test_ctx(Arc::new(FailFirstAdapter::default()));
        let wanted = scopes(&["acme_ledger"]);

        let error = claim_and_persist(&ctx, "acme", &wanted)
            .await
            .expect_err("the first attempt must surface the persist failure");
        assert!(error.to_string().contains("CLAIM_PERSIST_ERROR"), "{error}");
        // Rolled back: nothing reserved, nothing owned.
        assert!(!ctx.private.is_reserved("acme_ledger"));
        assert!(ctx.private.owned_scopes("acme").is_empty());

        // The retry re-claims (fresh again), persists, and reports NEW — so
        // the caller registers the accessors exactly once.
        let (claimed, namespace_is_new, owned) = claim_and_persist(&ctx, "acme", &wanted)
            .await
            .expect("the retry must claim and persist");
        assert!(claimed && namespace_is_new);
        assert_eq!(owned, wanted);
        assert!(ctx.private.is_reserved("acme_ledger"));
    }

    #[test]
    fn claiming_reserves_scopes_and_is_idempotent() {
        // Neutral tenant names on purpose: this worker knows no tenant.
        let private = PrivateNamespaces::default();
        assert!(!private.is_reserved("acme_ledger"));

        assert!(matches!(
            private.claim("acme", &scopes(&["acme_ledger", "acme_owner"])),
            ClaimOutcome::Claimed { fresh, namespace_is_new: true } if fresh.len() == 2
        ));
        assert!(private.is_reserved("acme_ledger"));
        assert!(reject_reserved_scope(&private, "acme_ledger").is_err());
        assert!(reject_reserved_scope(&private, "agent_state").is_ok());

        // Re-claiming the same namespace is a no-op — the harness re-claims
        // on every boot and after any state restart.
        assert!(matches!(
            private.claim("acme", &scopes(&["acme_ledger", "acme_owner"])),
            ClaimOutcome::AlreadyOwned
        ));
        // Growing an existing claim adds only the new scope.
        assert!(matches!(
            private.claim("acme", &scopes(&["acme_ledger", "acme_extra"])),
            // Grown, not new: the accessors already exist.
            ClaimOutcome::Claimed { fresh, namespace_is_new: false }
                if fresh == vec!["acme_extra".to_string()]
        ));
    }

    #[test]
    fn a_scope_belongs_to_its_first_claimant() {
        let private = PrivateNamespaces::default();
        private.claim("first", &scopes(&["shared"]));
        match private.claim("second", &scopes(&["second_own", "shared"])) {
            ClaimOutcome::Conflict(reason) => assert!(reason.contains("`first`"), "{reason}"),
            _ => panic!("a foreign scope must fail the claim"),
        }
        // All-or-nothing: the conflicting claim reserved nothing at all.
        assert!(!private.is_reserved("second_own"));
    }

    #[test]
    fn release_rolls_a_failed_persist_back() {
        let private = PrivateNamespaces::default();
        let ClaimOutcome::Claimed { fresh, .. } = private.claim("acme", &scopes(&["acme_ledger"]))
        else {
            panic!("first claim must succeed")
        };
        // persist_claim failed → the handler releases the fresh scopes...
        private.release("acme", &fresh);
        assert!(!private.is_reserved("acme_ledger"));
        // ...so the retry claims fresh again AND registers accessors.
        assert!(matches!(
            private.claim("acme", &scopes(&["acme_ledger"])),
            ClaimOutcome::Claimed {
                namespace_is_new: true,
                ..
            }
        ));
    }

    #[test]
    fn release_of_grown_scopes_keeps_the_original_claim() {
        let private = PrivateNamespaces::default();
        private.claim("acme", &scopes(&["acme_ledger"]));
        let ClaimOutcome::Claimed { fresh, .. } = private.claim("acme", &scopes(&["acme_extra"]))
        else {
            panic!("growing the claim must succeed")
        };
        private.release("acme", &fresh);
        assert!(private.is_reserved("acme_ledger"));
        assert!(!private.is_reserved("acme_extra"));
        assert_eq!(private.owned_scopes("acme").len(), 1);
    }

    #[test]
    fn accessors_are_hard_scoped_to_their_own_namespace() {
        let private = PrivateNamespaces::default();
        private.claim("acme", &scopes(&["acme_ledger"]));
        private.claim("wf", &scopes(&["wf_runs"]));

        let acme = private.owned_scopes("acme");
        assert!(require_owned_scope(&acme, "acme", "acme_ledger").is_ok());
        // Another tenant's reserved scope is NOT reachable through this
        // namespace's accessors — reserved-but-foreign is still denied.
        assert!(require_owned_scope(&acme, "acme", "wf_runs").is_err());
        assert!(require_owned_scope(&acme, "acme", "agent_state").is_err());
    }

    #[test]
    fn state_owned_scopes_are_always_private_and_cannot_be_claimed() {
        let private = PrivateNamespaces::default();
        assert!(reject_reserved_scope(&private, CLAIMS_SCOPE).is_err());
        assert!(reject_reserved_scope(&private, crate::barrier::BARRIER_SCOPE).is_err());
        assert!(matches!(
            private.claim("acme", &scopes(&[crate::barrier::BARRIER_SCOPE])),
            ClaimOutcome::Conflict(_)
        ));
        assert!(private.owned_scopes("acme").is_empty());
    }

    #[test]
    fn prefixes_must_be_usable_function_id_segments() {
        assert!(valid_prefix("harness"));
        assert!(valid_prefix("my-worker_2"));
        assert!(!valid_prefix(""));
        assert!(!valid_prefix("bad prefix"));
        assert!(!valid_prefix("bad::prefix"));
    }

    #[test]
    fn internal_ids_follow_the_prefix() {
        let (get, list, cas) = internal_ids("harness");
        assert_eq!(get, "harness::state::get");
        assert_eq!(list, "harness::state::list");
        assert_eq!(cas, "harness::state::compare-and-set");
    }

    #[test]
    fn persisted_claims_round_trip() {
        // What restore_persisted_claims() reads back at boot.
        let stored = serde_json::json!({
            "functions_prefix": "harness",
            "scopes": ["harness_binding", "harness_binding_owner"]
        });
        let namespace: PrivateNamespace = serde_json::from_value(stored).unwrap();
        assert_eq!(namespace.functions_prefix, "harness");
        let private = PrivateNamespaces::default();
        assert!(matches!(
            private.claim(&namespace.functions_prefix, &namespace.scopes),
            ClaimOutcome::Claimed { .. }
        ));
        assert_eq!(private.snapshot(), vec![namespace]);
    }
}
