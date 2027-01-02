//! Reactive function-registry cache. Native exposure needs the set of callable
//! functions to build the model's tools; instead of re-listing the registry on
//! every turn, the harness keeps a cached snapshot and lets the engine push
//! changes. The engine calls `engine::on-functions-changed` when functions
//! are registered/unregistered, the harness observes it, and the handler
//! re-fetches the authoritative `engine::functions::list` and swaps the
//! snapshot. This mirrors the `configuration` hot-reload pattern (a shared
//! cell + a targeted refresh).
//!
//! Re-fetching `engine::functions::list` on each change — rather than trusting
//! the event's payload snapshot — keeps the cache identical to what the
//! per-turn list returned (same internal-hiding filter), so the loop's read is
//! an exact drop-in. `list` carries no parameter schemas, so each descriptor is
//! then hydrated from `engine::functions::info` for native exposure.
//!
//! A second `include_internal: true` list feeds [`FunctionsSnapshot::internal_ids`]:
//! presence only, no schemas, outside the fingerprint. An authorized internal
//! function the public inventory hides (`engine::functions::info`) then
//! resolves as present instead of removed, while the per-console ephemeral
//! internals (`ade::*-watch::r<n>::…`) never become tools or bump the
//! generation. Presence never grants permission.
//!
//! The snapshot also carries a `generation` counter: [`apply`] bumps it only
//! when the function set's content fingerprint changes, so the turn loop can
//! notice a mid-conversation registry change and tell the model its cached
//! contracts may be stale.
//!
//! The event comes only ON CHANGE and has no catch-up snapshot, so the
//! snapshot is seeded once at boot; after that two event sources keep it
//! live, and no timer reloads anything:
//!
//! - `engine::on-functions-changed` runs the internal handler on every
//!   registration, overwrites included, and on every removal, folding a
//!   burst into one event ~100 ms later. The payload carries no schemas, so
//!   the registry is read again, with a hydration picked from what moved
//!   (`change_hydration`). Every event that comes during a read is answered by
//!   the one read after it.
//! - Every worker announce (`engine::on-workers-changed` →
//!   [`crate::engine_events`]) runs [`refresh`], which re-reads every schema
//!   rather than carrying the cached ones forward, so a restarted worker's
//!   new contracts under unchanged ids are read even when its change event
//!   folded into the same burst as an id add or remove.
//!
//! Still invisible until the next announce or overwrite of that id: an
//! overwrite folded into the same burst, or the same read, as an id add or
//! remove (it reads as an id change).
//!
//! [`build_tools`](crate::turn_loop) reads the snapshot under
//! [`Deps::functions`](crate::deps::Deps::functions).

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::{Notify, RwLock};

use crate::clients::engine::FunctionList;
use crate::clients::{EngineClient, FunctionDescriptor};

/// A function-registry snapshot: the callable set plus a monotonic generation
/// that only advances when the set's content changes.
pub struct FunctionsSnapshot {
    pub functions: Vec<FunctionDescriptor>,
    pub generation: u64,
    /// Content fingerprint gating the generation bump (private to `apply`).
    fingerprint: u64,
    /// Every id the registry knows, internal ones included — presence only.
    /// Not part of the fingerprint: ephemeral internals must not bump it.
    pub internal_ids: BTreeSet<String>,
    /// Changes here affect linked items, without changing any callable contract.
    pub(crate) creators: Arc<BTreeSet<String>>,
}

impl FunctionsSnapshot {
    /// Whether the engine has `function_id` where a call that names no
    /// namespace finds it.
    pub fn lists(&self, function_id: &str) -> bool {
        let namespace = crate::clients::engine::resolve_namespace(function_id, None);
        self.functions
            .iter()
            .any(|f| f.function_id == function_id && f.namespace == namespace)
    }

    /// One digest per function `policy` permits, sorted: what a session can
    /// call, each contract on its own. Comparing two of these tells a
    /// function that changed or left (a contract the session may hold went
    /// stale) from one that only joined (nothing the session holds changed).
    pub fn permitted_digests(&self, policy: &crate::policy::CompiledPolicy) -> Vec<u32> {
        let mut digests: Vec<u32> = self
            .functions
            .iter()
            .filter(|f| policy.offers_in(&f.namespace, &f.function_id))
            .map(|f| fingerprint_of(std::iter::once(f)) as u32)
            .collect();
        digests.sort_unstable();
        digests.dedup();
        digests
    }
}

/// `function_id` is certainly not registered: the snapshot has been seeded
/// (generation > 0) and lists it neither as callable nor as internal.
pub fn known_absent(snapshot: &FunctionsSnapshot, function_id: &str) -> bool {
    snapshot.generation > 0 && !known_present(snapshot, function_id)
}

/// `function_id` is registered, as far as the snapshot knows. For what nobody
/// asked for: before the snapshot is seeded, nothing is.
pub fn known_present(snapshot: &FunctionsSnapshot, function_id: &str) -> bool {
    snapshot.internal_ids.contains(function_id)
        || snapshot
            .functions
            .iter()
            .any(|f| f.function_id == function_id)
}

/// Hot-swappable function-registry snapshot shared with the turn loop.
pub type FunctionsCell = Arc<RwLock<Arc<FunctionsSnapshot>>>;

const FUNCTIONS_FN_ID: &str = "harness::on-functions-change";
const ON_FUNCTIONS_CHANGED_FN: &str = "engine::on-functions-changed";

/// Bumped whenever a snapshot of this process is replaced.
static CHANGES: std::sync::LazyLock<tokio::sync::watch::Sender<u64>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::Sender::new(0));

/// Hears of every new snapshot from now on, internal functions included. The
/// snapshot may still be the old one for a moment: reading it waits.
pub fn subscribe_changes() -> tokio::sync::watch::Receiver<u64> {
    CHANGES.subscribe()
}

/// An empty registry snapshot (generation 0) — seeded at boot, then kept live
/// by the `engine::on-functions-changed` observer. The boot seed bumps it to 1 on the first non-empty apply.
pub fn new_cell() -> FunctionsCell {
    Arc::new(RwLock::new(Arc::new(snapshot_of(Vec::new()))))
}

/// A standalone generation-0 snapshot over `functions`, with no internal ids.
pub fn snapshot_of(functions: Vec<FunctionDescriptor>) -> FunctionsSnapshot {
    FunctionsSnapshot {
        fingerprint: fingerprint_of(&functions),
        functions,
        generation: 0,
        internal_ids: BTreeSet::new(),
        creators: Arc::default(),
    }
}

/// Content fingerprint over the sorted (namespace, id, description,
/// serialized schema) tuples — stable across reloads of an unchanged
/// registry, so a re-apply of the same set is a no-op.
fn fingerprint_of<'a>(functions: impl IntoIterator<Item = &'a FunctionDescriptor>) -> u64 {
    let mut tuples: Vec<(&str, &str, &str, String)> = functions
        .into_iter()
        .map(|f| {
            (
                f.namespace.as_str(),
                f.function_id.as_str(),
                f.description.as_deref().unwrap_or(""),
                f.parameters
                    .as_ref()
                    .map(Value::to_string)
                    .unwrap_or_default(),
            )
        })
        .collect();
    tuples.sort();
    let mut hasher = DefaultHasher::new();
    tuples.hash(&mut hasher);
    hasher.finish()
}

/// Swap the snapshot under the write lock, bumping the generation only when the
/// incoming set's fingerprint differs from the current one. Availability events
/// with a byte-identical set deliberately do NOT bump: the generation feeds the
/// registry-changed notice and the discovery hint, and a no-op bump invalidates
/// the provider's prompt-cache prefix for nothing. A response-schema-only
/// change is fingerprint-invisible (the cache keeps no response schemas), so
/// it goes un-noticed until a cached field moves.
pub async fn apply(cell: &FunctionsCell, functions: Vec<FunctionDescriptor>) {
    apply_with_internal(cell, functions, None).await;
}

/// [`apply`] plus the registry's full id set (`include_internal: true`) in ONE
/// write, so both halves of a snapshot always describe the same registry.
/// `None` — or an empty set, which a live registry never returns because it
/// also lists its public ids — means the internal list is unknown this round:
/// the previous set is kept minus every id the public list just dropped, so a
/// stale superset never hides a real removal. The internal set is presence
/// only, for [`crate::agents::effective_contract`], and never moves the
/// generation: per-console ephemeral internals churn constantly.
pub async fn apply_with_internal(
    cell: &FunctionsCell,
    functions: Vec<FunctionDescriptor>,
    internal_ids: Option<BTreeSet<String>>,
) {
    let list = FunctionList {
        functions,
        ..Default::default()
    };
    apply_list(cell, list, internal_ids).await;
}

pub(crate) async fn apply_list(
    cell: &FunctionsCell,
    list: FunctionList,
    internal_ids: Option<BTreeSet<String>>,
) {
    let FunctionList {
        functions,
        creators,
    } = list;
    let fingerprint = fingerprint_of(&functions);
    let mut guard = cell.write().await;
    let internal_ids = match internal_ids.filter(|ids| !ids.is_empty()) {
        Some(ids) => ids,
        None => {
            let listed: HashSet<&str> = functions.iter().map(|d| d.function_id.as_str()).collect();
            let dropped: HashSet<&str> = guard
                .functions
                .iter()
                .map(|d| d.function_id.as_str())
                .filter(|id| !listed.contains(id))
                .collect();
            guard
                .internal_ids
                .iter()
                .filter(|id| !dropped.contains(id.as_str()))
                .cloned()
                .collect()
        }
    };
    if fingerprint == guard.fingerprint
        && internal_ids == guard.internal_ids
        && creators == *guard.creators
    {
        return;
    }
    CHANGES.send_modify(|changes| *changes = changes.wrapping_add(1));
    let generation = guard.generation + u64::from(fingerprint != guard.fingerprint);
    *guard = Arc::new(FunctionsSnapshot {
        functions,
        generation,
        fingerprint,
        internal_ids,
        creators: Arc::new(creators),
    });
}

/// The already-hydrated `(namespace, id) -> parameters` map from the current
/// snapshot, used to carry schemas forward across a reload without re-fetching.
async fn prev_params(cell: &FunctionsCell) -> HashMap<(String, String), Value> {
    cell.read()
        .await
        .functions
        .iter()
        .filter_map(|d| d.parameters.clone().map(|p| (key_of(d), p)))
        .collect()
}

/// A function's identity in the registry: the same id in two namespaces is
/// two functions.
fn key_of(d: &FunctionDescriptor) -> (String, String) {
    (d.namespace.clone(), d.function_id.clone())
}

/// Which schemas a reload re-reads from `engine::functions::info`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hydration {
    /// Only ids with no cached schema: the id set changed, and the ids that
    /// stayed keep their cached schemas.
    Missing,
    /// Every id: a worker announced, or an existing id was re-registered,
    /// either of which may carry new schemas. Cached schemas stay as the
    /// fallback for a failed fetch, so a flaky read never reads as a
    /// contract change.
    All,
}

/// The hydration for an `engine::on-functions-changed` event, from what the fresh
/// registry read moved relative to the cached snapshot. The payload carries
/// no schemas, so it cannot say which contract changed. When neither the
/// public nor the full id set moved, the event can only be an overwrite of an
/// existing id (engines with registry-driven notification fire on those), so
/// every schema is re-read. Anything else is explained by an add or remove
/// and fetches only the missing schemas, which keeps the frequent internal
/// churn (per-console watches) cheap. An unknown full id set (a failed read)
/// keeps the cheap path. On an engine that hashes only the id set, an
/// unchanged set means an announce refresh already applied the change: the
/// re-read is redundant there, never wrong.
fn change_hydration(
    cached: &FunctionsSnapshot,
    functions: &[FunctionDescriptor],
    internal_ids: Option<&BTreeSet<String>>,
) -> Hydration {
    let Some(ids) = internal_ids.filter(|ids| !ids.is_empty()) else {
        return Hydration::Missing;
    };
    let public = |fs: &[FunctionDescriptor]| -> BTreeSet<(String, String)> {
        fs.iter().map(key_of).collect()
    };
    if *ids == cached.internal_ids && public(functions) == public(&cached.functions) {
        Hydration::All
    } else {
        Hydration::Missing
    }
}

/// Carry a prior `parameters` forward for any `(namespace, id)` still `None`;
/// report the pairs that need an `engine::functions::info` fan-out. Every
/// descriptor is retained in the output — a still-`None` one is flagged for
/// fetch, never dropped.
fn plan_hydration(
    functions: Vec<FunctionDescriptor>,
    prev: &HashMap<(String, String), Value>,
    mode: Hydration,
) -> (Vec<FunctionDescriptor>, Vec<(String, String)>) {
    let mut needs_fetch = Vec::new();
    let carried = functions
        .into_iter()
        .map(|mut d| {
            if d.parameters.is_none() {
                let key = key_of(&d);
                match prev.get(&key) {
                    Some(p) => {
                        d.parameters = Some(p.clone());
                        if mode == Hydration::All {
                            needs_fetch.push(key);
                        }
                    }
                    None => needs_fetch.push(key),
                }
            }
            d
        })
        .collect();
    (carried, needs_fetch)
}

/// The engine's `function_ids` batch cap (`engine::functions::info`).
const INFO_BATCH_MAX: usize = 32;

/// Fill each descriptor's `parameters`, carrying already-hydrated schemas
/// forward and fetching only new/unresolved ids — one `engine::functions::info`
/// `function_ids` batch per namespace and 32 ids, with a per-id fallback for
/// engines that predate batch support. A per-id failure keeps the descriptor
/// with `parameters: None`. A call that takes longer than `limit` is the last
/// one: the others stay as they were, and the second value is `false`.
// ponytail: engine include_schemas-on-list would replace this with the one list call reload already makes
async fn hydrate(
    engine: &EngineClient,
    cell: &FunctionsCell,
    functions: Vec<FunctionDescriptor>,
    mode: Hydration,
    limit: Duration,
) -> (Vec<FunctionDescriptor>, bool) {
    let prev = prev_params(cell).await;
    let (mut carried, needs_fetch) = plan_hydration(functions, &prev, mode);
    if needs_fetch.is_empty() {
        return (carried, true);
    }
    // A fetched schema-less descriptor is an answer too (its schema went
    // away); only a failed read keeps what the descriptor already carries.
    let mut by_namespace: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (ns, id) in needs_fetch {
        by_namespace.entry(ns).or_default().push(id);
    }
    let mut fetched: HashMap<(String, String), Option<Value>> = HashMap::new();
    let read = async {
        let mut batch_supported = true;
        for (ns, ids) in &by_namespace {
            for chunk in ids.chunks(INFO_BATCH_MAX) {
                if batch_supported {
                    let batch = engine.functions_info_batch(ns, chunk);
                    match tokio::time::timeout(limit, batch).await? {
                        Some(descriptors) => {
                            // Keyed by the namespace asked, whatever the row says.
                            for d in descriptors {
                                fetched.insert((ns.clone(), d.function_id), d.parameters);
                            }
                            continue;
                        }
                        // Old engine (single-id only): fall through to per-id calls
                        // for this and every later chunk.
                        None => batch_supported = false,
                    }
                }
                for id in chunk {
                    let one = engine.functions_info(ns, id);
                    if let Some(d) = tokio::time::timeout(limit, one).await? {
                        fetched.insert((ns.clone(), id.clone()), d.parameters);
                    }
                    // failure: keep the carried value below (never dropped).
                }
            }
        }
        Ok::<_, tokio::time::error::Elapsed>(())
    };
    let whole = read.await.is_ok();
    if !whole {
        tracing::warn!(
            "not every function's schema was read in time; the others stay as they were"
        );
    }
    apply_fetched(&mut carried, &fetched);
    (carried, whole)
}

/// Overlay what `engine::functions::info` answered onto the carried
/// descriptors; a `(namespace, id)` it did not answer for keeps its carried
/// schema.
fn apply_fetched(
    carried: &mut [FunctionDescriptor],
    fetched: &HashMap<(String, String), Option<Value>>,
) {
    for d in carried.iter_mut() {
        if let Some(p) = fetched.get(&key_of(d)) {
            d.parameters = p.clone();
        }
    }
}

/// One read of the registry at a time. A worker's announce re-reads every
/// schema, which takes a while; a change that came meanwhile would be read and
/// swapped in first, and then overwritten with the older list.
static READING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// How long one call to the engine may take. One that it never answers, because
/// it restarted meanwhile, would hold up every read after it.
const READ_LIMIT_MS: u64 = 15_000;

/// How long after an incomplete read the next one begins.
#[cfg(not(test))]
pub(crate) const READ_AGAIN_AFTER: Duration = Duration::from_secs(2);
#[cfg(test)]
pub(crate) const READ_AGAIN_AFTER: Duration = Duration::from_millis(50);

/// How often the start asks for the list before it goes on without one.
const SEED_READS: usize = 3;

/// What a read of the registry got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read {
    /// The functions the snapshot has now.
    pub count: usize,
    /// The list was read. Else the snapshot is the one from before.
    pub listed: bool,
    /// The list was read, and no schema was left out for time.
    pub whole: bool,
}

/// Fetch the authoritative registry, hydrate schemas, and swap the snapshot. A
/// list that can't be read leaves the snapshot, and
/// schemas that can't be read in time stay as they were. `mode: None` is an
/// `engine::on-functions-changed` event: the hydration is picked by
/// [`change_hydration`] from what the read moved.
async fn reload(
    iii: &Arc<IIIClient>,
    cell: &FunctionsCell,
    timeout_ms: u64,
    mode: Option<Hydration>,
) -> Read {
    let _reading = READING.lock().await;
    let limit_ms = timeout_ms.min(READ_LIMIT_MS);
    let engine = EngineClient::new(iii.clone(), limit_ms);
    let (list, internal_ids, adapter) = tokio::join!(
        engine.functions_and_creators(),
        engine.internal_function_ids(),
        engine.sandbox_router_adapter()
    );
    // Before the swap, so no snapshot offers a new adapter's ids before its denies apply.
    crate::policy::learn_sandbox_adapter(adapter);
    let Some(mut list) = list else {
        // The call said why.
        let count = cell.read().await.functions.len();
        tracing::warn!(
            count,
            "the function registry could not be listed; keeping the previous list"
        );
        return Read {
            count,
            listed: false,
            whole: false,
        };
    };
    // Nothing is known yet: the list alone serves until its schemas are read
    // (`build_tools` tolerates `None` schemas).
    if cell.read().await.generation == 0 {
        apply_list(cell, list.clone(), internal_ids.clone()).await;
    }
    let mode = match mode {
        Some(mode) => mode,
        None => {
            let cached = cell.read().await.clone();
            change_hydration(&cached, &list.functions, internal_ids.as_ref())
        }
    };
    // The calls themselves may take a little longer: the limit has to end them,
    // or one that got no answer looks like one of an engine without batches.
    let engine = EngineClient::new(iii.clone(), limit_ms.saturating_add(1_000));
    let limit = Duration::from_millis(limit_ms);
    let (functions, whole) = hydrate(&engine, cell, list.functions, mode, limit).await;
    let count = functions.len();
    list.functions = functions;
    apply_list(cell, list, internal_ids).await;
    Read {
        count,
        listed: true,
        whole,
    }
}

/// Re-read the registry AND every schema — run on each worker announce,
/// where a restarted worker may have changed contracts under unchanged ids
/// (an engine that hashes only the id set never reports that).
/// The generation moves only if something actually changed.
pub async fn refresh(iii: &Arc<IIIClient>, cell: &FunctionsCell, timeout_ms: u64) -> Read {
    reload(iii, cell, timeout_ms, Some(Hydration::All)).await
}

/// Seed the snapshot from the registry. The change event comes only on change, so
/// without this the cache would stay empty until the first change. Changes are
/// observed before it ([`observe_function_changes`]): one that comes while it
/// reads is read after it. A list that can't be read is asked for again, a few
/// times, since the first turns begin after this. What is missing then rings
/// `changes`.
pub async fn seed(iii: &Arc<IIIClient>, cell: &FunctionsCell, timeout_ms: u64, changes: &Notify) {
    let mut read = reload(iii, cell, timeout_ms, Some(Hydration::Missing)).await;
    for _ in 1..SEED_READS {
        if read.listed {
            break;
        }
        tokio::time::sleep(READ_AGAIN_AFTER).await;
        read = reload(iii, cell, timeout_ms, Some(Hydration::Missing)).await;
    }
    if !read.whole {
        tracing::warn!("the function registry was not read whole at the start; reading it again");
        changes.notify_one();
    }
    if read.listed {
        tracing::info!(count = read.count, "seeded function-registry cache");
    }
}

/// Reads the registry again for every change rung in `changes`. All that ring
/// during a read are answered by one read after it, and one that is not whole
/// rings again.
async fn run_changes(
    iii: Arc<IIIClient>,
    cell: FunctionsCell,
    timeout_ms: u64,
    changes: Arc<Notify>,
) {
    loop {
        changes.notified().await;
        let read = reload(&iii, &cell, timeout_ms, None).await;
        if read.listed {
            tracing::debug!(count = read.count, "function-registry cache refreshed");
        }
        if !read.whole {
            tokio::time::sleep(READ_AGAIN_AFTER).await;
            changes.notify_one();
        }
    }
}

/// Internal `harness::on-functions-change` payload. The handler re-fetches the
/// authoritative registry, so the (advisory) event tag is the only field.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct OnFunctionsChangeEvent {
    /// Engine event tag (advisory; the handler re-fetches the full list).
    #[serde(default)]
    pub event: Option<String>,
}

/// Ack returned by the internal `harness::on-functions-change` handler.
#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct OnFunctionsChangeResponse {
    pub ok: bool,
}

/// Register the internal change handler and observe
/// `engine::on-functions-changed` with it, before [`seed`]: a change while the
/// seed reads would be heard by nobody. Worker announces refresh the snapshot
/// as well. The handler only rings; one task reads. It is
/// tagged `internal` so it stays off the public catalog (and out of the very
/// cache it maintains). Returns the bell.
pub fn observe_function_changes(
    iii: &Arc<IIIClient>,
    cell: FunctionsCell,
    timeout_ms: u64,
) -> Arc<Notify> {
    let changes = Arc::new(Notify::new());
    tokio::spawn(run_changes(iii.clone(), cell, timeout_ms, changes.clone()));
    let rings = changes.clone();
    iii.register_function(
        FUNCTIONS_FN_ID,
        RegisterFunction::new_async(move |_event: OnFunctionsChangeEvent| {
            rings.notify_one();
            async { Ok::<OnFunctionsChangeResponse, Error>(OnFunctionsChangeResponse { ok: true }) }
        })
        .description(
            "Internal: refresh the cached function-registry snapshot when functions are \
             registered, re-registered or unregistered (an observer of \
             engine::on-functions-changed).",
        )
        .metadata(json!({ "internal": true })),
    );

    let iii = iii.clone();
    let _observer = crate::observers::keep(move || {
        iii.observe(
            Source::function(ON_FUNCTIONS_CHANGED_FN).capture([Capture::Output]),
            FUNCTIONS_FN_ID,
        )
    });
    tracing::info!(
        source = ON_FUNCTIONS_CHANGED_FN,
        function_id = FUNCTIONS_FN_ID,
        "observing function-registry changes"
    );
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc_in(ns: &str, id: &str, parameters: Option<Value>) -> FunctionDescriptor {
        FunctionDescriptor {
            function_id: id.into(),
            namespace: ns.into(),
            description: None,
            parameters,
        }
    }

    fn desc(id: &str, parameters: Option<Value>) -> FunctionDescriptor {
        desc_in("default", id, parameters)
    }

    /// An engine that answers a call of a function as `answer` says: after so
    /// many milliseconds, with an error for `None`.
    async fn engine(
        mut answer: impl FnMut(&str) -> (u64, Option<Value>) + Send + 'static,
    ) -> Arc<IIIClient> {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let (mut out, mut frames) = socket.split();
            let (replies, mut to_send) = tokio::sync::mpsc::unbounded_channel::<Value>();
            tokio::spawn(async move {
                while let Some(reply) = to_send.recv().await {
                    let _ = out.send(Message::Text(reply.to_string().into())).await;
                }
            });
            while let Some(Ok(frame)) = frames.next().await {
                let Ok(call) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                    continue;
                };
                if call["type"] != "invokefunction" || call["invocation_id"].is_null() {
                    continue;
                }
                let (after_ms, result) = answer(call["function_id"].as_str().unwrap_or_default());
                let mut reply = json!({ "type": "invocationresult",
                    "function_id": call["function_id"], "invocation_id": call["invocation_id"] });
                match result {
                    Some(result) => reply["result"] = result,
                    None => reply["error"] = json!({ "code": "down", "message": "not now" }),
                }
                let replies = replies.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(after_ms)).await;
                    let _ = replies.send(reply);
                });
            }
        });
        Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ))
    }

    const LIST: &str = "engine::functions::list";
    const INFO: &str = "engine::functions::info";
    /// More than a loaded machine needs.
    const PLENTY_MS: u64 = READ_LIMIT_MS;

    fn list_of(ids: &[&str]) -> Option<Value> {
        let rows: Vec<Value> = ids.iter().map(|id| json!({ "function_id": id })).collect();
        Some(json!({ "functions": rows }))
    }

    async fn ids(cell: &FunctionsCell) -> Vec<String> {
        let snapshot = cell.read().await.clone();
        let ids = snapshot.functions.iter().map(|f| f.function_id.clone());
        ids.collect()
    }

    // Prevents: a new worker's functions missing until the next change, because
    // a slower read that began before they were there, the start's too, ended
    // after the one that saw them.
    #[tokio::test]
    async fn a_slow_read_never_replaces_a_newer_list() {
        for at_start in [false, true] {
            a_worker_comes_during_a_slow_read(at_start).await;
        }
    }

    async fn a_worker_comes_during_a_slow_read(at_start: bool) {
        let schemas_read = Arc::new(tokio::sync::Notify::new());
        let reading = schemas_read.clone();
        let mut came = false;
        let iii = engine(move |function| match function {
            LIST if came => (0, list_of(&["shell::run", "new::harness::describe"])),
            LIST => (0, list_of(&["shell::run"])),
            // The first read of the schemas is slow, and a worker comes while
            // it runs.
            INFO if !came => {
                came = true;
                reading.notify_one();
                (300, list_of(&[]))
            }
            INFO => (0, list_of(&[])),
            _ => (0, None),
        })
        .await;
        let cell = new_cell();
        let slow = async {
            if at_start {
                seed(&iii, &cell, PLENTY_MS, &Notify::new()).await;
            } else {
                refresh(&iii, &cell, PLENTY_MS).await;
            }
        };
        let changed = async {
            schemas_read.notified().await;
            reload(&iii, &cell, PLENTY_MS, None).await
        };
        let both = async { tokio::join!(slow, changed) };
        tokio::time::timeout(Duration::from_millis(2 * PLENTY_MS), both)
            .await
            .unwrap();
        let known = ids(&cell).await;
        let expected = ["shell::run", "new::harness::describe"];
        assert_eq!(known, expected, "at the start: {at_start}");
    }

    #[tokio::test]
    async fn a_worker_can_start_and_stop_linking_without_changing_its_schema() {
        let mut reads = 0;
        let iii = engine(move |function| match function {
            LIST => {
                reads += 1;
                let mut row = json!({ "function_id": "forge::open", "parameters": {} });
                if matches!(reads, 3 | 4) {
                    row["metadata"] = json!({ "linked_items": { "creates": true } });
                }
                (0, Some(json!([row])))
            }
            _ => (0, None),
        })
        .await;
        let cell = new_cell();
        for creates in [false, true, false] {
            let changes = subscribe_changes();
            assert!(reload(&iii, &cell, PLENTY_MS, None).await.listed);
            let snapshot = cell.read().await;
            assert_eq!(snapshot.creators.contains("forge::open"), creates);
            assert_eq!(snapshot.generation, 1);
            assert!(changes.has_changed().unwrap());
        }
    }

    // Prevents: every function gone because the engine did not answer once, and
    // new ones missing because their schemas can't be read.
    #[tokio::test]
    async fn a_read_that_fails_keeps_what_there_is() {
        let mut lists = 0;
        let iii = engine(move |function| match function {
            LIST => {
                // Two for each read: the public ones, and the internal too.
                lists += 1;
                match (lists + 1) / 2 {
                    1 => (0, list_of(&["shell::run"])),
                    2 => (0, None),
                    _ => (0, list_of(&["shell::run", "new::harness::describe"])),
                }
            }
            INFO if lists > 2 => (10 * PLENTY_MS, None),
            INFO => (0, list_of(&[])),
            _ => (0, None),
        })
        .await;
        let cell = new_cell();
        assert_eq!(refresh(&iii, &cell, PLENTY_MS).await.count, 1);
        assert_eq!(refresh(&iii, &cell, PLENTY_MS).await.count, 1);
        assert_eq!(ids(&cell).await, ["shell::run"]);
        let read = refresh(&iii, &cell, 5_000).await;
        assert_eq!((read.count, read.listed, read.whole), (2, true, false));
        assert_eq!(ids(&cell).await, ["shell::run", "new::harness::describe"]);
    }

    // Prevents: every schema read again for each change that waited for a read,
    // though one read after it has them all.
    #[tokio::test]
    async fn changes_during_a_read_become_one_read_after_it() {
        let calls: Arc<std::sync::Mutex<Vec<&str>>> = Arc::default();
        let (noted, reading) = (calls.clone(), Arc::new(Notify::new()));
        let began = reading.clone();
        let iii = engine(move |function| match function {
            LIST => {
                noted.lock().unwrap().push(LIST);
                (0, list_of(&["shell::run"]))
            }
            INFO => {
                noted.lock().unwrap().push(INFO);
                began.notify_one();
                (300, list_of(&["shell::run"]))
            }
            _ => (0, None),
        })
        .await;
        let changes = Arc::new(Notify::new());
        let task = run_changes(iii, new_cell(), PLENTY_MS, changes.clone());
        let task = tokio::spawn(task);
        changes.notify_one();
        reading.notified().await;
        for _ in 0..5 {
            changes.notify_one();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        reading.notified().await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        task.abort();
        // Two lists for each read: the public ones, and the internal too.
        let calls = calls.lock().unwrap();
        let of = |name: &str| calls.iter().filter(|call| **call == name).count();
        assert_eq!((of(LIST), of(INFO)), (4, 2), "{calls:?}");
    }

    // Prevents: schemas at the end of a long list never read, because an engine
    // that is only slow gets one limit for all of them.
    #[tokio::test]
    async fn each_call_has_a_limit_of_its_own() {
        let many: Vec<String> = (0..3 * INFO_BATCH_MAX)
            .map(|n| format!("w::f{n}"))
            .collect();
        let iii = engine(move |function| match function {
            LIST => (
                0,
                list_of(&many.iter().map(String::as_str).collect::<Vec<_>>()),
            ),
            INFO => (1_000, list_of(&[])),
            _ => (0, None),
        })
        .await;
        // Three calls of a second each.
        let read = refresh(&iii, &new_cell(), 2_500).await;
        assert_eq!((read.count, read.whole), (3 * INFO_BATCH_MAX, true));
    }

    // Prevents: turns that begin without any function, because the engine did not
    // give the list at once; and schemas that were cut off left out for good.
    #[tokio::test]
    async fn what_a_read_did_not_get_is_read_again() {
        let (mut lists, mut infos) = (0, 0);
        let iii = engine(move |function| match function {
            LIST => {
                lists += 1;
                (0, (lists > 2).then(|| list_of(&["shell::run"])).flatten())
            }
            INFO => {
                infos += 1;
                let row = json!({ "function_id": "shell::run",
                    "request_schema": { "type": "object" } });
                let after_ms = if infos == 1 { 10 * PLENTY_MS } else { 0 };
                (after_ms, Some(json!({ "functions": [row] })))
            }
            _ => (0, None),
        })
        .await;
        let (cell, changes) = (new_cell(), Arc::new(Notify::new()));
        seed(&iii, &cell, 1_000, &changes).await;
        assert_eq!(ids(&cell).await, ["shell::run"]);
        let has_schema = async || cell.read().await.functions[0].parameters.is_some();
        assert!(!has_schema().await, "its schema never came");

        let task = tokio::spawn(run_changes(iii, cell.clone(), 1_000, changes));
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while !has_schema().await {
            assert!(std::time::Instant::now() < until, "it was not read again");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        task.abort();
    }

    #[tokio::test]
    async fn known_absent_only_once_seeded_and_missing() {
        let cell = new_cell();
        // Unseeded: unknown, so callers still call.
        let unseeded = cell.read().await.clone();
        assert!(!known_absent(&unseeded, "approval::evaluate"));
        apply(&cell, vec![desc("state::get", None)]).await;
        let snapshot = cell.read().await.clone();
        assert!(known_absent(&snapshot, "approval::evaluate"));
        assert!(!known_absent(&snapshot, "state::get"));
        let mut with_internal = snapshot_of(vec![desc("state::get", None)]);
        with_internal.generation = 1;
        with_internal
            .internal_ids
            .insert("approval::evaluate".into());
        assert!(!known_absent(&with_internal, "approval::evaluate"));
    }

    #[tokio::test]
    async fn apply_swaps_snapshot() {
        let cell = new_cell();
        assert!(cell.read().await.functions.is_empty());

        apply(
            &cell,
            vec![desc("shell::run", Some(json!({ "type": "object" })))],
        )
        .await;

        let snap = cell.read().await.clone();
        assert_eq!(snap.functions.len(), 1);
        assert_eq!(snap.functions[0].function_id, "shell::run");
    }

    #[tokio::test]
    async fn internal_ids_are_presence_only_and_never_bump_generation() {
        let cell = new_cell();
        let fns = vec![desc("a::b", Some(json!({ "type": "object" })))];
        let ids = |extra: &[&str]| -> BTreeSet<String> {
            ["a::b", "engine::functions::info"]
                .iter()
                .chain(extra)
                .map(|id| id.to_string())
                .collect()
        };
        apply_with_internal(&cell, fns.clone(), Some(ids(&[]))).await;
        let snap = cell.read().await.clone();
        assert_eq!(snap.generation, 1);
        assert_eq!(snap.internal_ids, ids(&[]));
        // The same answer again is a no-op: no new snapshot, nothing to invalidate.
        apply_with_internal(&cell, fns.clone(), Some(ids(&[]))).await;
        assert!(Arc::ptr_eq(&snap, &*cell.read().await));
        // Internal churn alone (a console watch) never moves the generation.
        let churned = ids(&["ade::watch::r1"]);
        apply_with_internal(&cell, fns.clone(), Some(churned.clone())).await;
        assert_eq!(cell.read().await.generation, 1);
        assert_eq!(cell.read().await.internal_ids, churned);
        // A failed or empty internal list is unknown, not "everything gone".
        apply_with_internal(&cell, fns.clone(), Some(BTreeSet::new())).await;
        apply(&cell, fns).await;
        assert_eq!(cell.read().await.internal_ids, churned);
        // ...but the kept set loses what the public list just dropped, so a
        // stale superset never masks a real removal.
        apply(&cell, vec![]).await;
        let snap = cell.read().await.clone();
        assert_eq!(snap.generation, 2);
        assert!(!snap.internal_ids.contains("a::b"));
        assert!(snap.internal_ids.contains("engine::functions::info"));
    }

    #[tokio::test]
    async fn apply_bumps_generation_only_on_change() {
        let cell = new_cell();
        assert_eq!(cell.read().await.generation, 0);

        let fns = vec![desc("a::b", Some(json!({ "type": "object" })))];
        apply(&cell, fns.clone()).await;
        assert_eq!(cell.read().await.generation, 1);

        // Identical re-apply: fingerprint matches, no bump.
        apply(&cell, fns).await;
        assert_eq!(cell.read().await.generation, 1);

        // Changed set: bump.
        apply(
            &cell,
            vec![
                desc("a::b", Some(json!({ "type": "object" }))),
                desc("c::d", None),
            ],
        )
        .await;
        assert_eq!(cell.read().await.generation, 2);
    }

    #[tokio::test]
    async fn re_applying_an_identical_set_does_not_bump_generation() {
        // Availability events now route through this same `apply` (the forced
        // bump was removed), so this covers that path too. A no-op bump would
        // fire the registry-changed notice and reset the discovery hint,
        // invalidating the provider prompt-cache for nothing.
        let cell = new_cell();
        let fns = vec![desc("a::b", Some(json!({ "type": "object" })))];
        apply(&cell, fns.clone()).await;

        apply(&cell, fns).await;

        assert_eq!(cell.read().await.generation, 1);
    }

    /// A worker announce re-reads every schema: a restarted worker may have
    /// changed a contract under an unchanged id, which an engine that hashes
    /// only the id set never reports. The cached schema stays as the fallback.
    #[test]
    fn an_announce_refetches_every_schema_and_keeps_the_cache_as_fallback() {
        let prev: HashMap<(String, String), Value> = [(
            ("default".to_string(), "a::b".to_string()),
            json!({ "type": "object" }),
        )]
        .into_iter()
        .collect();
        let (mut carried, needs_fetch) = plan_hydration(
            vec![desc("a::b", None), desc("c::d", None)],
            &prev,
            Hydration::All,
        );
        assert_eq!(
            needs_fetch,
            vec![
                ("default".to_string(), "a::b".to_string()),
                ("default".to_string(), "c::d".to_string())
            ]
        );
        // Only c::d answered: a::b keeps its cached schema, never `None`.
        let fetched: HashMap<(String, String), Option<Value>> = [(
            ("default".to_string(), "c::d".to_string()),
            Some(json!({ "type": "string" })),
        )]
        .into_iter()
        .collect();
        apply_fetched(&mut carried, &fetched);
        assert_eq!(carried[0].parameters, Some(json!({ "type": "object" })));
        assert_eq!(carried[1].parameters, Some(json!({ "type": "string" })));
        // An answered changed schema replaces the cached one.
        let changed: HashMap<(String, String), Option<Value>> = [(
            ("default".to_string(), "a::b".to_string()),
            Some(json!({ "type": "array" })),
        )]
        .into_iter()
        .collect();
        apply_fetched(&mut carried, &changed);
        assert_eq!(carried[0].parameters, Some(json!({ "type": "array" })));
    }

    #[test]
    fn plan_hydration_carries_forward_and_retains_unresolved() {
        let prev: HashMap<(String, String), Value> = [(
            ("default".to_string(), "a::b".to_string()),
            json!({ "type": "object" }),
        )]
        .into_iter()
        .collect();
        let (carried, needs_fetch) = plan_hydration(
            vec![desc("a::b", None), desc("c::d", None)],
            &prev,
            Hydration::Missing,
        );

        assert_eq!(carried.len(), 2);
        let a = carried.iter().find(|d| d.function_id == "a::b").unwrap();
        assert_eq!(a.parameters, Some(json!({ "type": "object" })));
        // Not in prev: flagged for fetch AND retained with None (a failed
        // functions_info leaves it exactly here — the descriptor is never dropped).
        let c = carried.iter().find(|d| d.function_id == "c::d").unwrap();
        assert_eq!(c.parameters, None);
        assert_eq!(
            needs_fetch,
            vec![("default".to_string(), "c::d".to_string())]
        );
    }

    #[test]
    fn an_event_that_moved_no_id_rereads_every_schema() {
        let ids =
            |list: &[&str]| -> BTreeSet<String> { list.iter().map(|id| id.to_string()).collect() };
        let mut cached = snapshot_of(vec![desc("a::b", Some(json!({ "type": "object" })))]);
        cached.internal_ids = ids(&["a::b", "engine::functions::info"]);
        let listed = vec![desc("a::b", None)];
        // Neither id set moved: only an overwrite of an existing id fires that.
        let same = cached.internal_ids.clone();
        assert_eq!(
            change_hydration(&cached, &listed, Some(&same)),
            Hydration::All
        );
        // Internal churn (a console watch) is an id change: cheap path.
        let churned = ids(&["a::b", "engine::functions::info", "ade::watch::r1"]);
        assert_eq!(
            change_hydration(&cached, &listed, Some(&churned)),
            Hydration::Missing
        );
        // A public add is an id change too.
        let added = vec![desc("a::b", None), desc("c::d", None)];
        assert_eq!(
            change_hydration(&cached, &added, Some(&same)),
            Hydration::Missing
        );
        // An unknown full id set keeps the cheap path.
        assert_eq!(change_hydration(&cached, &listed, None), Hydration::Missing);
        assert_eq!(
            change_hydration(&cached, &listed, Some(&BTreeSet::new())),
            Hydration::Missing
        );
        assert_eq!(
            change_hydration(&cached, &[desc_in("laptop", "a::b", None)], Some(&same)),
            Hydration::Missing
        );
    }

    #[test]
    fn the_same_id_in_two_namespaces_hydrates_and_fingerprints_apart() {
        let prev: HashMap<(String, String), Value> = [(
            ("hub".into(), "shell::exec".into()),
            json!({ "type": "object" }),
        )]
        .into_iter()
        .collect();
        let (mut carried, needs_fetch) = plan_hydration(
            vec![
                desc_in("hub", "shell::exec", None),
                desc_in("laptop", "shell::exec", None),
            ],
            &prev,
            Hydration::Missing,
        );
        assert_eq!(
            needs_fetch,
            vec![("laptop".to_string(), "shell::exec".to_string())]
        );
        let fetched: HashMap<(String, String), Option<Value>> = [(
            ("laptop".into(), "shell::exec".into()),
            Some(json!({ "type": "string" })),
        )]
        .into_iter()
        .collect();
        apply_fetched(&mut carried, &fetched);
        assert_eq!(carried[0].parameters, Some(json!({ "type": "object" })));
        assert_eq!(carried[1].parameters, Some(json!({ "type": "string" })));
        assert_ne!(
            fingerprint_of(&[desc_in("hub", "a::b", None)]),
            fingerprint_of(&[desc_in("laptop", "a::b", None)])
        );
    }
}
